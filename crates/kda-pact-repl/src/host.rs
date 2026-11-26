//! The REPL session the evaluator calls back into: loading and running
//! sources, the state REPL natives keep, and the output channels.

use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use kda_pact_db::{MemoryDb, TxId, WriteSemantics};
use kda_pact_ir::{HostApply, HostNativeId, Span};
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::parse;
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, PactValue, Text};
use kda_pact_vm::error::Result;
use kda_pact_vm::state::StackFrame;
use kda_pact_vm::value::Ctx;
use kda_pact_vm::{
  CodeSizes, CompileValue, ErrorKind, EvalError, GasModel, HostNatives, Machine, PactError, TxEnv, Value,
};

use crate::natives::{self, Call, ReplNative};
use crate::output::Output;
use crate::render;
use crate::source::{INTERACTIVE, Location, Source};
use crate::{TestOutcome, TestResult};

/// What the session starts from, and what `(load f true)` resets to.
#[derive(Clone, Copy, Debug)]
pub struct ReplConfig {
  pub gas_model: GasModel,
  /// In whole gas; `None` meters nothing, as the reference's default.
  pub gas_limit: Option<u64>,
}

impl Default for ReplConfig {
  fn default() -> Self {
    Self {
      gas_model: GasModel::Free,
      gas_limit: None,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DebugFlag {
  Lexer,
  Parser,
  Desugar,
}

impl DebugFlag {
  pub(crate) const ALL: [Self; 3] = [Self::Lexer, Self::Parser, Self::Desugar];

  pub(crate) fn name(self) -> &'static str {
    match self {
      Self::Lexer => "lexer",
      Self::Parser => "parser",
      Self::Desugar => "desugar",
    }
  }
}

/// A file `load` could not read. The reference lets the IO exception
/// escape every handler, so nothing in the script may catch it.
#[derive(Debug)]
pub(crate) struct IoFailure {
  pub path: String,
  pub error: std::io::Error,
}

pub(crate) struct Session {
  output: Box<dyn Output>,
  current: Rc<Source>,
  /// The transaction `begin-tx` opened, as the REPL records it.
  pub tx: Option<(TxId, Option<Text>)>,
  /// `env-enable-repl-natives`.
  pub natives_in_modules: bool,
  /// Set while a module form is lowered, so REPL natives stay out of it.
  in_module: bool,
  pub debug: BTreeSet<DebugFlag>,
  results: Vec<TestResult>,
  /// The innermost source an uncaught error left, whose text renders it.
  error_source: Option<Rc<Source>>,
  /// The source each module, interface and top-level definition was last
  /// defined in. Spans name no file, so a span inside a definition's code
  /// is in the source its definition came from.
  module_sources: BTreeMap<ModuleName, Rc<Source>>,
  repl_sources: BTreeMap<Text, Rc<Source>>,
  io_failure: Option<IoFailure>,
}

pub(crate) struct Host {
  me: Weak<Host>,
  config: ReplConfig,
  session: RefCell<Session>,
}

impl Host {
  pub(crate) fn new(config: ReplConfig, output: Box<dyn Output>) -> Rc<Self> {
    Rc::new_cyclic(|me| Self {
      me: me.clone(),
      config,
      session: RefCell::new(Session {
        output,
        current: Source::new(INTERACTIVE, ""),
        tx: None,
        natives_in_modules: false,
        in_module: false,
        debug: BTreeSet::new(),
        results: Vec::new(),
        error_source: None,
        module_sources: BTreeMap::new(),
        repl_sources: BTreeMap::new(),
        io_failure: None,
      }),
    })
  }

  pub(crate) fn session(&self) -> std::cell::RefMut<'_, Session> {
    self.session.borrow_mut()
  }

  pub(crate) fn results(&self) -> Ref<'_, [TestResult]> {
    Ref::map(self.session.borrow(), |s| s.results.as_slice())
  }

  pub(crate) fn current(&self) -> Rc<Source> {
    self.session.borrow().current.clone()
  }

  /// The environment a session starts with: the reference's
  /// `defaultEvalEnv` with the configured gas, sizing code as the REPL's
  /// span-carrying terms are sized.
  fn default_env(&self) -> TxEnv {
    let mut env = TxEnv::new(Hash(Arc::from(kda_pact_crypto::blake2b_256(b"").as_slice())));
    env.gas_model = self.config.gas_model;
    env.code_sizes = CodeSizes::Repl;
    env.gas_limit = self.config.gas_limit.map(|g| g.saturating_mul(1000));
    env
  }

  /// A machine over a new empty database with default state and
  /// environment.
  pub(crate) fn fresh_machine(&self) -> Machine {
    let mut m = Machine::new(Box::new(MemoryDb::new(WriteSemantics::Replace)), self.default_env());
    if let Some(me) = self.me.upgrade() {
      m.set_host(me);
    }
    m
  }

  pub(crate) fn print(&self, at: &Location, text: &str) {
    self.session.borrow_mut().output.print(at, text);
  }

  pub(crate) fn trace(&self, at: &Location, text: &str) {
    self.session.borrow_mut().output.trace(at, text);
  }

  pub(crate) fn record(&self, name: &str, location: Location, outcome: TestOutcome) {
    self.session.borrow_mut().results.push(TestResult {
      name: name.into(),
      location,
      outcome,
    });
  }

  /// The source `def` was defined in, if this session defined it.
  fn source_of(&self, def: &FullyQualifiedName) -> Option<Rc<Source>> {
    let s = self.session.borrow();
    if def.module == kda_pact_ir::lower::repl_module().0 {
      s.repl_sources.get(&def.name).cloned()
    } else {
      s.module_sources.get(&def.module).cloned()
    }
  }

  /// The source of the code running in `frame`'s definition, or `top`
  /// outside any frame.
  pub(crate) fn source_in(&self, frame: Option<&FullyQualifiedName>, top: &Rc<Source>) -> Rc<Source> {
    frame.and_then(|f| self.source_of(f)).unwrap_or_else(|| top.clone())
  }

  /// The source of the code running under `stack`.
  pub(crate) fn source_under(&self, stack: &[StackFrame], top: &Rc<Source>) -> Rc<Source> {
    self.source_in(stack.last().map(|f| &f.name), top)
  }

  /// The sources an uncaught error renders against: its own span's, and
  /// each frame's, whose span is the call site in its caller's code.
  pub(crate) fn error_sources(&self, e: &PactError, top: &Rc<Source>) -> (Rc<Source>, Vec<Rc<Source>>) {
    let frames = (0..e.stack.len())
      .map(|k| self.source_under(&e.stack[..k], top))
      .collect();
    (self.source_under(&e.stack, top), frames)
  }

  /// Whether a script may handle `e`. A failed `load` and an abort must
  /// escape every handler, and so must a native the evaluator does not
  /// implement: a test that expects a failure would otherwise pass for the
  /// wrong reason. A handled error no longer names the source it left.
  pub(crate) fn catchable(&self, e: &PactError) -> bool {
    let mut s = self.session.borrow_mut();
    let catchable =
      s.io_failure.is_none() && !render::is_abort(e) && !matches!(e.kind, ErrorKind::Eval(EvalError::Unsupported(_)));
    if catchable {
      s.error_source = None;
    }
    catchable
  }

  pub(crate) fn take_io_failure(&self) -> Option<IoFailure> {
    self.session.borrow_mut().io_failure.take()
  }

  /// The source to render an uncaught error against.
  pub(crate) fn take_error_source(&self) -> Rc<Source> {
    let mut s = self.session.borrow_mut();
    s.error_source.take().unwrap_or_else(|| s.current.clone())
  }

  /// `loadFile`: reads `path`, relative to the directory of the file being
  /// run, and runs it. `reset` first replaces the machine with a fresh one;
  /// test results and REPL settings survive either way.
  pub(crate) fn load_file(&self, m: &mut Machine, path: &str, reset: bool) -> Result<()> {
    let current = self.current();
    let resolved = resolve(&current.name, path);
    let text = match std::fs::read_to_string(&resolved) {
      Ok(t) => t,
      Err(error) => {
        let text = format!("{resolved}: {error}");
        self.session.borrow_mut().io_failure = Some(IoFailure { path: resolved, error });
        return Err(Box::new(PactError::new(
          ErrorKind::Eval(EvalError::UnknownException(text.into())),
          Vec::new(),
          Span::default(),
        )));
      },
    };
    if reset {
      *m = self.fresh_machine();
    }
    let src = Source::new(&resolved, text);
    if src.is_pact() {
      m.state_mut().loaded.top_level.clear();
    }
    let previous = std::mem::replace(&mut self.session.borrow_mut().current, src.clone());
    let result = self.interpret(m, &src);
    self.session.borrow_mut().current = previous;
    result
  }

  /// Runs code typed at the prompt.
  pub(crate) fn interpret_interactive(&self, m: &mut Machine, code: &str) -> Result<()> {
    let src = Source::new(INTERACTIVE, code);
    self.session.borrow_mut().current = src.clone();
    self.interpret(m, &src)
  }

  /// `interpretReplProgram`: the whole source is parsed before any of it
  /// runs; then each top-level form runs in order, its warnings are
  /// printed and its value traced.
  fn interpret(&self, m: &mut Machine, src: &Rc<Source>) -> Result<()> {
    let parsed = parse(&src.text, src.entry());
    if let Some(e) = parsed.consensus_error() {
      self.leave_with_error(src);
      return Err(render::syntax_error(src, &parsed, e, 0));
    }
    for item in SourceFile::new(&src.text, &parsed).items() {
      let range = item_node(item).byte_range();
      let span = Span {
        start: range.start,
        end: range.end,
        line: src.lines.line_col(&src.text, range.start).line,
      };
      self.session.borrow_mut().in_module = matches!(item, Item::Module(_));
      let result = m.run_item(item, &src.text, &src.lines);
      self.session.borrow_mut().in_module = false;
      match result {
        Ok(v) => {
          self.defined(&v, src);
          self.flush_warnings(m);
          self.display(span, &v);
        },
        Err(e) => {
          self.leave_with_error(src);
          return Err(e);
        },
      }
    }
    Ok(())
  }

  fn defined(&self, v: &CompileValue, src: &Rc<Source>) {
    let mut s = self.session.borrow_mut();
    match v {
      CompileValue::LoadedModule(name, _) | CompileValue::LoadedInterface(name, _) => {
        s.module_sources.insert(name.clone(), src.clone());
      },
      CompileValue::ReplDefinition(_, name) => {
        s.repl_sources.insert(name.clone(), src.clone());
      },
      CompileValue::LoadedImports(_) | CompileValue::Value(_) => {},
    }
  }

  fn leave_with_error(&self, src: &Rc<Source>) {
    let mut s = self.session.borrow_mut();
    if s.error_source.is_none() {
      s.error_source = Some(src.clone());
    }
  }

  fn flush_warnings(&self, m: &mut Machine) {
    for w in std::mem::take(&mut m.state_mut().warnings) {
      self.print(&self.current().location(w.span), &format!("Warning: {}", w.text));
    }
  }

  fn display(&self, span: Span, v: &CompileValue) {
    let text = match v {
      CompileValue::Value(PactValue::Unit) => return,
      CompileValue::Value(v) => v.to_string(),
      other => match &other.to_pact_value() {
        PactValue::String(s) => s.to_string(),
        v => v.to_string(),
      },
    };
    self.trace(&self.current().location(span), &text);
  }
}

impl HostNatives for Host {
  fn lookup(&self, name: &str) -> Option<HostNativeId> {
    let s = self.session.borrow();
    if s.current.is_pact() || (s.in_module && !s.natives_in_modules) {
      return None;
    }
    ReplNative::by_name(name).map(ReplNative::id)
  }

  fn name(&self, id: HostNativeId) -> &'static str {
    ReplNative::from_id(id).map_or("", ReplNative::name)
  }

  fn arity(&self, id: HostNativeId) -> usize {
    ReplNative::from_id(id).map_or(0, ReplNative::arity)
  }

  fn host_apply(&self, id: HostNativeId, argc: usize) -> Option<HostApply> {
    ReplNative::from_id(id).map(|n| n.application(argc))
  }

  fn call(&self, m: &mut Machine, id: HostNativeId, args: Vec<Value>, _ctx: &Rc<Ctx>, span: Span) -> Result<Value> {
    let Some(native) = ReplNative::from_id(id) else {
      return Err(Box::new(PactError::new(
        ErrorKind::Eval(EvalError::Unsupported("unknown host native")),
        m.state().stack.clone(),
        span,
      )));
    };
    let current = self.current();
    let call = Call {
      host: self,
      native,
      span,
      source: self.source_under(&m.state().stack, &current),
    };
    natives::call(&call, m, &args)
  }
}

/// `mangleFilePath`: a path is relative to the directory of the file that
/// loads it, unless that file is the prompt or names no directory.
fn resolve(current: &str, path: &str) -> String {
  let p = Path::new(path);
  let cur = Path::new(current);
  if current == INTERACTIVE || p.is_absolute() {
    return path.to_owned();
  }
  match cur.parent() {
    Some(dir) if !dir.as_os_str().is_empty() => dir.join(p).to_string_lossy().into_owned(),
    _ => path.to_owned(),
  }
}

fn item_node(item: Item<'_>) -> kda_pact_syntax::ast::SyntaxNode<'_> {
  match item {
    Item::Module(n) => n.0,
    Item::Interface(n) => n.0,
    Item::Use(n) => n.0,
    Item::Defun(n) => n.0,
    Item::Defconst(n) => n.0,
    Item::Expr(e) => e.syntax(),
  }
}

#[cfg(test)]
mod tests {
  use super::resolve;

  #[test]
  fn loads_resolve_against_the_loading_file() {
    assert_eq!(resolve("(interactive)", "a/b.repl"), "a/b.repl");
    assert_eq!(resolve("c.repl", "sub/inner.repl"), "sub/inner.repl");
    assert_eq!(resolve("sub/inner.repl", "deeper/d.repl"), "sub/deeper/d.repl");
    assert_eq!(resolve("sub/inner.repl", "/abs/x.pact"), "/abs/x.pact");
  }
}

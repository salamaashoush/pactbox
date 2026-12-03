//! The REPL session the evaluator calls back into: loading and running
//! sources, the state REPL natives keep, and the output channels.

use std::cell::{Cell, Ref, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use kda_pact_db::{MemoryDb, PactDb, StoredModule, TxId, WriteSemantics};
use kda_pact_ir::{HostApply, HostNativeId, Locations, LowerError, LowerErrorKind, ModuleData, SourceName, Span};
use kda_pact_network::ChainId;
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::parse;
use kda_pact_value::{Hash, PactValue, Text};
use kda_pact_vm::error::Result;
use kda_pact_vm::value::Ctx;
use kda_pact_vm::{
  CodeSizes, CompileValue, ErrorKind, EvalError, Flags, GasModel, HostNatives, Machine, PactError, TxEnv, Value,
};

use crate::chains::{Chains, ChainsConfig};
use crate::coverage::{Collector, LcovReport};
use crate::files::{Disk, Files};
use crate::natives::{self, Call, ReplNative};
use crate::output::Output;
use crate::render;
use crate::report::Detail;
use crate::shadow;
use crate::source::{INTERACTIVE, Source};
use crate::{FormGas, TestOutcome, TestResult};

/// What the session starts from, and what `(load f true)` resets to.
#[derive(Clone, Debug)]
pub struct ReplConfig {
  pub gas_model: GasModel,
  /// In whole gas; `None` meters nothing, as the reference's default.
  pub gas_limit: Option<u64>,
  /// The execution flags every transaction starts with.
  pub flags: Flags,
  /// Count the lines, branches and functions evaluated in loaded files.
  pub coverage: bool,
  /// Run on a network of chains rather than one database.
  pub chains: Option<ChainsConfig>,
  /// Where `load` reads files.
  pub files: Arc<dyn Files>,
  /// The database a session starts on, and each reset after.
  pub database: Arc<dyn Database>,
  /// Each package's directory by name, for `(load "@name/...")`.
  pub packages: BTreeMap<String, String>,
  /// Seed the virtual `zk` standard library module into the session's database.
  pub zk_stdlib: bool,
  /// Permit direct and mutual recursion in `defun`s (non-consensus opt-in).
  pub allow_recursion: bool,
}

impl ReplConfig {
  /// Enables table gas metering with an effectively unlimited gas limit so
  /// every form and test reports its gas usage without failing for gas.
  #[must_use]
  pub fn with_gas_report(mut self) -> Self {
    self.gas_model = GasModel::Table;
    self.gas_limit.get_or_insert(u64::MAX);
    self
  }

  /// Seeds the virtual `zk` standard library module into the session's database.
  #[must_use]
  pub fn with_zk_stdlib(mut self, enabled: bool) -> Self {
    self.zk_stdlib = enabled;
    self
  }

  /// Permits direct and mutual recursion in `defun`s for this session.
  #[must_use]
  pub fn with_allow_recursion(mut self, enabled: bool) -> Self {
    self.allow_recursion = enabled;
    self
  }
}

/// Opens the empty database a session starts on.
pub trait Database: std::fmt::Debug + Send + Sync {
  fn open(&self) -> Box<dyn PactDb>;
}

/// The reference REPL's database: in memory, storing modules with their
/// source names and spans.
#[derive(Clone, Copy, Debug, Default)]
pub struct InMemory;

impl Database for InMemory {
  fn open(&self) -> Box<dyn PactDb> {
    Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Span))
  }
}

impl Default for ReplConfig {
  fn default() -> Self {
    Self {
      gas_model: GasModel::Free,
      gas_limit: None,
      flags: Flags::default(),
      coverage: false,
      chains: None,
      files: Arc::new(Disk),
      database: Arc::new(InMemory),
      packages: BTreeMap::new(),
      zk_stdlib: false,
      allow_recursion: false,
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
  /// The innermost source an uncaught error left, which renders it when
  /// its location names no loaded file.
  error_source: Option<Rc<Source>>,
  /// Every file loaded so far, by name, whose lines an error shows.
  loaded: BTreeMap<SourceName, Rc<Source>>,
  io_failure: Option<IoFailure>,
  /// The network a reset starts the session on, `env-chains` sets it.
  pub chains_config: Option<ChainsConfig>,
  /// The network the session runs on, once started.
  pub chains: Option<Chains>,
  /// How many sources are being interpreted, one inside another.
  pub depth: usize,
  /// Counts the networks the session has started on.
  pub generation: u64,
  /// The gas each top-level form of the outermost source used.
  gas: Vec<FormGas>,
}

/// What a [`Listener`] sees of a session.
pub(crate) enum SessionEvent<'a> {
  /// A top-level form of the outermost script is about to run.
  FormStarted(&'a Span),
  /// It ran, using this much milligas; `failed` when it raised an
  /// uncaught error.
  FormFinished {
    milligas: u64,
    failed: bool,
  },
  Recorded(&'a TestResult),
}

/// Returns `false` to stop the run before the form that just started.
pub(crate) type Listener = Box<dyn FnMut(&SessionEvent<'_>) -> bool>;

pub(crate) struct Host {
  me: Weak<Host>,
  config: ReplConfig,
  session: RefCell<Session>,
  coverage: Option<Rc<Collector>>,
  listener: RefCell<Option<Listener>>,
  /// Top-level definitions of scripts named like a native the reference
  /// lacks: theirs wins, as it does on the reference.
  user_names: RefCell<BTreeSet<String>>,
  stopped: Cell<bool>,
}

impl Host {
  pub(crate) fn new(config: ReplConfig, output: Box<dyn Output>) -> Rc<Self> {
    let chains_config = config.chains.clone();
    Rc::new_cyclic(|me| Self {
      me: me.clone(),
      coverage: config.coverage.then(Rc::default),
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
        loaded: BTreeMap::new(),
        io_failure: None,
        chains_config,
        chains: None,
        depth: 0,
        generation: 0,
        gas: Vec::new(),
      }),
      listener: RefCell::new(None),
      user_names: RefCell::new(BTreeSet::new()),
      stopped: Cell::new(false),
    })
  }

  pub(crate) fn set_listener(&self, listener: Option<Listener>) {
    *self.listener.borrow_mut() = listener;
    self.stopped.set(false);
  }

  fn notify(&self, event: &SessionEvent<'_>) -> bool {
    self.listener.borrow_mut().as_mut().is_none_or(|l| l(event))
  }

  pub(crate) fn loaded_names(&self) -> Vec<String> {
    self
      .session
      .borrow()
      .loaded
      .keys()
      .map(|k| k.as_str().to_owned())
      .collect()
  }

  pub(crate) fn session(&self) -> std::cell::RefMut<'_, Session> {
    self.session.borrow_mut()
  }

  pub(crate) fn gas(&self) -> Ref<'_, [FormGas]> {
    Ref::map(self.session.borrow(), |s| s.gas.as_slice())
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
    env.flags = self.config.flags;
    env.allow_recursion = self.config.allow_recursion;
    env
  }

  /// A machine over a new empty database with default state and
  /// environment.
  pub(crate) fn fresh_machine(&self) -> Machine {
    self.machine_over(self.config.database.open())
  }

  fn machine_over(&self, mut db: Box<dyn PactDb>) -> Machine {
    if self.config.zk_stdlib {
      seed_zk_stdlib(db.as_mut());
    }
    let mut m = Machine::new(db, self.default_env());
    if let Some(me) = self.me.upgrade() {
      m.set_host(me);
    }
    m.set_coverage(self.coverage.clone().map(|c| c as Rc<dyn kda_pact_vm::Coverage>));
    m
  }

  /// A machine for a fresh session: over a new network when the session
  /// runs on chains, else over a new empty database.
  pub(crate) fn reset_machine(&self) -> Result<Machine> {
    let Some(config) = self.session.borrow().chains_config.clone() else {
      self.session.borrow_mut().chains = None;
      return Ok(self.fresh_machine());
    };
    self.start_chains(config)
  }

  /// A machine on a new network for `config`, which the session runs on
  /// from now on.
  pub(crate) fn start_chains(&self, config: ChainsConfig) -> Result<Machine> {
    let env = self.default_env();
    let (chains, db) = Chains::start(&config, env.hash.clone()).map_err(|e| {
      Box::new(PactError::new(
        ErrorKind::Eval(EvalError::Unhandled(e.to_string().into())),
        Vec::new(),
        Span::default(),
      ))
    })?;
    if self.config.zk_stdlib {
      chains.for_each_db(seed_zk_stdlib);
    }
    let mut m = self.machine_over(db);
    chains.refresh(&mut m);
    let mut s = self.session.borrow_mut();
    s.chains_config = Some(config);
    s.chains = Some(chains);
    s.generation += 1;
    Ok(m)
  }

  /// Starts the network the session was configured with, unless it runs
  /// on one already.
  pub(crate) fn ensure_chains(&self, m: &mut Machine) -> Result<()> {
    let config = {
      let s = self.session.borrow();
      match (&s.chains_config, &s.chains) {
        (Some(c), None) => c.clone(),
        _ => return Ok(()),
      }
    };
    *m = self.start_chains(config)?;
    Ok(())
  }

  pub(crate) fn coverage(&self) -> Option<LcovReport> {
    self.coverage.as_ref().map(|c| c.report())
  }

  pub(crate) fn print(&self, at: &Span, text: &str) {
    self.session.borrow_mut().output.print(at, text);
  }

  pub(crate) fn trace(&self, at: &Span, text: &str) {
    self.session.borrow_mut().output.trace(at, text);
  }

  pub(crate) fn record(
    &self,
    native: ReplNative,
    name: &str,
    location: Span,
    outcome: TestOutcome,
    detail: Option<Detail>,
  ) {
    let result = TestResult {
      name: name.into(),
      location,
      outcome,
      native: native.overload_of().unwrap_or_else(|| native.name()),
      detail,
    };
    self.session.borrow_mut().results.push(result.clone());
    self.notify(&SessionEvent::Recorded(&result));
  }

  /// The loaded file `name` names.
  pub(crate) fn loaded(&self, name: &SourceName) -> Option<Rc<Source>> {
    self.session.borrow().loaded.get(name).cloned()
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
  /// Loads the file at `path`, running its top-level forms in order; with
  /// `until`, only those that start before that byte offset.
  pub(crate) fn load_file(&self, m: &mut Machine, path: &str, reset: bool, until: Option<u32>) -> Result<()> {
    if let Some(c) = &self.coverage {
      c.loading(path);
    }
    let current = self.current();
    let resolved = resolve(current.name.as_str(), path, &self.config.packages);
    let text = match self.config.files.read(&resolved) {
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
      *m = self.reset_machine()?;
    }
    let src = Source::new(&resolved, text);
    if src.is_pact() {
      m.state_mut().loaded.top_level.clear();
    }
    let previous = std::mem::replace(&mut self.session.borrow_mut().current, src.clone());
    let result = self.interpret(m, &src, until);
    self.session.borrow_mut().current = previous;
    result
  }

  /// Runs code typed at the prompt.
  pub(crate) fn interpret_interactive(&self, m: &mut Machine, code: &str) -> Result<()> {
    let src = Source::new(INTERACTIVE, code);
    self.session.borrow_mut().current = src.clone();
    self.interpret(m, &src, None)
  }

  /// `interpretReplProgram`: the whole source is parsed and checked for
  /// shadowed natives before any of it runs; then each top-level form runs
  /// in order, its warnings are printed and its value traced.
  fn interpret(&self, m: &mut Machine, src: &Rc<Source>, until: Option<u32>) -> Result<()> {
    self.session.borrow_mut().depth += 1;
    let result = self.interpret_forms(m, src, until);
    self.session.borrow_mut().depth -= 1;
    result
  }

  fn interpret_forms(&self, m: &mut Machine, src: &Rc<Source>, until: Option<u32>) -> Result<()> {
    self.session.borrow_mut().loaded.insert(src.name.clone(), src.clone());
    let parsed = parse(&src.text, src.entry());
    if let Some(e) = parsed.consensus_error() {
      self.leave_with_error(src);
      return Err(render::syntax_error(src, &parsed, e, 0));
    }
    let items: Vec<Item<'_>> = SourceFile::new(&src.text, &parsed).items().collect();
    for item in &items {
      if let Err(e) = self.check_shadows(*item, src) {
        self.leave_with_error(src);
        return Err(e);
      }
    }
    for item in items {
      let range = item.syntax().byte_range();
      if until.is_some_and(|u| range.start >= u) || self.stopped.get() {
        break;
      }
      let span = src.source_text().span(range.start, range.end);
      let outermost = self.session.borrow().depth == 1;
      if outermost && !self.notify(&SessionEvent::FormStarted(&span)) {
        self.stopped.set(true);
        break;
      }
      let before = m.gas_used();
      let result = self.run_form(m, item, src, &span);
      if outermost {
        let milligas = m.gas_used().saturating_sub(before);
        self.session.borrow_mut().gas.push(FormGas {
          span: span.clone(),
          milligas,
        });
        self.notify(&SessionEvent::FormFinished {
          milligas,
          failed: result.is_err(),
        });
      }
      if let Err(e) = result {
        self.leave_with_error(src);
        return Err(e);
      }
    }
    Ok(())
  }

  /// Runs a top-level form and traces its value. In a multi-chain session
  /// with no chain selected the form runs on every chain in turn, until it
  /// selects one; a value every chain agrees on is traced once.
  fn run_form(&self, m: &mut Machine, item: Item<'_>, src: &Source, span: &Span) -> Result<()> {
    let targets = {
      let mut s = self.session.borrow_mut();
      let depth = s.depth;
      s.chains.as_mut().and_then(|c| c.begin_broadcast(depth))
    };
    let Some(targets) = targets else {
      let v = self.run_item(m, item, src)?;
      self.flush_warnings(m, &mut Vec::new());
      self.display(span, &v);
      return Ok(());
    };
    let generation = self.session.borrow().generation;
    let mut values = Vec::with_capacity(targets.len());
    let mut warned = Vec::new();
    let mut result = Ok(());
    for cid in targets {
      {
        let mut s = self.session.borrow_mut();
        let s = &mut *s;
        if let Some(chains) = s.chains.as_mut() {
          chains.switch(m, &mut s.tx, cid);
        }
      }
      match self.run_item(m, item, src) {
        Ok(v) => values.push((cid, v)),
        Err(e) => {
          result = Err(e);
          break;
        },
      }
      self.flush_warnings(m, &mut warned);
      let s = self.session.borrow();
      if s.generation != generation || s.chains.as_ref().is_none_or(|c| c.selected().is_some()) {
        break;
      }
    }
    if let Some(chains) = self.session.borrow_mut().chains.as_mut() {
      chains.end_broadcast();
    }
    result?;
    let texts: Vec<(ChainId, Option<String>)> = values.iter().map(|(c, v)| (*c, display_text(v))).collect();
    if texts.windows(2).all(|w| w[0].1 == w[1].1) {
      if let Some((_, Some(text))) = texts.first() {
        self.trace(span, text);
      }
    } else {
      for (cid, text) in texts {
        if let Some(text) = text {
          self.trace(span, &format!("chain {cid}: {text}"));
        }
      }
    }
    Ok(())
  }

  fn run_item(&self, m: &mut Machine, item: Item<'_>, src: &Source) -> Result<CompileValue> {
    let defined = match item {
      Item::Defun(d) => d.name(),
      Item::Defconst(d) => d.name(),
      _ => None,
    };
    if let Some(name) = defined.filter(|_| !src.is_pact()) {
      let name = name.text();
      if ReplNative::by_name(name).is_some_and(ReplNative::extension) {
        self.user_names.borrow_mut().insert(name.to_owned());
      }
    }
    self.session.borrow_mut().in_module = matches!(item, Item::Module(_));
    let result = m.run_item(item, src.source_text());
    let mut s = self.session.borrow_mut();
    s.in_module = false;
    if let (Ok(v), Some(chains)) = (&result, s.chains.as_mut()) {
      chains.ran(v);
    }
    result
  }

  /// The first form that shadows a native prints each shadow and fails on
  /// the first.
  fn check_shadows(&self, item: Item<'_>, src: &Source) -> Result<()> {
    let found = shadow::shadows(item, src.source_text(), !src.is_pact());
    for s in &found {
      self.print(&s.span, &s.notice());
    }
    match found.into_iter().next() {
      None => Ok(()),
      Some(s) => Err(Box::new(PactError::new(
        ErrorKind::Lower(LowerError::new(
          LowerErrorKind::InvalidNativeShadowing(s.name.into()),
          s.span.clone(),
        )),
        Vec::new(),
        s.span,
      ))),
    }
  }

  fn leave_with_error(&self, src: &Rc<Source>) {
    let mut s = self.session.borrow_mut();
    if s.error_source.is_none() {
      s.error_source = Some(src.clone());
    }
  }

  /// Prints the warnings recorded since the last flush, except those in
  /// `printed`, the ones a form running on every chain printed already.
  fn flush_warnings(&self, m: &mut Machine, printed: &mut Vec<(Span, Text)>) {
    for w in std::mem::take(&mut m.state_mut().warnings) {
      let key = (w.span, w.text);
      if printed.contains(&key) {
        continue;
      }
      self.print(&key.0, &format!("Warning: {}", key.1));
      if self.session.borrow().chains.is_some() {
        printed.push(key);
      }
    }
  }

  fn display(&self, span: &Span, v: &CompileValue) {
    if let Some(text) = display_text(v) {
      self.trace(span, &text);
    }
  }
}

impl HostNatives for Host {
  fn lookup(&self, name: &str) -> Option<HostNativeId> {
    let s = self.session.borrow();
    if s.current.is_pact() || (s.in_module && !s.natives_in_modules) {
      return None;
    }
    ReplNative::by_name(name)
      .filter(|n| s.chains.is_some() || !n.multi_chain_only())
      .filter(|n| !n.extension() || !self.user_names.borrow().contains(name))
      .map(ReplNative::id)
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

  fn call(&self, m: &mut Machine, id: HostNativeId, args: Vec<Value>, _ctx: &Rc<Ctx>, span: &Span) -> Result<Value> {
    let Some(native) = ReplNative::from_id(id) else {
      return Err(Box::new(PactError::new(
        ErrorKind::Eval(EvalError::Unsupported("unknown host native")),
        m.state().stack.clone(),
        span.clone(),
      )));
    };
    let call = Call {
      host: self,
      native,
      span,
    };
    natives::call(&call, m, &args)
  }
}

/// `mangleFilePath`: a path is relative to the directory of the file that
/// loads it, unless that file is the prompt or names no directory. A path
/// `@name/rest` is `rest` in the directory of the package `name`.
#[must_use]
pub(crate) fn resolve(current: &str, path: &str, packages: &BTreeMap<String, String>) -> String {
  if let Some((name, rest)) = path.strip_prefix('@').and_then(|p| p.split_once('/'))
    && let Some(root) = packages.get(name)
  {
    return Path::new(root).join(rest).to_string_lossy().into_owned();
  }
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

/// Seeds the virtual `zk` standard library module into `db` if it is not
/// already present.
fn seed_zk_stdlib(db: &mut dyn PactDb) {
  let Some(module) = crate::check::zk_stdlib_ir_module() else {
    return;
  };
  if db.read_module(&module.name).ok().flatten().is_some() {
    return;
  }
  let stored = Arc::new(StoredModule {
    module: ModuleData::Module(module),
    deps: BTreeMap::new(),
  });
  let _ = db.write_module(stored.name(), stored.clone());
  let _ = db.write_module_source(stored.name(), stored.hash(), kda_pact_target::ZK_MODULE_SOURCE.into());
}

/// What tracing a form's value shows; nothing for unit.
fn display_text(v: &CompileValue) -> Option<String> {
  Some(match v {
    CompileValue::Value(PactValue::Unit) => return None,
    CompileValue::Value(v) => v.to_string(),
    other => match &other.to_pact_value() {
      PactValue::String(s) => s.to_string(),
      v => v.to_string(),
    },
  })
}

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;

  use super::resolve;

  #[test]
  fn loads_resolve_against_the_loading_file() {
    assert_eq!(resolve("(interactive)", "a/b.repl", &BTreeMap::new()), "a/b.repl");
    assert_eq!(resolve("c.repl", "sub/inner.repl", &BTreeMap::new()), "sub/inner.repl");
    assert_eq!(
      resolve("sub/inner.repl", "deeper/d.repl", &BTreeMap::new()),
      "sub/deeper/d.repl"
    );
    assert_eq!(
      resolve("sub/inner.repl", "/abs/x.pact", &BTreeMap::new()),
      "/abs/x.pact"
    );
    let packages = BTreeMap::from([("util".to_owned(), "/cache/util".to_owned())]);
    assert_eq!(
      resolve("sub/a.repl", "@util/guards.pact", &packages),
      "/cache/util/guards.pact"
    );
    assert_eq!(resolve("sub/a.repl", "@other/x.pact", &packages), "sub/@other/x.pact");
  }
}

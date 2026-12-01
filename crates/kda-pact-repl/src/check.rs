//! Static checks of a source without running it: every syntax error, every
//! shadowed native, and each module and interface lowered and type
//! checked.
//!
//! Nothing is evaluated, so a module is checked against what the source
//! itself defines: the modules and interfaces before it, those of files it
//! `load`s by a literal path, the namespace a literal `(namespace ...)`
//! selects, and whatever the [`Host`] supplies (an editor supplies the
//! modules of its workspace). A module that needs anything else, such as a
//! module deployed by code the check cannot follow, is reported as not
//! checked rather than as wrong.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_ir::bind::{Binding, Mismatch, Overlap, Rebound};
use kda_pact_ir::{
  Body, Builtin, DefKind, Flags, HostApply, HostNativeId, Literal, LowerEnv, LowerError, LowerErrorKind, ModuleData,
  Span, TopLevel, lower,
};
use kda_pact_syntax::ast::{Expr, Item, ModuleItem, NameParts, SourceFile, SyntaxNode, SyntaxToken};
use kda_pact_syntax::{Parse, SyntaxKind, parse};
use kda_pact_typecheck::{Checker, ModuleSource};
pub use kda_pact_typecheck::{LocalType, ModuleInterface, Related, Signature};
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};

use crate::host::resolve;
use crate::natives::ReplNative;
use crate::render;
use crate::shadow;
use crate::source::Source;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
  Error,
  /// Something the check could not decide.
  Warning,
}

impl Severity {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Error => "error",
      Self::Warning => "warning",
    }
  }
}

/// Which stage reported a diagnostic, with what it found where a tool can
/// act on it.
#[derive(Clone, Debug)]
pub enum DiagnosticKind {
  Syntax,
  /// A variable named like a native.
  Shadowing,
  Lowering(LowerErrorKind),
  /// Lowering needed something the check could not see.
  NotChecked(LowerErrorKind),
  Type,
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
  pub span: Span,
  pub severity: Severity,
  pub message: String,
  pub kind: DiagnosticKind,
  /// Places elsewhere that explain the diagnostic.
  pub related: Vec<Related>,
}

/// What a check reads beyond the source itself.
pub trait Host {
  /// A module or interface the source refers to but neither defines nor
  /// loads.
  fn module(&self, name: &ModuleName) -> Option<ModuleData>;

  /// The text of a file a `load` names, by its resolved path.
  fn read(&self, path: &str) -> Option<Arc<str>>;

  /// Each package's directory by name, for `(load "@name/...")`.
  fn packages(&self) -> &BTreeMap<String, String> {
    static NONE: BTreeMap<String, String> = BTreeMap::new();
    &NONE
  }
}

/// Files from disk and no other modules: what `pact check` sees.
#[derive(Clone, Copy, Debug, Default)]
pub struct Disk;

impl Host for Disk {
  fn module(&self, _: &ModuleName) -> Option<ModuleData> {
    None
  }

  fn read(&self, path: &str) -> Option<Arc<str>> {
    std::fs::read_to_string(path).ok().map(Arc::from)
  }
}

/// A module or interface of the checked source, lowered and typed.
#[derive(Clone, Debug)]
pub struct AnalyzedModule {
  pub data: ModuleData,
  /// Every definition that has a type, in the module's definition order;
  /// empty when the module did not lower.
  pub signatures: Vec<Signature>,
  /// Inferred types for unannotated `let`/`let*` bindings in this module.
  pub locals: Vec<LocalType>,
  pub interface: ModuleInterface,
}

/// Everything a check of one source finds.
#[derive(Clone, Debug, Default)]
pub struct Analysis {
  /// In source order.
  pub diagnostics: Vec<Diagnostic>,
  /// The source's own modules and interfaces that lowered, in source order.
  pub modules: Vec<AnalyzedModule>,
  /// The resolved paths of the files read through `load`.
  pub loaded: Vec<String>,
  /// The modules the host was asked for, and whether it had them.
  pub external: Vec<(ModuleName, bool)>,
}

/// The state lowering sees: what the checked sources have defined so far.
struct Env<'h> {
  host: &'h dyn Host,
  modules: BTreeMap<ModuleName, ModuleData>,
  top_level: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
  namespace: Option<NamespaceName>,
  /// REPL natives resolve: in a script, outside module code unless
  /// `(env-enable-repl-natives true)` came before.
  repl_natives: bool,
  natives_in_modules: bool,
  /// A wildcard `use` or a `load` could not be resolved, so bare top-level
  /// names after it might come from that missing source.
  unresolved_wildcard: bool,
  /// Specific bare names from an unresolved import list or a failed module in
  /// this file.
  unresolved_names: BTreeSet<Text>,
  loaded: Vec<String>,
  external: Vec<(ModuleName, bool)>,
}

impl<'h> Env<'h> {
  fn new(host: &'h dyn Host) -> Self {
    Self {
      host,
      modules: BTreeMap::new(),
      top_level: BTreeMap::new(),
      namespace: None,
      repl_natives: false,
      natives_in_modules: false,
      unresolved_wildcard: false,
      unresolved_names: BTreeSet::new(),
      loaded: Vec::new(),
      external: Vec::new(),
    }
  }

  /// `(load "file" true)`: what the loaded files defined is gone, what
  /// the check has read is kept.
  fn reset(&mut self) {
    let loaded = std::mem::take(&mut self.loaded);
    let external = std::mem::take(&mut self.external);
    *self = Self::new(self.host);
    self.loaded = loaded;
    self.external = external;
  }

  fn find(&mut self, name: &ModuleName) -> Option<ModuleData> {
    if let Some(m) = self.modules.get(name) {
      return Some(m.clone());
    }
    let found = self.host.module(name);
    if !self.external.iter().any(|(n, _)| n == name) {
      self.external.push((name.clone(), found.is_some()));
    }
    found
  }
}

impl LowerEnv for Env<'_> {
  type Error = LowerError;

  fn flags(&self) -> Flags {
    Flags::default()
  }

  fn namespace(&self) -> Option<NamespaceName> {
    self.namespace.clone()
  }

  fn tx_hash(&self) -> Hash {
    Hash(Arc::from(&[][..]))
  }

  fn host_native(&self, name: &str) -> Option<HostNativeId> {
    if self.repl_natives {
      ReplNative::by_name(name).map(ReplNative::id)
    } else {
      None
    }
  }

  fn host_apply(&self, native: HostNativeId, argc: usize) -> Option<HostApply> {
    ReplNative::from_id(native).map(|n| n.application(argc))
  }

  fn lookup_module_data(&mut self, name: &ModuleName, _: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.find(name))
  }

  fn lookup_module(&mut self, name: &ModuleName, _: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.find(name))
  }

  fn top_level(&self, name: &str) -> Option<(FullyQualifiedName, DefKind)> {
    self.top_level.get(name).cloned()
  }

  fn bind_top_level(&mut self, name: Text, fqn: FullyQualifiedName, kind: DefKind) {
    self.top_level.insert(name, (fqn, kind));
  }
}

impl ModuleSource for Env<'_> {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.modules.get(name).cloned().or_else(|| self.host.module(name))
  }
}

/// Every diagnostic of the file `name` with text `text`, a program if it is
/// a `.pact` file and a REPL script otherwise, in source order.
#[must_use]
pub fn check(name: &str, text: &str) -> Vec<Diagnostic> {
  analyze(name, text, &Disk).diagnostics
}

/// Checks the file `name` with text `text`, a program if it is a `.pact`
/// file and a REPL script otherwise, reading what it does not define from
/// `host`.
#[must_use]
pub fn analyze(name: &str, text: &str, host: &dyn Host) -> Analysis {
  analyze_in(name, text, host, None)
}

/// [`analyze`] of a file written in `namespace` when no literal
/// `(namespace ...)` says otherwise, as a package's sources are.
#[must_use]
pub fn analyze_in(name: &str, text: &str, host: &dyn Host, namespace: Option<&NamespaceName>) -> Analysis {
  let src = Source::new(name, text);
  let parsed = parse(&src.text, src.entry());
  analyze_parsed_source(&src, &parsed, host, namespace)
}

/// [`analyze_in`] reusing an already-parsed syntax tree (avoids double-parsing
/// in the language server).
#[must_use]
pub fn analyze_parsed(
  name: &str,
  text: &str,
  parsed: &Parse,
  host: &dyn Host,
  namespace: Option<&NamespaceName>,
) -> Analysis {
  analyze_parsed_source(&Source::new(name, text), parsed, host, namespace)
}

fn analyze_parsed_source(
  src: &Rc<Source>,
  parsed: &Parse,
  host: &dyn Host,
  namespace: Option<&NamespaceName>,
) -> Analysis {
  let mut env = Env::new(host);
  env.namespace = namespace.cloned();
  let mut found = Found::default();
  run_parsed(src, parsed, &mut env, Some(&mut found), &mut Vec::new());
  found.diagnostics.sort_by_key(|d| (d.span.start.line, d.span.start.col));
  Analysis {
    diagnostics: found.diagnostics,
    modules: found.modules,
    loaded: env.loaded,
    external: env.external,
  }
}

/// What the check of the file itself collects; files it loads only define.
#[derive(Default)]
struct Found {
  diagnostics: Vec<Diagnostic>,
  modules: Vec<AnalyzedModule>,
}

/// Checks `src` against `env`, reporting into `out` when it is the file
/// being checked and only collecting definitions when it is one it loads.
/// `loading` holds the files being loaded, so a load cycle stops.
fn run(src: &Rc<Source>, env: &mut Env<'_>, out: Option<&mut Found>, loading: &mut Vec<String>) {
  let parsed = parse(&src.text, src.entry());
  run_parsed(src, &parsed, env, out, loading);
}

fn run_parsed(
  src: &Rc<Source>,
  parsed: &Parse,
  env: &mut Env<'_>,
  mut out: Option<&mut Found>,
  loading: &mut Vec<String>,
) {
  if !parsed.errors.is_empty()
    && let Some(Found { diagnostics: out, .. }) = out.as_deref_mut()
  {
    let end = u32::try_from(src.text.trim_end().len()).unwrap_or(u32::MAX);
    let mut seen: Vec<Span> = Vec::new();
    for e in &parsed.errors {
      let error = render::syntax_error(src, parsed, e, end);
      if seen.contains(&error.span) {
        continue;
      }
      seen.push(error.span.clone());
      out.push(Diagnostic {
        span: error.span.clone(),
        severity: Severity::Error,
        message: error.to_string(),
        kind: DiagnosticKind::Syntax,
        related: Vec::new(),
      });
    }
  }
  let script = !src.is_pact();
  let items: Vec<Item<'_>> = SourceFile::new(&src.text, parsed).items().collect();
  for &item in &items {
    if has_syntax_error(item.syntax()) {
      record_broken_item(item, env);
      continue;
    }
    if let Some(out) = out.as_deref_mut() {
      for s in shadow::shadows(item, src.source_text(), script) {
        out.diagnostics.push(Diagnostic {
          message: s.notice(),
          span: s.span,
          severity: Severity::Error,
          kind: DiagnosticKind::Shadowing,
          related: Vec::new(),
        });
      }
    }
    match item {
      Item::Module(_) | Item::Interface(_) => {
        env.repl_natives = script && env.natives_in_modules;
        let lowered = lower(item, src.source_text(), env);
        if let Some(out) = out.as_deref_mut() {
          match &lowered {
            Ok(l) => typecheck(&l.top_level, item, env, out),
            Err(e) => out.diagnostics.push(lowering_failure(e, env, false)),
          }
        }
        match lowered {
          Ok(l) => define(l.top_level, env),
          Err(_) => record_module_def_names(item, env),
        }
      },
      Item::Use(u) => {
        env.repl_natives = script;
        if let Err(e) = lower(item, src.source_text(), env) {
          record_unresolved_use(u, env);
          if let Some(out) = out.as_deref_mut() {
            out.diagnostics.push(lowering_failure(&e, env, true));
          }
        }
      },
      Item::Defun(_) | Item::Defconst(_) => {
        env.repl_natives = script;
        if let Err(e) = lower(item, src.source_text(), env)
          && let Some(out) = out.as_deref_mut()
        {
          out.diagnostics.push(lowering_failure(&e, env, true));
        }
      },
      Item::Expr(e) => {
        directive(e, src, env, loading);
        if let Some(out) = out.as_deref_mut() {
          env.repl_natives = script;
          if let Err(err) = lower(item, src.source_text(), env) {
            out.diagnostics.push(lowering_failure(&err, env, true));
          }
        }
      },
    }
  }
}

fn has_syntax_error(node: SyntaxNode<'_>) -> bool {
  node.kind() == SyntaxKind::Error || node.child_nodes().any(has_syntax_error)
}

fn record_broken_item(item: Item<'_>, env: &mut Env<'_>) {
  match item {
    Item::Module(_) | Item::Interface(_) => record_module_def_names(item, env),
    Item::Use(u) => record_unresolved_use(u, env),
    _ => {
      if contains_use_or_load(item.syntax()) {
        env.unresolved_wildcard = true;
      }
    },
  }
}

fn contains_use_or_load(node: SyntaxNode<'_>) -> bool {
  node
    .tokens()
    .any(|t| t.kind() == SyntaxKind::UseKw || (t.kind() == SyntaxKind::Ident && t.text() == "load"))
    || node.child_nodes().any(contains_use_or_load)
}

fn record_unresolved_use(u: kda_pact_syntax::ast::Use<'_>, env: &mut Env<'_>) {
  match u.imports() {
    Some(imports) => {
      for tok in imports {
        env.unresolved_names.insert(Text::from(tok.text()));
      }
    },
    None => env.unresolved_wildcard = true,
  }
}

fn record_module_def_names(item: Item<'_>, env: &mut Env<'_>) {
  let items: Vec<ModuleItem<'_>> = match item {
    Item::Module(m) => m.items().collect(),
    Item::Interface(i) => i.items().collect(),
    _ => return,
  };
  for member in items {
    let name = match member {
      ModuleItem::Defun(d) => d.name(),
      ModuleItem::Defcap(d) => d.name(),
      ModuleItem::Defconst(d) => d.name(),
      ModuleItem::Defschema(d) => d.name(),
      ModuleItem::Deftable(d) => d.name(),
      ModuleItem::Defpact(d) => d.name(),
      ModuleItem::Use(_) | ModuleItem::Implements(_) | ModuleItem::Bless(_) => None,
    };
    if let Some(tok) = name {
      env.unresolved_names.insert(Text::from(tok.text()));
    }
  }
}

/// A module or interface installed: known by name, and its members at top
/// level, as the VM leaves them after installing it.
fn define(top_level: TopLevel, env: &mut Env<'_>) {
  let data = match top_level {
    TopLevel::Module(m) => ModuleData::Module(Arc::new(m)),
    TopLevel::Interface(i) => ModuleData::Interface(Arc::new(i)),
    _ => return,
  };
  let members: Vec<(Text, DefKind)> = match &data {
    ModuleData::Module(m) => m.defs.iter().map(|d| (Text::from(d.name()), d.kind())).collect(),
    ModuleData::Interface(i) => i
      .defs
      .iter()
      .filter_map(|d| Some((Text::from(d.name()), d.kind()?)))
      .collect(),
  };
  for (name, kind) in members {
    let fqn = FullyQualifiedName {
      module: data.name().clone(),
      name: name.clone(),
      hash: data.hash().clone(),
    };
    env.top_level.insert(name, (fqn, kind));
  }
  env.modules.insert(data.name().clone(), data);
}

fn typecheck(lowered: &TopLevel, item: Item<'_>, env: &Env<'_>, out: &mut Found) {
  let (report, data) = match lowered {
    TopLevel::Module(m) => {
      let m = Arc::new(m.clone());
      (Checker::new(env).check_module(&m), ModuleData::Module(m))
    },
    TopLevel::Interface(i) => (
      Checker::new(env).check_interface(i),
      ModuleData::Interface(Arc::new(i.clone())),
    ),
    _ => return,
  };
  out
    .diagnostics
    .extend(report.diagnostics.into_iter().map(|d| Diagnostic {
      span: d.span,
      severity: Severity::Error,
      message: d.message,
      kind: DiagnosticKind::Type,
      related: d.related,
    }));
  out.modules.push(AnalyzedModule {
    interface: ModuleInterface::new(&data, &report.signatures, Some(item)),
    data,
    signatures: report.signatures,
    locals: report.locals,
  });
}

/// A module or interface the check has not seen may exist when the script
/// runs, and a module's hash is only known once its constants are
/// evaluated, so neither is an error here.
fn lowering_failure(e: &LowerError, env: &Env<'_>, top_level: bool) -> Diagnostic {
  use LowerErrorKind as K;
  let reason = match &e.kind {
    K::NoSuchModule(_) | K::NoSuchInterface(_) | K::ModuleDoesNotExist(_) => {
      Some("it is not defined by this file or a file it loads")
    },
    K::NoSuchModuleMember(m, _) if !env.modules.contains_key(m) && env.host.module(m).is_none() => {
      Some("the module is not defined by this file or a file it loads")
    },
    K::InvalidImportModuleHash(..) => Some("module hashes are only known when the code runs"),
    K::UnboundTermVariable(name) | K::UnboundTypeVariable(name)
      if top_level && (env.unresolved_wildcard || env.unresolved_names.contains(name)) =>
    {
      Some("an earlier `use` or `load` could not be resolved")
    },
    _ => None,
  };
  if let Some(reason) = reason {
    Diagnostic {
      span: e.span.clone(),
      severity: Severity::Warning,
      message: format!("not checked: {e}; {reason}"),
      kind: DiagnosticKind::NotChecked(e.kind.clone()),
      related: Vec::new(),
    }
  } else {
    Diagnostic {
      span: e.span.clone(),
      severity: Severity::Error,
      message: e.to_string(),
      kind: DiagnosticKind::Lowering(e.kind.clone()),
      related: Vec::new(),
    }
  }
}

/// The top-level forms that change what later forms are lowered against:
/// `(load "file")`, `(load "file" reset)`, `(namespace 'ns)` and
/// `(env-enable-repl-natives b)` with literal arguments.
fn directive(e: Expr<'_>, src: &Rc<Source>, env: &mut Env<'_>, loading: &mut Vec<String>) {
  let Expr::App(app) = e else { return };
  let Some(Expr::Var(head)) = app.head() else { return };
  let Some(NameParts::Bare(head)) = head.parts() else {
    return;
  };
  let args: Vec<Expr<'_>> = app.args().collect();
  match (head.text(), args.as_slice()) {
    ("namespace", [Expr::String(ns)]) => {
      if let Some(ns) = ns.token().and_then(SyntaxToken::string_value) {
        env.namespace = (!ns.is_empty()).then(|| NamespaceName(ns.into()));
      }
    },
    ("env-enable-repl-natives", [Expr::Bool(b)]) => env.natives_in_modules = b.value(),
    ("load", [Expr::String(path), after @ ..]) if src.entry() == kda_pact_syntax::Entry::Repl => {
      let Some(path) = path.token().and_then(SyntaxToken::string_value) else {
        return;
      };
      let reset = matches!(after, [Expr::Bool(b)] if b.value());
      let resolved = resolve(src.name.as_str(), &path, env.host.packages());
      if loading.contains(&resolved) {
        return;
      }
      if !env.loaded.contains(&resolved) {
        env.loaded.push(resolved.clone());
      }
      let Some(text) = env.host.read(&resolved) else {
        env.unresolved_wildcard = true;
        return;
      };
      if reset {
        env.reset();
      }
      let namespace = env.namespace.clone();
      loading.push(resolved.clone());
      run(&Source::new(&resolved, &*text), env, None, loading);
      loading.pop();
      env.namespace = namespace;
    },
    _ => {},
  }
}

/// A file to deploy, lowered under a namespace binding: the text a chain
/// is sent, with exactly the binding's sites rewritten, and the modules
/// and interfaces it installs as the binding lowered them.
#[derive(Clone, Debug)]
pub struct BoundFile {
  pub text: String,
  pub rebound: Vec<Rebound>,
  pub modules: Vec<ModuleData>,
}

#[derive(Clone, Debug)]
pub enum BindError {
  Syntax(Box<Diagnostic>),
  Lower(Box<LowerError>),
  Overlap(Box<Overlap>),
  /// The rewritten text lowers to a different module than the binding did.
  Mismatch(Box<Mismatch>),
}

impl BindError {
  /// The file uses a module or interface the host does not have yet,
  /// which a file bound later could define.
  #[must_use]
  pub fn lacks_module(&self) -> bool {
    matches!(
      self,
      Self::Lower(e) if matches!(
        e.kind,
        LowerErrorKind::NoSuchModule(_)
          | LowerErrorKind::NoSuchInterface(_)
          | LowerErrorKind::ModuleDoesNotExist(_)
          | LowerErrorKind::NoSuchModuleMember(..)
      )
    )
  }
}

impl std::fmt::Display for BindError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Syntax(d) => write!(f, "{}", d.message),
      Self::Lower(e) => write!(f, "{}: {e}", e.span),
      Self::Overlap(e) => write!(f, "{e}"),
      Self::Mismatch(e) => write!(f, "{e}"),
    }
  }
}

impl std::error::Error for BindError {}

/// Lowers the program `text` in `namespace` under `binding`, rewrites the
/// sites the binding changed, lowers the rewritten text again with no
/// binding against the same host, and refuses unless every module and
/// interface hashes as the binding lowered it. A literal `(namespace ...)`
/// in the file moves the namespace, as it does on chain.
///
/// # Errors
///
/// A syntax error, a form that does not lower (every form must, including
/// top-level expressions, or a site in it could be missed), overlapping
/// sites, or a mismatch.
pub fn bind_file(
  name: &str,
  text: &str,
  host: &dyn Host,
  namespace: Option<&NamespaceName>,
  binding: &Binding,
) -> Result<BoundFile, BindError> {
  let (bound, rebound) = bind_pass(name, text, host, namespace, Some(binding))?;
  let emitted = kda_pact_ir::bind::rewrite(text, &rebound).map_err(|e| BindError::Overlap(Box::new(e)))?;
  let (unbound, _) = bind_pass(name, &emitted, host, namespace, None)?;
  for (b, u) in bound.iter().zip(&unbound) {
    kda_pact_ir::bind::check(b, u).map_err(|e| BindError::Mismatch(Box::new(e)))?;
  }
  let modules = bound
    .into_iter()
    .filter_map(|t| match t {
      TopLevel::Module(m) => Some(ModuleData::Module(Arc::new(m))),
      TopLevel::Interface(i) => Some(ModuleData::Interface(Arc::new(i))),
      _ => None,
    })
    .collect();
  Ok(BoundFile {
    text: emitted,
    rebound,
    modules,
  })
}

fn bind_pass(
  name: &str,
  text: &str,
  host: &dyn Host,
  namespace: Option<&NamespaceName>,
  binding: Option<&Binding>,
) -> Result<(Vec<TopLevel>, Vec<Rebound>), BindError> {
  let src = Source::new(name, text);
  let parsed = parse(&src.text, kda_pact_syntax::Entry::Program);
  if let Some(e) = parsed.errors.first() {
    let error = render::syntax_error(&src, &parsed, e, 0);
    return Err(BindError::Syntax(Box::new(Diagnostic {
      span: error.span.clone(),
      severity: Severity::Error,
      message: error.to_string(),
      kind: DiagnosticKind::Syntax,
      related: Vec::new(),
    })));
  }
  let mut env = Env::new(host);
  env.namespace = namespace.cloned();
  let mut forms = Vec::new();
  let mut sites = Vec::new();
  for item in SourceFile::new(&src.text, &parsed).items() {
    let lowered = match binding {
      Some(binding) => lower(
        item,
        src.source_text(),
        &mut kda_pact_ir::bind::Bound { env: &mut env, binding },
      ),
      None => lower(item, src.source_text(), &mut env),
    }
    .map_err(|e| BindError::Lower(Box::new(e)))?;
    sites.extend(lowered.rebound);
    if let TopLevel::Term(body) = &lowered.top_level
      && let Some(ns) = literal_namespace(body)
    {
      env.namespace = Some(ns);
    }
    define(lowered.top_level.clone(), &mut env);
    forms.push(lowered.top_level);
  }
  Ok((forms, sites))
}

/// `(namespace "ns")` with a literal argument.
fn literal_namespace(body: &Body) -> Option<NamespaceName> {
  let kda_pact_ir::Expr::App { func, args } = body.expr(body.root()) else {
    return None;
  };
  let (kda_pact_ir::Expr::Builtin(Builtin::Namespace), [arg]) = (body.expr(*func), args.as_slice()) else {
    return None;
  };
  match body.expr(*arg) {
    kda_pact_ir::Expr::Const(Literal::String(ns)) if !ns.is_empty() => Some(NamespaceName(ns.clone())),
    _ => None,
  }
}

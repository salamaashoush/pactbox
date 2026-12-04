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
use std::sync::{Arc, OnceLock};

use kda_pact_ir::bind::{Binding, Mismatch, Overlap, Rebound};
use kda_pact_ir::{
  Body, Builtin, DefKind, Flags, HostApply, HostNativeId, Literal, LowerEnv, LowerError, LowerErrorKind, LowerOptions,
  Lowered, Module, ModuleData, ModuleExtended, Span, TopLevel, lower, lower_with,
};
use kda_pact_syntax::ast::{Expr, Item, ModuleItem, NameParts, SourceFile, SyntaxNode, SyntaxToken};
use kda_pact_syntax::{Parse, SyntaxKind, parse, parse_with};
use kda_pact_target::{
  DIAG_TARGET_INCOMPATIBLE, ModuleMeta, TargetDiagnostic, TargetId, TargetItem, TargetProfile, TargetRegistry,
  ZK_MODULE_NAME, ZK_MODULE_SOURCE, ZK_VIRTUAL_URI, check_target, kadena_profile, module_needs_zk_stdlib,
  module_uses_zk, parse_module_meta,
};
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

impl<H: Host + ?Sized> Host for &H {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    (**self).module(name)
  }

  fn read(&self, path: &str) -> Option<Arc<str>> {
    (**self).read(path)
  }

  fn packages(&self) -> &BTreeMap<String, String> {
    (**self).packages()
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

struct ZkLowerEnv;

impl LowerEnv for ZkLowerEnv {
  type Error = LowerError;

  fn flags(&self) -> Flags {
    Flags::default()
  }

  fn namespace(&self) -> Option<NamespaceName> {
    None
  }

  fn tx_hash(&self) -> Hash {
    Hash(Arc::from(kda_pact_crypto::blake2b_256(b"").as_slice()))
  }

  fn host_native(&self, _: &str) -> Option<HostNativeId> {
    None
  }

  fn host_apply(&self, _: HostNativeId, _: usize) -> Option<HostApply> {
    None
  }

  fn lookup_module_data(&mut self, _: &ModuleName, _: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(None)
  }

  fn lookup_module(&mut self, _: &ModuleName, _: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(None)
  }

  fn top_level(&self, _: &str) -> Option<(FullyQualifiedName, DefKind)> {
    None
  }

  fn bind_top_level(&mut self, _: Text, _: FullyQualifiedName, _: DefKind) {}
}

fn lower_zk_stdlib_module() -> Option<Arc<Module>> {
  let src = Source::new(ZK_VIRTUAL_URI, ZK_MODULE_SOURCE);
  let parsed = parse(&src.text, src.entry());
  if !parsed.errors.is_empty() {
    return None;
  }
  let item = SourceFile::new(&src.text, &parsed).items().next()?;
  let mut env = ZkLowerEnv;
  let lowered = lower(item, src.source_text(), &mut env).ok()?;
  let TopLevel::Module(mut module) = lowered.top_level else {
    return None;
  };
  kda_pact_ir::hash::hash_module(&mut module);
  Some(Arc::new(module))
}

/// Cached lowered and hashed IR for the virtual `zk` standard library module.
#[must_use]
pub fn zk_stdlib_ir_module() -> Option<Arc<Module>> {
  static MODULE: OnceLock<Option<Arc<Module>>> = OnceLock::new();
  MODULE.get_or_init(lower_zk_stdlib_module).clone()
}

/// Returns the lowered virtual `zk` standard library module as [`ModuleData`].
#[must_use]
pub fn zk_stdlib_module() -> Option<ModuleData> {
  zk_stdlib_ir_module().map(ModuleData::Module)
}

/// [`Host`] decorator that resolves the virtual `zk` standard library module
/// (`kda_pact_target::ZK_MODULE_SOURCE`) while delegating all other module,
/// file, and package lookups to `inner`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ZkStdlibHost<H> {
  inner: H,
}

impl<H> ZkStdlibHost<H> {
  /// Wraps `inner` so lookups for module `"zk"` (in the root namespace) fall
  /// back to the virtual `zk` standard library.
  #[must_use]
  pub const fn new(inner: H) -> Self {
    Self { inner }
  }

  /// Borrows the wrapped host.
  #[must_use]
  pub const fn inner(&self) -> &H {
    &self.inner
  }

  /// Unwraps the decorator, returning the inner host.
  #[must_use]
  pub fn into_inner(self) -> H {
    self.inner
  }
}

impl<H: Host> Host for ZkStdlibHost<H> {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    if let Some(module) = self.inner.module(name) {
      return Some(module);
    }
    if name.namespace.is_none() && name.name.as_ref() == ZK_MODULE_NAME {
      return zk_stdlib_module();
    }
    None
  }

  fn read(&self, path: &str) -> Option<Arc<str>> {
    self.inner.read(path)
  }

  fn packages(&self) -> &BTreeMap<String, String> {
    self.inner.packages()
  }
}

/// Controls whether the virtual `zk` standard library module is exposed during
/// target-aware static checking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZkStdlibMode {
  /// Expose automatically when the active target supports ZK or the source
  /// references `zk.*` / `(use zk ...)`.
  Auto,
  /// Always expose the virtual `zk` standard library module.
  Enabled,
  /// Never inject the virtual `zk` standard library module.
  Disabled,
}

/// Options for target-aware static checking ([`analyze_with_target`] and
/// [`analyze_parsed_with_target`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckOptions {
  /// Compilation/analysis target (`TargetId::kadena()` by default).
  pub target: TargetId,
  /// Recursion and the extended language. Files the source `load`s are
  /// parsed under the same extensions.
  pub lower: LowerOptions,
  /// Expose the virtual `zk` standard library module during checking.
  /// Honored strictly when [`Self::zk_stdlib_mode`] is `None`.
  pub zk_stdlib: bool,
  /// Optional tri-state override (`Auto`, `Enabled`, `Disabled`) for virtual
  /// `zk` stdlib injection.
  pub zk_stdlib_mode: Option<ZkStdlibMode>,
}

impl Default for CheckOptions {
  fn default() -> Self {
    Self {
      target: TargetId::kadena(),
      lower: LowerOptions::default(),
      zk_stdlib: false,
      zk_stdlib_mode: None,
    }
  }
}

impl CheckOptions {
  /// Constructs options targeting `target`, automatically enabling `zk_stdlib`
  /// when the built-in target profile supports ZK.
  #[must_use]
  pub fn for_target(target: TargetId) -> Self {
    let registry = TargetRegistry::with_builtins();
    let zk_stdlib = registry
      .resolve(target.as_str())
      .is_some_and(TargetProfile::supports_zk);
    Self {
      target,
      lower: LowerOptions::default(),
      zk_stdlib,
      zk_stdlib_mode: None,
    }
  }

  /// Sets an explicit [`ZkStdlibMode`] (`Auto`, `Enabled`, or `Disabled`).
  #[must_use]
  pub const fn with_zk_stdlib_mode(mut self, mode: ZkStdlibMode) -> Self {
    self.zk_stdlib_mode = Some(mode);
    self
  }
}

/// Result of target-aware static checking: the standard [`Analysis`] alongside
/// parsed `@model` target metadata and target/taint diagnostics.
#[derive(Clone, Debug, Default)]
pub struct TargetAnalysis {
  pub analysis: Analysis,
  /// Parsed `@model` target metadata per lowered module, in source order.
  pub module_meta: Vec<(ModuleName, ModuleMeta)>,
  /// Diagnostics emitted by target metadata parsing, target validation, and
  /// privacy taint analysis.
  pub target_diagnostics: Vec<TargetDiagnostic>,
}

impl TargetAnalysis {
  /// The source's lowered modules, each with its `@model` metadata, in
  /// source order.
  #[must_use]
  pub fn lowered_modules(&self) -> Vec<(Arc<Module>, ModuleMeta)> {
    self
      .analysis
      .modules
      .iter()
      .filter_map(|analyzed| match &analyzed.data {
        ModuleData::Module(module) => {
          let meta = self
            .module_meta
            .iter()
            .find(|(name, _)| *name == module.name)
            .map(|(_, meta)| meta.clone())
            .unwrap_or_default();
          Some((Arc::clone(module), meta))
        },
        ModuleData::Interface(_) => None,
      })
      .collect()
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
  /// The source's own top-level terms, `defun`s and `defconst`s that
  /// carried extended types, with those types, in source order.
  pub forms: Vec<(Span, ModuleExtended)>,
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
  lower_options: LowerOptions,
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
      lower_options: LowerOptions::default(),
      loaded: Vec::new(),
      external: Vec::new(),
    }
  }

  /// `(load "file" true)`: what the loaded files defined is gone, what
  /// the check has read is kept.
  fn reset(&mut self) {
    let loaded = std::mem::take(&mut self.loaded);
    let external = std::mem::take(&mut self.external);
    let lower_options = self.lower_options;
    *self = Self::new(self.host);
    self.loaded = loaded;
    self.external = external;
    self.lower_options = lower_options;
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
  analyze_parsed_source(&src, &parsed, host, namespace, LowerOptions::default())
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
  analyze_parsed_source(
    &Source::new(name, text),
    parsed,
    host,
    namespace,
    LowerOptions::default(),
  )
}

/// Target-aware counterpart to [`analyze_in`]: lowers and typechecks `text`
/// under `options`, serving the virtual `zk` standard library when needed and
/// running `kda-pact-target` metadata parsing, target validation, and privacy
/// taint analysis for non-default targets or ZK modules.
#[must_use]
pub fn analyze_with_target(
  name: &str,
  text: &str,
  host: &dyn Host,
  namespace: Option<&NamespaceName>,
  options: &CheckOptions,
) -> TargetAnalysis {
  let src = Source::new(name, text);
  let parsed = parse_with(&src.text, src.entry(), options.lower.parse_options());
  analyze_parsed_source_with_target(&src, &parsed, host, namespace, options)
}

/// Target-aware counterpart to [`analyze_parsed`], reusing an already-parsed
/// syntax tree.
#[must_use]
pub fn analyze_parsed_with_target(
  name: &str,
  text: &str,
  parsed: &Parse,
  host: &dyn Host,
  namespace: Option<&NamespaceName>,
  options: &CheckOptions,
) -> TargetAnalysis {
  analyze_parsed_source_with_target(&Source::new(name, text), parsed, host, namespace, options)
}

fn analyze_parsed_source_with_target(
  src: &Rc<Source>,
  parsed: &Parse,
  host: &dyn Host,
  namespace: Option<&NamespaceName>,
  options: &CheckOptions,
) -> TargetAnalysis {
  let registry = TargetRegistry::with_builtins();
  let mut target_diagnostics = Vec::new();
  let profile = if let Some(p) = registry.resolve(options.target.as_str()) {
    p.clone()
  } else {
    target_diagnostics.push(TargetDiagnostic::error(
      DIAG_TARGET_INCOMPATIBLE,
      format!("unknown target `{}`", options.target),
    ));
    kadena_profile()
  };

  let lower_options = LowerOptions {
    allow_recursion: options.lower.allow_recursion || profile.allow_recursion,
    ..options.lower
  };
  let use_zk_host = match options.zk_stdlib_mode {
    Some(ZkStdlibMode::Enabled) => true,
    Some(ZkStdlibMode::Disabled) => false,
    Some(ZkStdlibMode::Auto) => profile.supports_zk() || module_uses_zk(&src.text),
    None => options.zk_stdlib,
  };
  let analysis = if use_zk_host {
    let zk_host = ZkStdlibHost::new(host);
    analyze_parsed_source(src, parsed, &zk_host, namespace, lower_options)
  } else {
    analyze_parsed_source(src, parsed, host, namespace, lower_options)
  };

  let is_non_default = profile.id.as_str() != TargetId::KADENA;
  let mut module_meta = Vec::new();
  for analyzed in &analysis.modules {
    let module = match &analyzed.data {
      ModuleData::Module(module) => module,
      ModuleData::Interface(interface) => {
        target_diagnostics.extend(check_target(TargetItem::Interface(interface), &profile));
        continue;
      },
    };
    let (meta, meta_diags) = parse_module_meta(module);
    let is_zk_module =
      meta.has_zk_annotations() || !meta.targets.is_empty() || module_needs_zk_stdlib(module, &meta, &profile);
    if !meta_diags.is_empty() || is_non_default || is_zk_module {
      target_diagnostics.extend(meta_diags);
    }
    if is_non_default || is_zk_module || !module.extended.is_empty() {
      target_diagnostics.extend(check_target(TargetItem::Module(module, &meta), &profile));
    }
    module_meta.push((module.name.clone(), meta));
  }
  for (span, extended) in &analysis.forms {
    target_diagnostics.extend(check_target(TargetItem::Form(extended, span), &profile));
  }

  TargetAnalysis {
    analysis,
    module_meta,
    target_diagnostics,
  }
}

fn analyze_parsed_source(
  src: &Rc<Source>,
  parsed: &Parse,
  host: &dyn Host,
  namespace: Option<&NamespaceName>,
  lower_options: LowerOptions,
) -> Analysis {
  let mut env = Env::new(host);
  env.namespace = namespace.cloned();
  env.lower_options = lower_options;
  let mut found = Found::default();
  run_parsed(src, parsed, &mut env, Some(&mut found), &mut Vec::new());
  found.diagnostics.sort_by_key(|d| (d.span.start.line, d.span.start.col));
  Analysis {
    diagnostics: found.diagnostics,
    modules: found.modules,
    forms: found.forms,
    loaded: env.loaded,
    external: env.external,
  }
}

/// What the check of the file itself collects; files it loads only define.
#[derive(Default)]
struct Found {
  diagnostics: Vec<Diagnostic>,
  modules: Vec<AnalyzedModule>,
  forms: Vec<(Span, ModuleExtended)>,
}

/// Checks `src` against `env`, reporting into `out` when it is the file
/// being checked and only collecting definitions when it is one it loads.
/// `loading` holds the files being loaded, so a load cycle stops.
fn run(src: &Rc<Source>, env: &mut Env<'_>, out: Option<&mut Found>, loading: &mut Vec<String>) {
  let parsed = parse_with(&src.text, src.entry(), env.lower_options.parse_options());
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
        let opts = env.lower_options;
        let lowered = lower_with(item, src.source_text(), env, opts);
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
        let opts = env.lower_options;
        if let Err(e) = lower_with(item, src.source_text(), env, opts) {
          record_unresolved_use(u, env);
          if let Some(out) = out.as_deref_mut() {
            out.diagnostics.push(lowering_failure(&e, env, true));
          }
        }
      },
      Item::Defun(_) | Item::Defconst(_) => {
        env.repl_natives = script;
        let opts = env.lower_options;
        let lowered = lower_with(item, src.source_text(), env, opts);
        if let Some(out) = out.as_deref_mut() {
          record_form(lowered, item, src, env, out);
        }
      },
      Item::Expr(e) => {
        directive(e, src, env, loading);
        if let Some(out) = out.as_deref_mut() {
          env.repl_natives = script;
          let opts = env.lower_options;
          let lowered = lower_with(item, src.source_text(), env, opts);
          record_form(lowered, item, src, env, out);
        }
      },
    }
  }
}

fn record_form(lowered: Result<Lowered, LowerError>, item: Item<'_>, src: &Source, env: &Env<'_>, out: &mut Found) {
  match lowered {
    Ok(l) if !l.extended.is_empty() => {
      let range = item.syntax().byte_range();
      out
        .forms
        .push((src.source_text().span(range.start, range.end), l.extended));
    },
    Ok(_) => {},
    Err(e) => out.diagnostics.push(lowering_failure(&e, env, true)),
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
      ModuleItem::Defcircuit(d) => d.name(),
      ModuleItem::Defledger(d) => d.name(),
      ModuleItem::Defenum(d) => d.name(),
      ModuleItem::Definit(_) | ModuleItem::Use(_) | ModuleItem::Implements(_) | ModuleItem::Bless(_) => None,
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

//! The check pipeline's analysis of each file (`kda_pact_repl::check`),
//! computed on demand and cached until something it read changes.
//!
//! - Reuses `FileModel::parse` via `analyze_parsed` / `analyze_parsed_with_target`
//!   (no double-parsing).
//! - Module dependencies validate against `FileModel::interface_hash`
//!   (early-cutoff: editing whitespace, comments, or typed function bodies
//!   does not invalidate downstream files).
//! - Single-flight deduplication prevents concurrent worker threads from
//!   redundantly analyzing the same edited file.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use kda_pact_ir::{
  DefKind as IrDefKind, Flags, HostApply, HostNativeId, LowerEnv, LowerError, LowerErrorKind, LowerOptions, ModuleData,
  SourceName, SourceText, Span as IrSpan, TopLevel, lower_with,
};
use kda_pact_repl::ReplNative;
use kda_pact_repl::check::{
  Analysis, AnalyzedModule, CheckOptions, Diagnostic as CheckDiagnostic, DiagnosticKind, Host, ModuleInterface,
  Severity, ZkStdlibMode, analyze_parsed, analyze_parsed_with_target,
};
use kda_pact_repl::setup::normalize;
use kda_pact_syntax::ast::{Expr, Item, ModuleItem, NameParts, SourceFile, SyntaxNode, SyntaxToken};
use kda_pact_syntax::{LineIndex, Parse, SyntaxKind};
use kda_pact_target::{TargetProfile, ZK_VIRTUAL_URI};
use kda_pact_typecheck::{Checker, ModuleSource};
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};

use crate::model::{FileModel, ModName};
use crate::workspace::{FileId, Workspace};

enum Dep {
  /// A file read through `load`, and its interface fingerprint if the workspace had it.
  File(PathBuf, Option<(FileId, u64)>),
  /// A module the host was asked for, and the declaring file + interface fingerprint.
  Module(ModuleName, Option<(FileId, u64)>),
}

pub(crate) struct Entry {
  model: Arc<FileModel>,
  target_key: u64,
  deps: Vec<Dep>,
  pub(crate) analysis: Analysis,
  /// When the entry was last used, by the cache's clock.
  used: AtomicU64,
}

impl Entry {
  pub(crate) fn module(&self, name: &ModName) -> Option<&AnalyzedModule> {
    self.analysis.modules.iter().find(|m| {
      let n = m.data.name();
      *n.name == *name.name && n.namespace.as_ref().map(|ns| &*ns.0) == name.namespace.as_deref()
    })
  }
}

/// Deterministic cache key hashing all capability fields of an active
/// [`TargetProfile`] and [`LowerOptions`].
pub(crate) fn target_key(profile: &TargetProfile, lower_options: LowerOptions) -> u64 {
  let mut h = std::hash::DefaultHasher::new();
  profile.id.hash(&mut h);
  profile.numeric_model.hash(&mut h);
  profile.storage_model.hash(&mut h);
  profile.privacy_taint.hash(&mut h);
  profile.allow_recursion.hash(&mut h);
  profile.requires_bounded_loops.hash(&mut h);
  profile.verification_mode.hash(&mut h);
  profile.host_intrinsics.hash(&mut h);
  profile.unsupported_builtins.hash(&mut h);
  lower_options.allow_recursion.hash(&mut h);
  lower_options.extended_types.hash(&mut h);
  lower_options.syntax_sugars.hash(&mut h);
  h.finish()
}

/// How many analyses of closed files are kept: those of open files always
/// are, and the rest are dependencies, reused while they stay recent.
const CLOSED_LIMIT: usize = 1024;

type Waiter = Arc<(Mutex<Option<Arc<Entry>>>, Condvar)>;

#[derive(Default)]
pub(crate) struct Analyses {
  cache: Mutex<BTreeMap<(FileId, u64), Arc<Entry>>>,
  /// Single-flight slots for top-level analysis requests, keyed by
  /// `(FileId, model_ptr, target_key)`.
  in_flight: Mutex<BTreeMap<(FileId, usize, u64), Waiter>>,
  clock: AtomicU64,
  computations: AtomicU64,
}

/// The workspace file declaring the module `name`, other than `from`:
/// workspace files before the virtual `zk` stdlib, a program before a script,
/// then the first by path.
fn declaring(ws: &Workspace, name: &ModuleName, from: FileId) -> Option<FileId> {
  let namespace = name.namespace.as_ref().map(|ns| &*ns.0);
  ws.modules_named(&name.name)
    .iter()
    .filter(|&&(f, m)| f != from && ws.module_decl(f, m).name.namespace.as_deref() == namespace)
    .min_by_key(|&&(f, _)| {
      let file = ws.file(f);
      (
        file.uri.as_str() == ZK_VIRTUAL_URI,
        file.model.script,
        file.uri.as_str(),
      )
    })
    .map(|&(f, _)| f)
}

impl Analyses {
  /// Number of cached entries and total analysis computations performed.
  pub(crate) fn stats(&self) -> (usize, u64) {
    let cached = self.cache.lock().unwrap_or_else(PoisonError::into_inner).len();
    (cached, self.computations.load(Ordering::Relaxed))
  }

  fn valid(ws: &Workspace, file: FileId, tkey: u64, entry: &Entry) -> bool {
    entry.target_key == tkey
      && Arc::ptr_eq(&entry.model, &ws.file(file).model)
      && entry.deps.iter().all(|d| match d {
        Dep::File(path, prev) => match (ws.lookup_path(path), prev) {
          (Some(f), Some((g, hash))) => f == *g && ws.file(f).model.interface_hash == *hash,
          (None, None) => true,
          _ => false,
        },
        Dep::Module(name, found) => match (declaring(ws, name, file), found) {
          (Some(f), Some((g, hash))) => f == *g && ws.file(f).model.interface_hash == *hash,
          (None, None) => true,
          _ => false,
        },
      })
  }

  /// The cached analysis of `file` under `profile` and `lower_options`, if it
  /// is still valid.
  pub(crate) fn cached(
    &self,
    ws: &Workspace,
    file: FileId,
    profile: &TargetProfile,
    lower_options: LowerOptions,
  ) -> Option<Arc<Entry>> {
    let tkey = target_key(profile, lower_options);
    let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
    let entry = cache
      .get(&(file, tkey))
      .filter(|e| Self::valid(ws, file, tkey, e))
      .cloned()?;
    entry
      .used
      .store(self.clock.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
    Some(entry)
  }

  /// The analysis of `file` under `profile` and `lower_options`, computed now
  /// unless the cached one is valid.
  pub(crate) fn get(
    &self,
    ws: &Workspace,
    file: FileId,
    profile: &TargetProfile,
    lower_options: LowerOptions,
  ) -> Arc<Entry> {
    self.get_within(ws, file, profile, lower_options, &RefCell::new(Vec::new()))
  }

  fn get_within(
    &self,
    ws: &Workspace,
    file: FileId,
    profile: &TargetProfile,
    lower_options: LowerOptions,
    stack: &RefCell<Vec<FileId>>,
  ) -> Arc<Entry> {
    if let Some(e) = self.cached(ws, file, profile, lower_options) {
      return e;
    }

    // Top-level requests coordinate via single-flight so concurrent workers
    // (diagnostics + hover + inlay) never stampede on the same edited file.
    // Nested dependency calls bypass waiting to guarantee cycle/deadlock freedom.
    let top_level = stack.borrow().is_empty();
    let tkey = target_key(profile, lower_options);
    let model_ptr = Arc::as_ptr(&ws.file(file).model) as usize;
    let slot_key = (file, model_ptr, tkey);
    let own_waiter = if top_level {
      let mut flight = self.in_flight.lock().unwrap_or_else(PoisonError::into_inner);
      if let Some(existing) = flight.get(&slot_key).cloned() {
        drop(flight);
        let (lock, cvar) = &*existing;
        let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        while guard.is_none() {
          guard = cvar.wait(guard).unwrap_or_else(PoisonError::into_inner);
        }
        if let Some(entry) = guard.as_ref().filter(|e| Self::valid(ws, file, tkey, e)) {
          return entry.clone();
        }
        // Snapshot dependency changed while waiting; fall through and compute fresh.
        None
      } else {
        let waiter: Waiter = Arc::new((Mutex::new(None), Condvar::new()));
        flight.insert(slot_key, waiter.clone());
        Some(waiter)
      }
    } else {
      None
    };

    let entry = self.compute(ws, file, profile, lower_options, tkey, stack);

    if let Some(waiter) = own_waiter {
      let (lock, cvar) = &*waiter;
      *lock.lock().unwrap_or_else(PoisonError::into_inner) = Some(entry.clone());
      cvar.notify_all();
      self
        .in_flight
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&slot_key);
    }

    entry
  }

  fn compute(
    &self,
    ws: &Workspace,
    file: FileId,
    profile: &TargetProfile,
    lower_options: LowerOptions,
    tkey: u64,
    stack: &RefCell<Vec<FileId>>,
  ) -> Arc<Entry> {
    stack.borrow_mut().push(file);
    let f = ws.file(file);
    let host = WorkspaceHost {
      ws,
      db: self,
      file,
      profile,
      lower_options,
      deps: RefCell::new(Vec::new()),
      stack,
    };
    let namespace = f.origin.namespace.as_deref().map(|n| NamespaceName(n.into()));
    let effective_lower = LowerOptions {
      allow_recursion: lower_options.allow_recursion || profile.allow_recursion,
      extended_types: lower_options.extended_types,
      syntax_sugars: lower_options.syntax_sugars,
    };
    let analysis = if effective_lower.extended_types || effective_lower.syntax_sugars {
      analyze_parsed_extended(
        &f.name(),
        &f.model.text,
        &f.model.parse,
        &host,
        namespace.as_ref(),
        effective_lower,
      )
    } else if effective_lower.allow_recursion {
      let options = CheckOptions {
        target: profile.id.clone(),
        allow_recursion: true,
        zk_stdlib: false,
        zk_stdlib_mode: Some(ZkStdlibMode::Disabled),
      };
      analyze_parsed_with_target(
        &f.name(),
        &f.model.text,
        &f.model.parse,
        &host,
        namespace.as_ref(),
        &options,
      )
      .analysis
    } else {
      analyze_parsed(&f.name(), &f.model.text, &f.model.parse, &host, namespace.as_ref())
    };
    self.computations.fetch_add(1, Ordering::Relaxed);
    stack.borrow_mut().pop();
    let entry = Arc::new(Entry {
      model: f.model.clone(),
      target_key: tkey,
      deps: host.deps.into_inner(),
      analysis,
      used: AtomicU64::new(self.clock.fetch_add(1, Ordering::Relaxed)),
    });
    let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
    cache.insert((file, tkey), entry.clone());
    if cache.len() > 2 * CLOSED_LIMIT {
      Self::evict(ws, &mut cache);
    }
    entry
  }

  /// Drops the least recently used analyses of closed files beyond
  /// [`CLOSED_LIMIT`].
  fn evict(ws: &Workspace, cache: &mut BTreeMap<(FileId, u64), Arc<Entry>>) {
    let open = |id: &FileId| ws.get(*id).is_some_and(|f| f.version.is_some());
    let mut closed: Vec<(u64, (FileId, u64))> = cache
      .iter()
      .filter(|((id, _), _)| !open(id))
      .map(|(&k, e)| (e.used.load(Ordering::Relaxed), k))
      .collect();
    if closed.len() <= CLOSED_LIMIT {
      return;
    }
    closed.sort_unstable();
    for (_, k) in &closed[..closed.len() - CLOSED_LIMIT] {
      cache.remove(k);
    }
  }

  /// Forgets the analyses of files no longer in the workspace.
  pub(crate) fn retain(&self, ws: &Workspace) {
    let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
    cache.retain(|&(id, _), e| ws.get(id).is_some_and(|f| Arc::ptr_eq(&f.model, &e.model)));
  }
}

struct WorkspaceHost<'a> {
  ws: &'a Workspace,
  db: &'a Analyses,
  file: FileId,
  profile: &'a TargetProfile,
  lower_options: LowerOptions,
  deps: RefCell<Vec<Dep>>,
  /// The files being analysed on this thread, so a cycle of modules
  /// across files ends.
  stack: &'a RefCell<Vec<FileId>>,
}

impl Host for WorkspaceHost<'_> {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    let found = declaring(self.ws, name, self.file);
    self.deps.borrow_mut().push(Dep::Module(
      name.clone(),
      found.map(|f| (f, self.ws.file(f).model.interface_hash)),
    ));
    let f = found?;
    if self.stack.borrow().contains(&f) {
      return None;
    }
    let entry = self
      .db
      .get_within(self.ws, f, self.profile, self.lower_options, self.stack);
    entry
      .analysis
      .modules
      .iter()
      .find(|m| m.data.name() == name)
      .map(|m| m.data.clone())
  }

  fn read(&self, path: &str) -> Option<Arc<str>> {
    let path = normalize(Path::new(path));
    let open = self.ws.lookup_path(&path);
    self.deps.borrow_mut().push(Dep::File(
      path.clone(),
      open.map(|f| (f, self.ws.file(f).model.interface_hash)),
    ));
    match open {
      Some(f) => Some(self.ws.file(f).model.text.clone()),
      None => std::fs::read_to_string(&path).ok().map(Arc::from),
    }
  }

  fn packages(&self) -> &BTreeMap<String, String> {
    self.ws.package_dirs()
  }
}

struct ExtendedEnv<'h> {
  host: &'h dyn Host,
  modules: BTreeMap<ModuleName, ModuleData>,
  top_level: BTreeMap<Text, (FullyQualifiedName, IrDefKind)>,
  namespace: Option<NamespaceName>,
  repl_natives: bool,
  natives_in_modules: bool,
  unresolved_wildcard: bool,
  unresolved_names: BTreeSet<Text>,
  external: Vec<(ModuleName, bool)>,
}

impl<'h> ExtendedEnv<'h> {
  fn new(host: &'h dyn Host, namespace: Option<NamespaceName>) -> Self {
    Self {
      host,
      modules: BTreeMap::new(),
      top_level: BTreeMap::new(),
      namespace,
      repl_natives: false,
      natives_in_modules: false,
      unresolved_wildcard: false,
      unresolved_names: BTreeSet::new(),
      external: Vec::new(),
    }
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

impl LowerEnv for ExtendedEnv<'_> {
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

  fn lookup_module_data(&mut self, name: &ModuleName, _: &IrSpan) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.find(name))
  }

  fn lookup_module(&mut self, name: &ModuleName, _: &IrSpan) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.find(name))
  }

  fn top_level(&self, name: &str) -> Option<(FullyQualifiedName, IrDefKind)> {
    self.top_level.get(name).cloned()
  }

  fn bind_top_level(&mut self, name: Text, fqn: FullyQualifiedName, kind: IrDefKind) {
    self.top_level.insert(name, (fqn, kind));
  }
}

impl ModuleSource for ExtendedEnv<'_> {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.modules.get(name).cloned().or_else(|| self.host.module(name))
  }
}

fn analyze_parsed_extended(
  name: &str,
  text: &str,
  parsed: &Parse,
  host: &dyn Host,
  namespace: Option<&NamespaceName>,
  lower_options: LowerOptions,
) -> Analysis {
  let source_name = SourceName::new(name);
  let lines = LineIndex::new(text);
  let source = SourceText {
    name: &source_name,
    text,
    lines: &lines,
  };
  let script = Path::new(name).extension().is_none_or(|e| e != "pact");
  let mut env = ExtendedEnv::new(host, namespace.cloned());
  let mut diagnostics = Vec::new();
  let mut modules = Vec::new();

  for item in SourceFile::new(text, parsed).items() {
    if has_syntax_error(item.syntax()) {
      record_broken_item(item, &mut env);
      continue;
    }
    match item {
      Item::Module(_) | Item::Interface(_) => {
        env.repl_natives = script && env.natives_in_modules;
        match lower_with(item, source, &mut env, lower_options) {
          Ok(lowered) => {
            typecheck_top_level(&lowered.top_level, item, &env, &mut diagnostics, &mut modules);
            define_top_level(lowered.top_level, &mut env);
          },
          Err(e) => {
            diagnostics.push(lowering_failure(&e, &env, false));
            record_module_def_names(item, &mut env);
          },
        }
      },
      Item::Use(u) => {
        env.repl_natives = script;
        if let Err(e) = lower_with(item, source, &mut env, lower_options) {
          record_unresolved_use(u, &mut env);
          diagnostics.push(lowering_failure(&e, &env, true));
        }
      },
      Item::Defun(_) | Item::Defconst(_) => {
        env.repl_natives = script;
        if let Err(e) = lower_with(item, source, &mut env, lower_options) {
          diagnostics.push(lowering_failure(&e, &env, true));
        }
      },
      Item::Expr(e) => {
        apply_directive(e, &mut env);
        env.repl_natives = script;
        if let Err(err) = lower_with(item, source, &mut env, lower_options) {
          diagnostics.push(lowering_failure(&err, &env, true));
        }
      },
    }
  }

  diagnostics.sort_by_key(|d| (d.span.start.line, d.span.start.col));
  Analysis {
    diagnostics,
    modules,
    loaded: Vec::new(),
    external: env.external,
  }
}

fn has_syntax_error(node: SyntaxNode<'_>) -> bool {
  node.kind() == SyntaxKind::Error || node.child_nodes().any(has_syntax_error)
}

fn record_broken_item(item: Item<'_>, env: &mut ExtendedEnv<'_>) {
  match item {
    Item::Module(_) | Item::Interface(_) => record_module_def_names(item, env),
    Item::Use(u) => record_unresolved_use(u, env),
    _ => {},
  }
}

fn record_unresolved_use(u: kda_pact_syntax::ast::Use<'_>, env: &mut ExtendedEnv<'_>) {
  match u.imports() {
    Some(imports) => {
      for tok in imports {
        env.unresolved_names.insert(Text::from(tok.text()));
      }
    },
    None => env.unresolved_wildcard = true,
  }
}

fn record_module_def_names(item: Item<'_>, env: &mut ExtendedEnv<'_>) {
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

fn apply_directive(e: Expr<'_>, env: &mut ExtendedEnv<'_>) {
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
    _ => {},
  }
}

fn define_top_level(top_level: TopLevel, env: &mut ExtendedEnv<'_>) {
  let data = match top_level {
    TopLevel::Module(m) => ModuleData::Module(Arc::new(m)),
    TopLevel::Interface(i) => ModuleData::Interface(Arc::new(i)),
    _ => return,
  };
  let members: Vec<(Text, IrDefKind)> = match &data {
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

fn typecheck_top_level(
  lowered: &TopLevel,
  item: Item<'_>,
  env: &ExtendedEnv<'_>,
  diagnostics: &mut Vec<CheckDiagnostic>,
  modules: &mut Vec<AnalyzedModule>,
) {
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
  diagnostics.extend(report.diagnostics.into_iter().map(|d| CheckDiagnostic {
    span: d.span,
    severity: Severity::Error,
    message: d.message,
    kind: DiagnosticKind::Type,
    related: d.related,
  }));
  modules.push(AnalyzedModule {
    interface: ModuleInterface::new(&data, &report.signatures, Some(item)),
    data,
    signatures: report.signatures,
    locals: report.locals,
  });
}

fn lowering_failure(e: &LowerError, env: &ExtendedEnv<'_>, top_level: bool) -> CheckDiagnostic {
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
    CheckDiagnostic {
      span: e.span.clone(),
      severity: Severity::Warning,
      message: format!("not checked: {e}; {reason}"),
      kind: DiagnosticKind::NotChecked(e.kind.clone()),
      related: Vec::new(),
    }
  } else {
    CheckDiagnostic {
      span: e.span.clone(),
      severity: Severity::Error,
      message: e.to_string(),
      kind: DiagnosticKind::Lowering(e.kind.clone()),
      related: Vec::new(),
    }
  }
}

#[cfg(test)]
mod tests {
  use kda_pact_ir::LowerErrorKind;
  use kda_pact_repl::check::DiagnosticKind;
  use kda_pact_target::{TargetId, kadena_profile, midnight_profile};
  use lsp_types::Uri;

  use super::*;

  #[test]
  fn allow_recursion_threads_to_lower_with_and_isolates_cache() {
    let src = "(module rec g
  (defcap g () true)
  (defun fact:integer (n:integer)
    (if (<= n 1) 1 (* n (fact (- n 1))))))";
    let mut ws = Workspace::default();
    let uri: Uri = "file:///rec.pact".parse().unwrap_or_else(|_| unreachable!());
    let file = ws.set(uri, Arc::from(src), Some(1));
    let db = Analyses::default();

    // Default Kadena profile forbids recursion.
    let kadena = kadena_profile();
    let e_kadena = db.get(&ws, file, &kadena, LowerOptions::default());
    assert!(
      e_kadena
        .analysis
        .diagnostics
        .iter()
        .any(|d| matches!(d.kind, DiagnosticKind::Lowering(LowerErrorKind::RecursionDetected(..)))),
      "expected RecursionDetected under kadena, got: {:?}",
      e_kadena.analysis.diagnostics
    );

    // Custom profile with allow_recursion = true lowers and typechecks cleanly.
    let mut recursive_profile = kadena_profile();
    recursive_profile.id = TargetId::new("recursive-custom");
    recursive_profile.allow_recursion = true;
    let e_rec = db.get(&ws, file, &recursive_profile, LowerOptions::default());
    assert!(
      e_rec.analysis.diagnostics.is_empty(),
      "expected no diagnostics with allow_recursion=true, got: {:?}",
      e_rec.analysis.diagnostics
    );
    assert_eq!(e_rec.analysis.modules.len(), 1);
  }

  #[test]
  fn allow_recursion_still_runs_native_shadowing_checks() {
    let src = "(module shadow_rec g
  (defcap g () true)
  (defun map:integer (x:integer) x))";
    let mut ws = Workspace::default();
    let uri: Uri = "file:///shadow_rec.pact".parse().unwrap_or_else(|_| unreachable!());
    let file = ws.set(uri, Arc::from(src), Some(1));
    let db = Analyses::default();

    let mut recursive_profile = kadena_profile();
    recursive_profile.id = TargetId::new("recursive-custom");
    recursive_profile.allow_recursion = true;
    let e_rec = db.get(&ws, file, &recursive_profile, LowerOptions::default());
    assert!(
      e_rec
        .analysis
        .diagnostics
        .iter()
        .any(|d| matches!(d.kind, DiagnosticKind::Shadowing)),
      "expected Shadowing diagnostic under allow_recursion=true, got: {:?}",
      e_rec.analysis.diagnostics
    );
  }

  #[test]
  fn target_key_invalidates_analysis_cache_on_all_capability_fields() {
    let src = "(module m g (defcap g () true) (defun f:integer () 1))";
    let mut ws = Workspace::default();
    let uri: Uri = "file:///m.pact".parse().unwrap_or_else(|_| unreachable!());
    let file = ws.set(uri, Arc::from(src), Some(1));
    let db = Analyses::default();

    let kadena = kadena_profile();
    let midnight = midnight_profile();
    let _ = db.get(&ws, file, &kadena, LowerOptions::default());
    assert_eq!(db.stats().1, 1);
    let _ = db.get(&ws, file, &kadena, LowerOptions::default());
    assert_eq!(db.stats().1, 1);
    let _ = db.get(&ws, file, &midnight, LowerOptions::extended());
    assert_eq!(db.stats().1, 2);

    // Mutating any capability field (e.g., privacy_taint) with the same id must
    // yield a distinct target_key and invalidate the cache.
    let mut tweaked = kadena.clone();
    tweaked.privacy_taint = true;
    assert_ne!(
      target_key(&kadena, LowerOptions::default()),
      target_key(&tweaked, LowerOptions::default())
    );
    let _ = db.get(&ws, file, &tweaked, LowerOptions::default());
    assert_eq!(db.stats().1, 3);
  }

  #[test]
  fn virtual_zk_has_lowest_precedence_in_declaring() {
    let mut ws = Workspace::default();
    assert!(ws.sync_zk_stdlib(&TargetId::midnight()));

    let consumer_uri: Uri = "file:///consumer.pact".parse().unwrap_or_else(|_| unreachable!());
    let consumer = ws.set(
      consumer_uri,
      Arc::from("(module c g (defcap g () true) (defun f () (zk.disclose 1)))"),
      Some(1),
    );
    let zk_name = ModuleName::new("zk", None);

    // Without a user-defined `zk`, declaring resolves to the virtual `zk` URI.
    let found_virtual = declaring(&ws, &zk_name, consumer).unwrap_or_else(|| unreachable!());
    assert_eq!(ws.file(found_virtual).uri.as_str(), ZK_VIRTUAL_URI);

    // Adding a workspace file defining `(module zk ...)` overrides virtual `zk`
    // even if its URI sorts lexicographically after `pact-std:///zk.pact`.
    let user_uri: Uri = "file:///zzz/zk.pact".parse().unwrap_or_else(|_| unreachable!());
    let user_file = ws.set(
      user_uri,
      Arc::from("(module zk g (defcap g () true) (defun disclose (x) x))"),
      Some(1),
    );
    let found_user = declaring(&ws, &zk_name, consumer).unwrap_or_else(|| unreachable!());
    assert_eq!(found_user, user_file);
  }
}

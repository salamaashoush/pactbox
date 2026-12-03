//! Extended-syntax detection and target-aware static analysis for `pact check`,
//! `pact build`, and `pact zk`.
//!
//! Uses [`ParseOptions::extended()`] and [`LowerOptions::extended()`] without
//! altering strict Pact 5.4.1 analysis paths.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use kda_pact_ir::{
  DefKind, Flags, HostApply, HostNativeId, LowerEnv, LowerError, LowerErrorKind, LowerOptions, ModuleData, SourceName,
  SourceText, Span, TopLevel, lower_with,
};
use kda_pact_repl::check::{
  Analysis, AnalyzedModule, Diagnostic, DiagnosticKind, Host, ModuleInterface, Severity, TargetAnalysis, ZkStdlibHost,
  ZkStdlibMode,
};
use kda_pact_syntax::ast::{self, Expr, Item, ModuleItem, NameParts, SourceFile, SyntaxNode};
use kda_pact_syntax::{EXT_PRIM_TYPES, Entry, LineIndex, Parse, ParseOptions, SyntaxKind as K, parse_with};
use kda_pact_target::{
  DIAG_TARGET_INCOMPATIBLE, TargetDiagnostic, TargetId, TargetRegistry, analyze_taint, kadena_profile,
  module_needs_zk_stdlib, module_uses_zk, parse_module_meta, validate_module_for_target,
};
use kda_pact_typecheck::{Checker, ModuleSource};
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};

/// Parses `source` once with [`ParseOptions::extended()`] and reports whether
/// it uses any opt-in Wave S1 extended syntax or fixed-width/compound extended
/// types, returning the reusable [`Parse`] tree alongside the flag.
pub(crate) fn parse_and_detect_extended(source: &str, entry: Entry) -> (Parse, bool) {
  let parsed = parse_with(source, entry, ParseOptions::extended());
  let uses_ext = parsed_uses_extended_syntax(source, &parsed);
  (parsed, uses_ext)
}

/// Returns `true` if `parsed` uses any opt-in Wave S1 extended syntax or
/// fixed-width/compound extended types.
pub(crate) fn parsed_uses_extended_syntax(source: &str, parsed: &Parse) -> bool {
  let root = SyntaxNode::root(source, parsed);
  let mut declared: BTreeSet<String> = BTreeSet::new();
  collect_declared_names(root, &mut declared);
  node_uses_extended_syntax(root, &declared)
}

fn collect_declared_names(node: SyntaxNode<'_>, out: &mut BTreeSet<String>) {
  match node.kind() {
    K::Defun | K::Defcap | K::Defconst | K::Defpact | K::Param => {
      if let Some(tok) = node.token(K::Ident) {
        out.insert(tok.text().to_owned());
      }
    },
    _ => {},
  }
  for child in node.child_nodes() {
    collect_declared_names(child, out);
  }
}

fn node_uses_extended_syntax(node: SyntaxNode<'_>, declared: &BTreeSet<String>) -> bool {
  match node.kind() {
    K::TypeApp
    | K::WitnessParamGroup
    | K::Defcircuit
    | K::Defledger
    | K::Definit
    | K::Defenum
    | K::MatchExpr
    | K::MatchArm
    | K::PunnedField => return true,
    K::TypeName => {
      if let Some(tok) = node.token(K::Ident)
        && EXT_PRIM_TYPES.contains(&tok.text())
      {
        return true;
      }
    },
    K::App => {
      if let Some(app) = ast::App::cast(node)
        && let Some(Expr::Var(head)) = app.head()
      {
        match head.parts() {
          Some(NameParts::Qualified {
            namespace: None,
            module,
            ..
          }) if module.text() == "ledger" => return true,
          Some(NameParts::Bare(tok))
            if matches!(tok.text(), "when" | "unless" | "->" | "->>" | "some" | "left" | "right")
              && !declared.contains(tok.text()) =>
          {
            return true;
          },
          _ => {},
        }
      }
    },
    K::Var => {
      if let Some(v) = ast::Var::cast(node)
        && let Some(NameParts::Bare(tok)) = v.parts()
        && tok.text() == "none"
        && !declared.contains("none")
      {
        return true;
      }
    },
    _ => {},
  }
  node
    .child_nodes()
    .any(|child| node_uses_extended_syntax(child, declared))
}

struct ExtEnv<'h> {
  host: &'h dyn Host,
  modules: BTreeMap<ModuleName, ModuleData>,
  top_level: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
  namespace: Option<NamespaceName>,
  unresolved_wildcard: bool,
  unresolved_names: BTreeSet<Text>,
  lower_options: LowerOptions,
  loaded: Vec<String>,
  external: Vec<(ModuleName, bool)>,
}

impl<'h> ExtEnv<'h> {
  fn new(host: &'h dyn Host, lower_options: LowerOptions) -> Self {
    Self {
      host,
      modules: BTreeMap::new(),
      top_level: BTreeMap::new(),
      namespace: None,
      unresolved_wildcard: false,
      unresolved_names: BTreeSet::new(),
      lower_options,
      loaded: Vec::new(),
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

impl LowerEnv for ExtEnv<'_> {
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

  fn host_native(&self, _: &str) -> Option<HostNativeId> {
    None
  }

  fn host_apply(&self, _: HostNativeId, _: usize) -> Option<HostApply> {
    None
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

impl ModuleSource for ExtEnv<'_> {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.modules.get(name).cloned().or_else(|| self.host.module(name))
  }
}

/// Parses, lowers, typechecks, and runs target/taint validation on `source`
/// with [`ParseOptions::extended()`] and [`LowerOptions::extended()`].
pub(crate) fn analyze_extended(
  file_name: &str,
  source: &str,
  host: &dyn Host,
  target: &TargetId,
  zk_stdlib_mode: ZkStdlibMode,
) -> (Parse, TargetAnalysis) {
  let entry = if Path::new(file_name).extension().is_some_and(|e| e == "repl") {
    Entry::Repl
  } else {
    Entry::Program
  };
  let parsed = parse_with(source, entry, ParseOptions::extended());
  let analysis = analyze_extended_parsed(file_name, source, &parsed, host, target, zk_stdlib_mode);
  (parsed, analysis)
}

/// Lowers, typechecks, and runs target/taint validation on an already-parsed
/// extended syntax tree [`Parse`], avoiding redundant re-parsing.
pub(crate) fn analyze_extended_parsed(
  file_name: &str,
  source: &str,
  parsed: &Parse,
  host: &dyn Host,
  target: &TargetId,
  zk_stdlib_mode: ZkStdlibMode,
) -> TargetAnalysis {
  let registry = TargetRegistry::with_builtins();
  let mut target_diagnostics = Vec::new();
  let profile = if let Some(p) = registry.resolve(target.as_str()) {
    p.clone()
  } else {
    target_diagnostics.push(TargetDiagnostic::error(
      DIAG_TARGET_INCOMPATIBLE,
      format!("unknown target `{target}`"),
    ));
    kadena_profile()
  };

  let lower_options = LowerOptions {
    allow_recursion: profile.allow_recursion,
    extended_types: true,
    syntax_sugars: true,
  };

  let use_zk_host = match zk_stdlib_mode {
    ZkStdlibMode::Enabled => true,
    ZkStdlibMode::Disabled => false,
    ZkStdlibMode::Auto => profile.supports_zk() || module_uses_zk(source),
  };

  let analysis = if use_zk_host {
    let zk_host = ZkStdlibHost::new(host);
    run_analysis(file_name, source, parsed, &zk_host, lower_options)
  } else {
    run_analysis(file_name, source, parsed, host, lower_options)
  };

  let is_non_default = profile.id.as_str() != TargetId::KADENA;
  let mut module_meta = Vec::new();
  for analyzed in &analysis.modules {
    let ModuleData::Module(module) = &analyzed.data else {
      continue;
    };
    let (meta, meta_diags) = parse_module_meta(module);
    let is_zk_module =
      meta.has_zk_annotations() || !meta.targets.is_empty() || module_needs_zk_stdlib(module, &meta, &profile);
    if !meta_diags.is_empty() || is_non_default || is_zk_module {
      target_diagnostics.extend(meta_diags);
    }
    if is_non_default || is_zk_module {
      target_diagnostics.extend(validate_module_for_target(module, &meta, &profile));
      target_diagnostics.extend(analyze_taint(module, &meta, &profile));
    }
    module_meta.push((module.name.clone(), meta));
  }

  TargetAnalysis {
    analysis,
    module_meta,
    target_diagnostics,
  }
}

#[derive(Default)]
struct Collected {
  diagnostics: Vec<Diagnostic>,
  modules: Vec<AnalyzedModule>,
}

fn run_analysis(
  file_name: &str,
  source: &str,
  parsed: &Parse,
  host: &dyn Host,
  lower_options: LowerOptions,
) -> Analysis {
  let mut env = ExtEnv::new(host, lower_options);
  let mut out = Collected::default();
  let mut loading = Vec::new();
  process_parsed(file_name, source, parsed, &mut env, Some(&mut out), &mut loading);
  out.diagnostics.sort_by_key(|d| (d.span.start.line, d.span.start.col));
  Analysis {
    diagnostics: out.diagnostics,
    modules: out.modules,
    loaded: env.loaded,
    external: env.external,
  }
}

fn process_parsed(
  file_name: &str,
  source: &str,
  parsed: &Parse,
  env: &mut ExtEnv<'_>,
  mut out: Option<&mut Collected>,
  loading: &mut Vec<String>,
) {
  let lines = LineIndex::new(source);
  let source_name = SourceName::new(file_name);
  let src_text = SourceText {
    name: &source_name,
    text: source,
    lines: &lines,
  };

  if !parsed.errors.is_empty()
    && let Some(out) = out.as_deref_mut()
  {
    let mut seen: Vec<Span> = Vec::new();
    for err in &parsed.errors {
      let at = err.position(source, &parsed.tokens, &lines);
      let span = Span {
        source: source_name.clone(),
        start: at,
        end: at,
      };
      if seen.contains(&span) {
        continue;
      }
      seen.push(span.clone());
      out.diagnostics.push(Diagnostic {
        span,
        severity: Severity::Error,
        message: err.message(source, &parsed.tokens),
        kind: DiagnosticKind::Syntax,
        related: Vec::new(),
      });
    }
  }

  let items: Vec<Item<'_>> = SourceFile::new(source, parsed).items().collect();
  for &item in &items {
    if has_syntax_error(item.syntax()) {
      record_broken_item(item, env);
      continue;
    }
    let opts = env.lower_options;
    match item {
      Item::Module(_) | Item::Interface(_) => {
        let lowered = lower_with(item, src_text, env, opts);
        if let Some(out) = out.as_deref_mut() {
          match &lowered {
            Ok(l) => typecheck_item(&l.top_level, item, env, out),
            Err(e) => out.diagnostics.push(lowering_failure(e, env, false)),
          }
        }
        match lowered {
          Ok(l) => define_top_level(l.top_level, env),
          Err(_) => record_module_def_names(item, env),
        }
      },
      Item::Use(u) => {
        if let Err(e) = lower_with(item, src_text, env, opts) {
          record_unresolved_use(u, env);
          if let Some(out) = out.as_deref_mut() {
            out.diagnostics.push(lowering_failure(&e, env, true));
          }
        }
      },
      Item::Defun(_) | Item::Defconst(_) => {
        if let Err(e) = lower_with(item, src_text, env, opts)
          && let Some(out) = out.as_deref_mut()
        {
          out.diagnostics.push(lowering_failure(&e, env, true));
        }
      },
      Item::Expr(expr) => {
        handle_directive(expr, file_name, env, loading);
        if let Some(out) = out.as_deref_mut()
          && let Err(e) = lower_with(item, src_text, env, opts)
        {
          out.diagnostics.push(lowering_failure(&e, env, true));
        }
      },
    }
  }
}

fn handle_directive(expr: Expr<'_>, file_name: &str, env: &mut ExtEnv<'_>, loading: &mut Vec<String>) {
  let Expr::App(app) = expr else {
    return;
  };
  let Some(Expr::Var(head)) = app.head() else {
    return;
  };
  let Some(NameParts::Bare(tok)) = head.parts() else {
    return;
  };
  let args: Vec<Expr<'_>> = app.args().collect();
  match tok.text() {
    "namespace" => {
      if let Some(Expr::String(s)) = args.first()
        && let Some(val) = s.token().and_then(ast::SyntaxToken::string_value)
      {
        env.namespace = if val.is_empty() {
          None
        } else {
          Some(NamespaceName(Text::from(val)))
        };
      }
    },
    "load" => {
      if let Some(Expr::String(s)) = args.first()
        && let Some(rel) = s.token().and_then(ast::SyntaxToken::string_value)
      {
        let resolved = match Path::new(file_name).parent() {
          Some(parent) if !parent.as_os_str().is_empty() => parent.join(&rel).to_string_lossy().into_owned(),
          _ => rel,
        };
        if loading.contains(&resolved) {
          return;
        }
        if let Some(text) = env.host.read(&resolved) {
          loading.push(resolved.clone());
          env.loaded.push(resolved.clone());
          let entry = if Path::new(&resolved).extension().is_some_and(|e| e == "repl") {
            Entry::Repl
          } else {
            Entry::Program
          };
          let parsed = parse_with(&text, entry, ParseOptions::extended());
          process_parsed(&resolved, &text, &parsed, env, None, loading);
          let _ = loading.pop();
        } else {
          env.unresolved_wildcard = true;
        }
      }
    },
    _ => {},
  }
}

fn has_syntax_error(node: SyntaxNode<'_>) -> bool {
  node.kind() == K::Error || node.child_nodes().any(has_syntax_error)
}

fn record_broken_item(item: Item<'_>, env: &mut ExtEnv<'_>) {
  match item {
    Item::Module(_) | Item::Interface(_) => record_module_def_names(item, env),
    Item::Use(u) => record_unresolved_use(u, env),
    _ => {},
  }
}

fn record_unresolved_use(u: ast::Use<'_>, env: &mut ExtEnv<'_>) {
  match u.imports() {
    Some(imports) => {
      for tok in imports {
        env.unresolved_names.insert(Text::from(tok.text()));
      }
    },
    None => env.unresolved_wildcard = true,
  }
}

fn record_module_def_names(item: Item<'_>, env: &mut ExtEnv<'_>) {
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

fn define_top_level(top_level: TopLevel, env: &mut ExtEnv<'_>) {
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

fn typecheck_item(lowered: &TopLevel, item: Item<'_>, env: &ExtEnv<'_>, out: &mut Collected) {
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

fn lowering_failure(e: &LowerError, env: &ExtEnv<'_>, top_level: bool) -> Diagnostic {
  use LowerErrorKind as LK;
  let reason = match &e.kind {
    LK::NoSuchModule(_) | LK::NoSuchInterface(_) | LK::ModuleDoesNotExist(_) => {
      Some("it is not defined by this file or a file it loads")
    },
    LK::NoSuchModuleMember(m, _) if !env.modules.contains_key(m) && env.host.module(m).is_none() => {
      Some("the module is not defined by this file or a file it loads")
    },
    LK::InvalidImportModuleHash(..) => Some("module hashes are only known when the code runs"),
    LK::UnboundTermVariable(name) | LK::UnboundTypeVariable(name)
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

//! Strict Pact 5.4.1 L1 desugaring emitter for `pact build --target kadena`.
//!
//! Rewrites opt-in extended Pact syntax (`defcircuit`, `defledger`, `definit`,
//! `defenum`, fixed-width & compound types, `match`, `some`/`none`/`left`/`right`,
//! `when`/`unless`, `->`/`->>`, punned object literals) into 100% strict Pact
//! 5.4.1 source, formats it with [`kda_pact_fmt::format`] under
//! [`FormatOptions::default()`], and verifies zero parse errors under strict
//! [`kda_pact_syntax::parse`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use kda_pact_fmt::{FormatOptions, format as format_pact};
use kda_pact_ir::{Body, Def, Defun, Expr as IrExpr, ExprId, ExtType, Form, Governance, LedgerKind, Module, NameKind};
use kda_pact_syntax::ast::{
  self, Expr as AstExpr, Item, ModuleItem, NameParts, ObjectEntry, PactStep, SourceFile, SyntaxNode, SyntaxToken,
  Type as AstType, TypeArg,
};
use kda_pact_syntax::{EXT_PRIM_TYPES, Entry, Parse, ParseOptions, SyntaxKind as K, parse as parse_strict, parse_with};
use kda_pact_value::{PrimType, Text};

use crate::{
  Artifact, DIAG_TARGET_INCOMPATIBLE, DiagnosticSeverity, TargetDiagnostic, kadena_profile, parse_module_meta,
  validate_module_for_target,
};

/// Parses `source` once with [`ParseOptions::extended()`] and reports whether
/// it uses any opt-in extended syntax or fixed-width/compound extended types.
#[must_use]
pub fn parse_and_detect_extended(source: &str, entry: Entry) -> (Parse, bool) {
  let parsed = parse_with(source, entry, ParseOptions::extended());
  let uses_ext = parsed_uses_extended_syntax(source, &parsed);
  (parsed, uses_ext)
}

/// Returns `true` if `parsed` uses any opt-in extended syntax or
/// fixed-width/compound extended types.
#[must_use]
pub fn parsed_uses_extended_syntax(source: &str, parsed: &Parse) -> bool {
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
        && let Some(AstExpr::Var(head)) = app.head()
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

/// Controls how the top-level deploy footer (`create-table` + `init`) is
/// emitted for strict Pact 5.4.1 desugaring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeployFooterMode {
  /// Standard `pact build --target kadena` footer using `(read-msg "upgrade")`
  /// and calling `(mod.init ...)` when `definit` is present.
  #[default]
  Standard,
  /// REPL footer that defaults missing `"upgrade"` in `env-data` to `false`
  /// via `(try false (read-msg "upgrade"))` and runs `(mod.init ...)`.
  ReplAutoInit,
  /// REPL footer that creates module tables (defaulting missing `"upgrade"` to
  /// `false`) without invoking `(mod.init ...)`, waiting for explicit
  /// `(deploy-contract ...)` or `(mod.init ...)`.
  ReplTablesOnly,
}

/// Maximum unsigned/signed decimal bounds for auto-injected boundary guards.
const U8_MAX: &str = "255";
const U16_MAX: &str = "65535";
const U32_MAX: &str = "4294967295";
const U64_MAX: &str = "18446744073709551615";
const U128_MAX: &str = "340282366920938463463374607431768211455";
const I64_MIN: &str = "-9223372036854775808";
const I64_MAX: &str = "9223372036854775807";
const I128_MIN: &str = "-170141183460469231731687303715884105728";
const I128_MAX: &str = "170141183460469231731687303715884105727";

/// Emits a strict Pact 5.4.1 `.pact` artifact for `module` to
/// `dist/kadena/<module>.pact`.
///
/// # Errors
///
/// Returns target diagnostics if `module` cannot be lowered or formatted into
/// strict Pact 5.4.1 source.
pub fn emit_kadena_module(source: &str, parsed: &Parse, module: &Module) -> Result<Artifact, Vec<TargetDiagnostic>> {
  emit_kadena_module_with_footer(source, parsed, module, DeployFooterMode::Standard)
}

/// Emits a strict Pact 5.4.1 `.pact` artifact for `module` using the specified
/// [`DeployFooterMode`].
///
/// # Errors
///
/// Returns target diagnostics if `module` cannot be lowered or formatted into
/// strict Pact 5.4.1 source.
pub fn emit_kadena_module_with_footer(
  source: &str,
  parsed: &Parse,
  module: &Module,
  footer_mode: DeployFooterMode,
) -> Result<Artifact, Vec<TargetDiagnostic>> {
  let (meta, _) = parse_module_meta(module);
  let refused: Vec<TargetDiagnostic> = validate_module_for_target(module, &meta, &kadena_profile())
    .into_iter()
    .filter(|d| d.severity == DiagnosticSeverity::Error)
    .collect();
  if !refused.is_empty() {
    return Err(refused);
  }
  let file = SourceFile::new(source, parsed);
  let target_mod_name = module.name.name.as_ref();

  let module_count = file.items().filter(|it| matches!(it, Item::Module(_))).count();
  let already_created = collect_top_level_created_tables(file, target_mod_name);

  let mut emitter = Emitter::new(module, already_created);
  let mut emitted_items: Vec<String> = Vec::new();
  let mut found_target = false;

  for item in file.items() {
    match item {
      Item::Module(m) => {
        let name = m.name().map_or("", SyntaxToken::text);
        if name == target_mod_name {
          found_target = true;
          emitted_items.push(emitter.emit_module(m)?);
          if let Some(footer) = emitter.emit_deploy_footer(footer_mode) {
            emitted_items.push(footer);
          }
        }
      },
      Item::Interface(iface) => {
        if module_count <= 1 {
          emitted_items.push(emitter.emit_interface(iface)?);
        }
      },
      Item::Use(u) => {
        if module_count <= 1 {
          emitted_items.push(u.syntax().text().to_owned());
        }
      },
      Item::Expr(expr) => {
        if module_count <= 1 || is_namespace_expr(expr) {
          emitted_items.push(emitter.emit_expr(expr)?);
        }
      },
      Item::Defun(_) | Item::Defconst(_) => {},
    }
  }

  if !found_target {
    return Err(vec![
      TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("module `{}` not found in parsed syntax tree", module.name),
      )
      .with_span(module.span.clone()),
    ]);
  }

  let raw = emitted_items.join("\n\n");
  let formatted = format_pact(&raw, &FormatOptions::default()).map_err(|err| {
    vec![
      TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "emitted Kadena L1 Pact for `{}` failed strict Pact 5.4.1 formatting: {err}",
          module.name
        ),
      )
      .with_span(module.span.clone()),
    ]
  })?;

  let strict_check = parse_strict(&formatted, Entry::Program);
  if let Some(err) = strict_check.consensus_error() {
    return Err(vec![
      TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "emitted Kadena L1 Pact for `{}` failed strict Pact 5.4.1 parse validation: {}",
          module.name,
          err.message(&formatted, &strict_check.tokens)
        ),
      )
      .with_span(module.span.clone()),
    ]);
  }

  Ok(Artifact::text(
    format!("dist/kadena/{}.pact", module.name.name),
    formatted,
  ))
}

fn is_namespace_expr(expr: AstExpr<'_>) -> bool {
  let AstExpr::App(app) = expr else {
    return false;
  };
  let Some(AstExpr::Var(head)) = app.head() else {
    return false;
  };
  matches!(head.parts(), Some(NameParts::Bare(t)) if t.text() == "namespace")
}

/// Scans all top-level expressions outside modules for `(create-table <tbl>)`
/// so the generated deploy footer never creates any table twice.
fn collect_top_level_created_tables(file: SourceFile<'_>, target_mod_name: &str) -> BTreeSet<String> {
  let mut out = BTreeSet::new();
  for item in file.items() {
    if let Item::Expr(expr) = item {
      scan_created_tables(expr.syntax(), target_mod_name, &mut out);
    }
  }
  out
}

fn scan_created_tables(node: SyntaxNode<'_>, target_mod_name: &str, out: &mut BTreeSet<String>) {
  if let Some(app) = ast::App::cast(node)
    && let Some(AstExpr::Var(head)) = app.head()
    && matches!(head.parts(), Some(NameParts::Bare(t)) if t.text() == "create-table")
    && let Some(AstExpr::Var(tbl)) = app.args().next()
  {
    match tbl.parts() {
      Some(NameParts::Bare(t)) => {
        out.insert(t.text().to_owned());
      },
      Some(NameParts::Qualified { module, name, .. }) if module.text() == target_mod_name => {
        out.insert(name.text().to_owned());
      },
      _ => {},
    }
  }
  for child in node.child_nodes() {
    scan_created_tables(child, target_mod_name, out);
  }
}

/// Checks whether governance capability `gov_name` directly or transitively
/// references any table declared in `module`.
fn governance_cap_reads_tables(module: &Module, gov_name: &str) -> bool {
  let mut table_names: BTreeSet<&str> = BTreeSet::new();
  let mut defuns: BTreeMap<&str, &Defun> = BTreeMap::new();
  let mut gov_body: Option<&Body> = None;

  for def in &module.defs {
    match def {
      Def::Table(t) => {
        table_names.insert(t.name.as_ref());
      },
      Def::Defun(d) => {
        defuns.insert(d.spec.name.as_ref(), d);
      },
      Def::Cap(c) if c.spec.name.as_ref() == gov_name => {
        gov_body = Some(&c.body);
      },
      _ => {},
    }
  }

  let Some(body) = gov_body else {
    return false;
  };
  let mut visited_fns: BTreeSet<&str> = BTreeSet::new();
  body_references_module_table(body, body.root(), module, &table_names, &defuns, &mut visited_fns)
}

fn body_references_module_table<'a>(
  body: &Body,
  id: ExprId,
  module: &'a Module,
  tables: &BTreeSet<&str>,
  defuns: &BTreeMap<&'a str, &'a Defun>,
  visited_fns: &mut BTreeSet<&'a str>,
) -> bool {
  match body.expr(id) {
    IrExpr::Var(name) => {
      if let NameKind::TopLevel(mod_name, _) = &name.kind
        && mod_name == &module.name
      {
        if tables.contains(name.text.as_ref()) {
          return true;
        }
        if let Some((&fn_key, &defun)) = defuns.get_key_value(name.text.as_ref())
          && visited_fns.insert(fn_key)
          && body_references_module_table(&defun.body, defun.body.root(), module, tables, defuns, visited_fns)
        {
          return true;
        }
      }
      false
    },
    IrExpr::Let { value, body: inner, .. } => {
      body_references_module_table(body, *value, module, tables, defuns, visited_fns)
        || body_references_module_table(body, *inner, module, tables, defuns, visited_fns)
    },
    IrExpr::Sequence(a, b) => {
      body_references_module_table(body, *a, module, tables, defuns, visited_fns)
        || body_references_module_table(body, *b, module, tables, defuns, visited_fns)
    },
    IrExpr::Lam { body: inner, .. } | IrExpr::Nullary(inner) => {
      body_references_module_table(body, *inner, module, tables, defuns, visited_fns)
    },
    IrExpr::List(items) => items
      .iter()
      .any(|&e| body_references_module_table(body, e, module, tables, defuns, visited_fns)),
    IrExpr::Object(entries) => entries
      .iter()
      .any(|(_, e)| body_references_module_table(body, *e, module, tables, defuns, visited_fns)),
    IrExpr::App { func, args } => {
      body_references_module_table(body, *func, module, tables, defuns, visited_fns)
        || args
          .iter()
          .any(|&a| body_references_module_table(body, a, module, tables, defuns, visited_fns))
    },
    IrExpr::Form(form) => form_references_module_table(body, form, module, tables, defuns, visited_fns),
    IrExpr::Const(_) | IrExpr::Value(_) | IrExpr::Builtin(_) | IrExpr::HostNative(_) => false,
  }
}

fn form_references_module_table<'a>(
  body: &Body,
  form: &Form,
  module: &'a Module,
  tables: &BTreeSet<&str>,
  defuns: &BTreeMap<&'a str, &'a Defun>,
  visited_fns: &mut BTreeSet<&'a str>,
) -> bool {
  match form {
    Form::If(a, b, c) => [a, b, c]
      .into_iter()
      .any(|&e| body_references_module_table(body, e, module, tables, defuns, visited_fns)),
    Form::And(a, b) | Form::Or(a, b) | Form::Enforce(a, b) | Form::Try(a, b) | Form::WithCapability(a, b) => [a, b]
      .into_iter()
      .any(|&e| body_references_module_table(body, e, module, tables, defuns, visited_fns)),
    Form::EnforceOne(msg, tests) => {
      body_references_module_table(body, *msg, module, tables, defuns, visited_fns)
        || body_references_module_table(body, *tests, module, tables, defuns, visited_fns)
    },
    Form::Pure(e) | Form::CreateUserGuard(e) | Form::Error(e) => {
      body_references_module_table(body, *e, module, tables, defuns, visited_fns)
    },
  }
}

fn governance_cap_is_nullary(module: &Module, gov_name: &str) -> bool {
  module
    .defs
    .iter()
    .any(|d| matches!(d, Def::Cap(c) if c.spec.name.as_ref() == gov_name && c.args.is_empty()))
}

struct Emitter<'a> {
  module: &'a Module,
  already_created: BTreeSet<String>,
  locals: Vec<BTreeSet<String>>,
  fresh: usize,
  /// Tables declared in the emitted module (excluding `__pact_init`), in source order.
  module_tables: Vec<String>,
  has_definit: bool,
  init_params: Vec<(String, Option<ExtType>)>,
}

impl<'a> Emitter<'a> {
  fn new(module: &'a Module, already_created: BTreeSet<String>) -> Self {
    Self {
      module,
      already_created,
      locals: Vec::new(),
      fresh: 0,
      module_tables: Vec::new(),
      has_definit: false,
      init_params: Vec::new(),
    }
  }

  fn fresh_var(&mut self, prefix: &str) -> String {
    let idx = self.fresh;
    self.fresh = idx.saturating_add(1);
    format!("{prefix}_{idx}")
  }

  fn is_local(&self, name: &str) -> bool {
    self.locals.iter().any(|s| s.contains(name))
  }

  fn push_locals(&mut self, names: impl IntoIterator<Item = String>) {
    self.locals.push(names.into_iter().collect());
  }

  fn pop_locals(&mut self) {
    let _ = self.locals.pop();
  }

  fn diag(&self, msg: impl Into<String>) -> Vec<TargetDiagnostic> {
    vec![TargetDiagnostic::error(DIAG_TARGET_INCOMPATIBLE, msg).with_span(self.module.span.clone())]
  }

  fn emit_interface(&mut self, iface: ast::Interface<'_>) -> Result<String, Vec<TargetDiagnostic>> {
    let name = iface.name().map_or("", SyntaxToken::text);
    let mut out = format!("(interface {name}");
    append_doc_and_model(&mut out, iface.syntax());
    for item in iface.items() {
      match item {
        ModuleItem::Use(u) => {
          let _ = write!(out, "\n  {}", u.syntax().text());
        },
        ModuleItem::Defun(d) => {
          let _ = write!(
            out,
            "\n  {}",
            self.emit_interface_sig("defun", d.name(), d.return_type(), d.params(), d.syntax())
          );
        },
        ModuleItem::Defcap(d) => {
          let _ = write!(
            out,
            "\n  {}",
            self.emit_interface_sig("defcap", d.name(), d.return_type(), d.params(), d.syntax())
          );
        },
        ModuleItem::Defpact(d) => {
          let _ = write!(
            out,
            "\n  {}",
            self.emit_interface_sig("defpact", d.name(), d.return_type(), d.params(), d.syntax())
          );
        },
        ModuleItem::Defconst(c) => {
          let rendered = self.emit_defconst(c)?;
          let _ = write!(out, "\n  {rendered}");
        },
        ModuleItem::Defschema(s) => {
          let _ = write!(out, "\n  {}", self.emit_defschema(s));
        },
        _ => {},
      }
    }
    out.push(')');
    Ok(out)
  }

  fn emit_interface_sig<'s>(
    &self,
    kw: &str,
    name: Option<SyntaxToken<'s>>,
    ret: Option<AstType<'s>>,
    params: impl Iterator<Item = ast::Param<'s>>,
    node: SyntaxNode<'s>,
  ) -> String {
    let mut out = format!("({kw} {}", name.map_or("", SyntaxToken::text));
    if let Some(ty) = ret {
      let _ = write!(out, ":{}", self.lower_ast_type(ty));
    }
    out.push_str(" (");
    let rendered: Vec<String> = params.map(|p| self.emit_param(p)).collect();
    out.push_str(&rendered.join(" "));
    out.push(')');
    append_doc_and_model(&mut out, node);
    append_cap_meta(&mut out, node);
    out.push(')');
    out
  }

  fn emit_module(&mut self, m: ast::Module<'_>) -> Result<String, Vec<TargetDiagnostic>> {
    let name = m.name().map_or("", SyntaxToken::text);
    let gov = m.governance().map_or("", SyntaxToken::text);
    let mut out = format!("(module {name} {gov}");
    append_doc_and_model(&mut out, m.syntax());

    for item in m.items() {
      match item {
        ModuleItem::Use(u) => {
          let _ = write!(out, "\n  {}", u.syntax().text());
        },
        ModuleItem::Implements(i) => {
          let _ = write!(out, "\n  {}", i.syntax().text());
        },
        ModuleItem::Bless(b) => {
          let _ = write!(out, "\n  {}", b.syntax().text());
        },
        ModuleItem::Defschema(s) => {
          let _ = write!(out, "\n  {}", self.emit_defschema(s));
        },
        ModuleItem::Deftable(t) => {
          if let Some(tok) = t.name() {
            self.module_tables.push(tok.text().to_owned());
          }
          let _ = write!(out, "\n  {}", emit_deftable(t));
        },
        ModuleItem::Defconst(c) => {
          let rendered = self.emit_defconst(c)?;
          let _ = write!(out, "\n  {rendered}");
        },
        ModuleItem::Defcap(c) => {
          let rendered = self.emit_defcap(c)?;
          let _ = write!(out, "\n  {rendered}");
        },
        ModuleItem::Defpact(p) => {
          let rendered = self.emit_defpact(p)?;
          let _ = write!(out, "\n  {rendered}");
        },
        ModuleItem::Defun(f) => {
          let rendered = self.emit_defun(f)?;
          let _ = write!(out, "\n  {rendered}");
        },
        ModuleItem::Defcircuit(c) => {
          let rendered = self.emit_defcircuit(c)?;
          let _ = write!(out, "\n  {rendered}");
        },
        ModuleItem::Defenum(e) => {
          for defconst in emit_defenum(e) {
            let _ = write!(out, "\n  {defconst}");
          }
        },
        ModuleItem::Defledger(l) => {
          for decl in self.emit_defledger(l)? {
            let _ = write!(out, "\n  {decl}");
          }
        },
        ModuleItem::Definit(d) => {
          for decl in self.emit_definit(d)? {
            let _ = write!(out, "\n  {decl}");
          }
        },
      }
    }

    out.push(')');
    Ok(out)
  }

  fn emit_deploy_footer(&self, mode: DeployFooterMode) -> Option<String> {
    if !self.has_definit && (mode == DeployFooterMode::Standard || self.module_tables.is_empty()) {
      return None;
    }

    let mut steps: Vec<String> = Vec::new();
    if self.has_definit && !self.already_created.contains("__pact_init") {
      steps.push("(create-table __pact_init)".to_owned());
    }
    for tbl in &self.module_tables {
      if !self.already_created.contains(tbl) {
        steps.push(format!("(create-table {tbl})"));
      }
    }

    if self.has_definit && mode != DeployFooterMode::ReplTablesOnly {
      let mut init_call = format!("({}.init", self.module.name);
      for (param_name, ext_ty) in &self.init_params {
        let decoder = env_data_decoder(param_name, ext_ty.as_ref());
        let _ = write!(init_call, " {decoder}");
      }
      init_call.push(')');
      steps.push(init_call);
    }

    if steps.is_empty() {
      return None;
    }

    let upgrade_check = match mode {
      DeployFooterMode::Standard => "(read-msg \"upgrade\")",
      DeployFooterMode::ReplAutoInit | DeployFooterMode::ReplTablesOnly => "(try false (read-msg \"upgrade\"))",
    };

    Some(format!("(if {upgrade_check} \"upgraded\" [{}])", steps.join(" ")))
  }

  fn emit_defschema(&self, s: ast::Defschema<'_>) -> String {
    let name = s.name().map_or("", SyntaxToken::text);
    let mut out = format!("(defschema {name}");
    append_doc_and_model(&mut out, s.syntax());
    for field in s.fields() {
      let _ = write!(out, " {}", self.emit_param(field));
    }
    out.push(')');
    out
  }

  fn emit_defconst(&mut self, c: ast::Defconst<'_>) -> Result<String, Vec<TargetDiagnostic>> {
    let name = c.name().map_or("", SyntaxToken::text);
    let mut out = format!("(defconst {name}");
    if let Some(ty) = c.ty() {
      let _ = write!(out, ":{}", self.lower_ast_type(ty));
    }
    if let Some(val) = c.value() {
      let _ = write!(out, " {}", self.emit_expr(val)?);
    }
    append_doc_only(&mut out, c.syntax());
    out.push(')');
    Ok(out)
  }

  fn emit_defcap(&mut self, c: ast::Defcap<'_>) -> Result<String, Vec<TargetDiagnostic>> {
    let name = c.name().map_or("", SyntaxToken::text);
    let mut out = format!("(defcap {name}");
    if let Some(ty) = c.return_type() {
      let _ = write!(out, ":{}", self.lower_ast_type(ty));
    }
    let params: Vec<ast::Param<'_>> = c.params().collect();
    out.push_str(" (");
    let rendered_params: Vec<String> = params.iter().map(|&p| self.emit_param(p)).collect();
    out.push_str(&rendered_params.join(" "));
    out.push(')');
    append_doc_and_model(&mut out, c.syntax());
    append_cap_meta(&mut out, c.syntax());

    self.push_locals(params.iter().filter_map(|p| p.name().map(|t| t.text().to_owned())));
    let body_res = self.emit_expr_list(c.body());
    self.pop_locals();
    for expr in body_res? {
      let _ = write!(out, " {expr}");
    }
    out.push(')');
    Ok(out)
  }

  fn emit_defpact(&mut self, p: ast::Defpact<'_>) -> Result<String, Vec<TargetDiagnostic>> {
    let name = p.name().map_or("", SyntaxToken::text);
    let mut out = format!("(defpact {name}");
    if let Some(ty) = p.return_type() {
      let _ = write!(out, ":{}", self.lower_ast_type(ty));
    }
    let params: Vec<ast::Param<'_>> = p.params().collect();
    out.push_str(" (");
    let rendered_params: Vec<String> = params.iter().map(|&pm| self.emit_param(pm)).collect();
    out.push_str(&rendered_params.join(" "));
    out.push(')');
    append_doc_and_model(&mut out, p.syntax());

    self.push_locals(params.iter().filter_map(|pm| pm.name().map(|t| t.text().to_owned())));
    let mut step_strs = Vec::new();
    let mut step_err = None;
    for step in p.steps() {
      let rendered = match step {
        PactStep::Step(st) => self.emit_step("step", st.exprs(), st.syntax()),
        PactStep::WithRollback(st) => self.emit_step("step-with-rollback", st.exprs(), st.syntax()),
      };
      match rendered {
        Ok(s) => step_strs.push(s),
        Err(e) => {
          step_err = Some(e);
          break;
        },
      }
    }
    self.pop_locals();
    if let Some(e) = step_err {
      return Err(e);
    }
    for s in step_strs {
      let _ = write!(out, " {s}");
    }
    out.push(')');
    Ok(out)
  }

  fn emit_step<'s>(
    &mut self,
    kw: &str,
    exprs: impl Iterator<Item = AstExpr<'s>>,
    node: SyntaxNode<'s>,
  ) -> Result<String, Vec<TargetDiagnostic>> {
    let mut out = format!("({kw}");
    for e in exprs {
      let _ = write!(out, " {}", self.emit_expr(e)?);
    }
    for child in node.child_nodes() {
      if child.kind() == K::ModelAnnotation {
        let _ = write!(out, " {}", child.text());
      }
    }
    out.push(')');
    Ok(out)
  }

  fn emit_defun(&mut self, f: ast::Defun<'_>) -> Result<String, Vec<TargetDiagnostic>> {
    let name = f.name().map_or("", SyntaxToken::text);
    let params: Vec<ast::Param<'_>> = f.params().collect();
    let body_nodes: Vec<AstExpr<'_>> = f.body().collect();
    self.emit_function_like(name, f.return_type(), &params, f.syntax(), &body_nodes)
  }

  fn emit_defcircuit(&mut self, c: ast::Defcircuit<'_>) -> Result<String, Vec<TargetDiagnostic>> {
    let name = c.name().map_or("", SyntaxToken::text);
    let params: Vec<ast::Param<'_>> = c.params().collect();
    let body_nodes: Vec<AstExpr<'_>> = c.body().collect();
    self.emit_function_like(name, c.return_type(), &params, c.syntax(), &body_nodes)
  }

  fn emit_function_like(
    &mut self,
    name: &str,
    ret: Option<AstType<'_>>,
    params: &[ast::Param<'_>],
    node: SyntaxNode<'_>,
    body_nodes: &[AstExpr<'_>],
  ) -> Result<String, Vec<TargetDiagnostic>> {
    let mut out = format!("(defun {name}");
    if let Some(ty) = ret {
      let _ = write!(out, ":{}", self.lower_ast_type(ty));
    }
    out.push_str(" (");
    let rendered_params: Vec<String> = params.iter().map(|&p| self.emit_param(p)).collect();
    out.push_str(&rendered_params.join(" "));
    out.push(')');
    append_doc_and_model(&mut out, node);

    let guards = self.collect_param_guards(name, params);
    for g in guards {
      let _ = write!(out, " {g}");
    }

    let returns_unit = matches!(ret, Some(AstType::Named(tok)) if tok.text() == "unit");
    self.push_locals(params.iter().filter_map(|p| p.name().map(|t| t.text().to_owned())));
    let body_res = self.emit_expr_list(body_nodes.iter().copied());
    self.pop_locals();
    let body_exprs = body_res?;
    for expr in &body_exprs {
      let _ = write!(out, " {expr}");
    }
    if returns_unit && body_exprs.last().map(String::as_str) != Some("()") {
      out.push_str(" ()");
    }
    out.push(')');
    Ok(out)
  }

  fn emit_defledger(&mut self, l: ast::Defledger<'_>) -> Result<Vec<String>, Vec<TargetDiagnostic>> {
    let name = l.name().map_or("", SyntaxToken::text);
    self.module_tables.push(name.to_owned());

    let Some(kind) = self.module.extended.ledger_decls.get(name) else {
      return Err(self.diag(format!("missing lowered ledger metadata for `{name}`")));
    };

    let synth_schema = format!("__ledger_{name}");
    let mut out = Vec::with_capacity(2);
    let schema_name = match kind {
      LedgerKind::Counter => {
        out.push(format!("(defschema {synth_schema} count:integer)"));
        synth_schema
      },
      LedgerKind::Nullifier(_) => {
        out.push(format!("(defschema {synth_schema} spent:bool)"));
        synth_schema
      },
      LedgerKind::Set(_) => {
        out.push(format!("(defschema {synth_schema} present:bool)"));
        synth_schema
      },
      LedgerKind::Cell(v)
      | LedgerKind::Map { value: v, .. }
      | LedgerKind::List(v)
      | LedgerKind::MerkleTree { value: v, .. }
      | LedgerKind::HistoricMerkleTree { value: v, .. }
      | LedgerKind::PrivateTree { value: v, .. } => {
        if let Some(user_schema) = ledger_ast_user_schema(l.ty()) {
          user_schema
        } else {
          let lowered_ty = lower_ext_type(v);
          out.push(format!("(defschema {synth_schema} value:{lowered_ty})"));
          synth_schema
        }
      },
    };

    let mut tbl_decl = format!("(deftable {name}:{{{schema_name}}}");
    append_doc_only(&mut tbl_decl, l.syntax());
    tbl_decl.push(')');
    out.push(tbl_decl);
    Ok(out)
  }

  fn emit_definit(&mut self, d: ast::Definit<'_>) -> Result<Vec<String>, Vec<TargetDiagnostic>> {
    self.has_definit = true;

    let params: Vec<ast::Param<'_>> = d.params().collect();
    let fn_ext = self.module.extended.fn_types.get("init");

    self.init_params.clear();
    for (idx, p) in params.iter().enumerate() {
      let pname = p.name().map_or("", SyntaxToken::text).to_owned();
      let ext_ty = fn_ext
        .and_then(|ft| ft.params.get(idx))
        .and_then(|(_, t)| t.clone())
        .or_else(|| p.ty().and_then(|t| self.ast_to_ext_type(t)));
      self.init_params.push((pname, ext_ty));
    }

    let explicit_ret = d.return_type();
    let returns_unit = match explicit_ret {
      None => true,
      Some(AstType::Named(tok)) if tok.text() == "unit" => true,
      _ => false,
    };
    let ret_ty = match explicit_ret {
      Some(ty) => self.lower_ast_type(ty),
      None => "unit".to_owned(),
    };

    let mut out = format!("(defun init:{ret_ty} (");
    let rendered_params: Vec<String> = params.iter().map(|&p| self.emit_param(p)).collect();
    out.push_str(&rendered_params.join(" "));
    out.push(')');
    append_doc_and_model(&mut out, d.syntax());

    // Very first statement: atomic one-shot sentinel insert.
    out.push_str(" (insert __pact_init \"init\" { \"initialized\": true })");

    let guards = self.collect_param_guards("init", &params);
    self.push_locals(params.iter().filter_map(|p| p.name().map(|t| t.text().to_owned())));
    let user_body = self.emit_expr_list(d.body());
    self.pop_locals();
    let mut inner_stmts = guards;
    inner_stmts.extend(user_body?);
    if returns_unit {
      inner_stmts.push("()".to_owned());
    }

    match &self.module.governance {
      Governance::KeySet(ks) => {
        let escaped = escape_pact_string(&ks.to_string());
        let _ = write!(out, " (enforce-keyset \"{escaped}\")");
        for stmt in inner_stmts {
          let _ = write!(out, " {stmt}");
        }
      },
      Governance::Capability(cap_name) => {
        let gov = cap_name.name.as_ref();
        let can_wrap = governance_cap_is_nullary(self.module, gov) && !governance_cap_reads_tables(self.module, gov);
        if can_wrap {
          let _ = write!(out, " (with-capability ({gov}) {})", inner_stmts.join(" "));
        } else {
          for stmt in inner_stmts {
            let _ = write!(out, " {stmt}");
          }
        }
      },
    }

    out.push(')');

    Ok(vec![
      "(defschema __pact_init_schema initialized:bool)".to_owned(),
      "(deftable __pact_init:{__pact_init_schema})".to_owned(),
      out,
    ])
  }

  fn collect_param_guards(&self, fn_name: &str, params: &[ast::Param<'_>]) -> Vec<String> {
    let fn_ext = self.module.extended.fn_types.get(fn_name);
    let mut guards = Vec::new();
    for (idx, p) in params.iter().enumerate() {
      let Some(tok) = p.name() else {
        continue;
      };
      let pname = tok.text();
      let ext_ty = fn_ext
        .and_then(|ft| ft.params.get(idx))
        .and_then(|(_, t)| t.clone())
        .or_else(|| p.ty().and_then(|t| self.ast_to_ext_type(t)));
      if let Some(ty) = ext_ty {
        self.push_type_guards(pname, &ty, &mut guards);
      }
    }
    guards
  }

  fn push_type_guards(&self, expr_name: &str, ty: &ExtType, out: &mut Vec<String>) {
    match ty {
      ExtType::U8 => out.push(format!(
        "(enforce (and (>= {expr_name} 0) (<= {expr_name} {U8_MAX})) \"{expr_name} out of u8 range\")"
      )),
      ExtType::U16 => out.push(format!(
        "(enforce (and (>= {expr_name} 0) (<= {expr_name} {U16_MAX})) \"{expr_name} out of u16 range\")"
      )),
      ExtType::U32 => out.push(format!(
        "(enforce (and (>= {expr_name} 0) (<= {expr_name} {U32_MAX})) \"{expr_name} out of u32 range\")"
      )),
      ExtType::U64 => out.push(format!(
        "(enforce (and (>= {expr_name} 0) (<= {expr_name} {U64_MAX})) \"{expr_name} out of u64 range\")"
      )),
      ExtType::U128 => out.push(format!(
        "(enforce (and (>= {expr_name} 0) (<= {expr_name} {U128_MAX})) \"{expr_name} out of u128 range\")"
      )),
      ExtType::I64 => out.push(format!(
        "(enforce (and (>= {expr_name} {I64_MIN}) (<= {expr_name} {I64_MAX})) \"{expr_name} out of i64 range\")"
      )),
      ExtType::I128 => out.push(format!(
        "(enforce (and (>= {expr_name} {I128_MIN}) (<= {expr_name} {I128_MAX})) \"{expr_name} out of i128 range\")"
      )),
      ExtType::Bytes(n) => {
        let hex_len = u64::from(*n).saturating_mul(2);
        out.push(format!(
          "(enforce (= (length {expr_name}) {hex_len}) \"{expr_name} must be {n} bytes ({hex_len} hex chars)\")"
        ));
      },
      ExtType::PubKey | ExtType::ContractAddr => out.push(format!(
        "(enforce (= (length {expr_name}) 64) \"{expr_name} must be 32 bytes (64 hex chars)\")"
      )),
      ExtType::Vec(n, elem) => {
        out.push(format!(
          "(enforce (= (length {expr_name}) {n}) \"{expr_name} must have length {n}\")"
        ));
        let mut elem_guards = Vec::new();
        self.push_type_guards("__el", elem, &mut elem_guards);
        if !elem_guards.is_empty() {
          out.push(format!("(map (lambda (__el) {}) {expr_name})", elem_guards.join(" ")));
        }
      },
      ExtType::Enum(enum_name) => {
        if let Some(variants) = self.module.extended.enums.get(enum_name) {
          let lits: Vec<String> = variants.iter().map(|v| format!("\"{v}\"")).collect();
          out.push(format!(
            "(enforce (contains {expr_name} [{}]) \"{expr_name} is not a valid {enum_name} variant\")",
            lits.join(" ")
          ));
        }
      },
      ExtType::Field
      | ExtType::JubjubPoint
      | ExtType::Maybe(_)
      | ExtType::Either(_, _)
      | ExtType::Prim(_)
      | ExtType::Object(_)
      | ExtType::AnyObject
      | ExtType::List(_)
      | ExtType::ModRef(_)
      | ExtType::Any => {},
    }
  }

  fn emit_param(&self, p: ast::Param<'_>) -> String {
    let name = p.name().map_or("", SyntaxToken::text);
    match p.ty() {
      Some(ty) => format!("{name}:{}", self.lower_ast_type(ty)),
      None => name.to_owned(),
    }
  }

  fn lower_ast_type(&self, ty: AstType<'_>) -> String {
    match ty {
      AstType::Named(tok) => {
        let name = tok.text();
        match name {
          "u8" | "u16" | "u32" | "u64" | "u128" | "i64" | "i128" | "field" => "integer".to_owned(),
          "bytes16" | "bytes32" | "bytes64" | "pubkey" | "contract-addr" => "string".to_owned(),
          "jubjub-point" => "object".to_owned(),
          _ if self.module.extended.enums.contains_key(name) => "string".to_owned(),
          _ => name.to_owned(),
        }
      },
      AstType::List(_) => match ty.element() {
        Some(el) => format!("[{}]", self.lower_ast_type(el)),
        None => "list".to_owned(),
      },
      AstType::ModRef(node) => node.text().to_owned(),
      AstType::Schema { head, schema } => format!("{}{{{}}}", head.text(), schema.syntax().text()),
      AstType::App(app) => {
        let head = app.head().map_or("", SyntaxToken::text);
        let args: Vec<_> = app.args().collect();
        match (head, args.as_slice()) {
          ("bytes", [TypeArg::Int(_)]) => "string".to_owned(),
          ("vec", [TypeArg::Int(_), TypeArg::Type(el)]) | ("list", [TypeArg::Type(el)]) => {
            format!("[{}]", self.lower_ast_type(*el))
          },
          ("maybe", [TypeArg::Type(_)]) | ("either", [TypeArg::Type(_), TypeArg::Type(_)]) => "object".to_owned(),
          _ => app.syntax().text().to_owned(),
        }
      },
    }
  }

  fn ast_to_ext_type(&self, ty: AstType<'_>) -> Option<ExtType> {
    match ty {
      AstType::Named(tok) => match tok.text() {
        "integer" => Some(ExtType::Prim(PrimType::Integer)),
        "bool" => Some(ExtType::Prim(PrimType::Bool)),
        "unit" => Some(ExtType::Prim(PrimType::Unit)),
        "guard" | "keyset" => Some(ExtType::Prim(PrimType::Guard)),
        "decimal" => Some(ExtType::Prim(PrimType::Decimal)),
        "time" => Some(ExtType::Prim(PrimType::Time)),
        "string" => Some(ExtType::Prim(PrimType::String)),
        "u8" => Some(ExtType::U8),
        "u16" => Some(ExtType::U16),
        "u32" => Some(ExtType::U32),
        "u64" => Some(ExtType::U64),
        "u128" => Some(ExtType::U128),
        "i64" => Some(ExtType::I64),
        "i128" => Some(ExtType::I128),
        "field" => Some(ExtType::Field),
        "bytes16" => Some(ExtType::Bytes(16)),
        "bytes32" => Some(ExtType::Bytes(32)),
        "bytes64" => Some(ExtType::Bytes(64)),
        "pubkey" => Some(ExtType::PubKey),
        "contract-addr" => Some(ExtType::ContractAddr),
        "jubjub-point" => Some(ExtType::JubjubPoint),
        other if self.module.extended.enums.contains_key(other) => Some(ExtType::Enum(Text::from(other))),
        _ => None,
      },
      AstType::App(app) => {
        let head = app.head().map_or("", SyntaxToken::text);
        let args: Vec<_> = app.args().collect();
        match (head, args.as_slice()) {
          ("bytes", [TypeArg::Int(n)]) => n.token()?.text().parse::<u32>().ok().map(ExtType::Bytes),
          ("vec", [TypeArg::Int(n), TypeArg::Type(t)]) => {
            let len = n.token()?.text().parse::<u32>().ok()?;
            let el = self.ast_to_ext_type(*t)?;
            Some(ExtType::Vec(len, Box::new(el)))
          },
          ("maybe", [TypeArg::Type(t)]) => Some(ExtType::Maybe(Box::new(self.ast_to_ext_type(*t)?))),
          ("either", [TypeArg::Type(a), TypeArg::Type(b)]) => Some(ExtType::Either(
            Box::new(self.ast_to_ext_type(*a)?),
            Box::new(self.ast_to_ext_type(*b)?),
          )),
          _ => None,
        }
      },
      _ => None,
    }
  }

  fn emit_expr_list<'s>(
    &mut self,
    exprs: impl Iterator<Item = AstExpr<'s>>,
  ) -> Result<Vec<String>, Vec<TargetDiagnostic>> {
    exprs.map(|e| self.emit_expr(e)).collect()
  }

  fn emit_block_expr<'s>(&mut self, exprs: impl Iterator<Item = AstExpr<'s>>) -> Result<String, Vec<TargetDiagnostic>> {
    let mut parts = self.emit_expr_list(exprs)?;
    match parts.len() {
      0 => Ok("()".to_owned()),
      1 => Ok(parts.remove(0)),
      _ => Ok(format!("(do {})", parts.join(" "))),
    }
  }

  fn emit_expr(&mut self, expr: AstExpr<'_>) -> Result<String, Vec<TargetDiagnostic>> {
    match expr {
      AstExpr::Integer(n) => Ok(n.syntax().text().to_owned()),
      AstExpr::Decimal(n) => Ok(n.syntax().text().to_owned()),
      AstExpr::String(n) => Ok(n.syntax().text().to_owned()),
      AstExpr::Bool(n) => Ok(n.syntax().text().to_owned()),
      AstExpr::Unit(_) => Ok("()".to_owned()),
      AstExpr::Var(v) => Ok(self.emit_var(v)),
      AstExpr::List(l) => {
        let items = self.emit_expr_list(l.items())?;
        Ok(format!("[{}]", items.join(" ")))
      },
      AstExpr::Object(o) => self.emit_object(o),
      AstExpr::Let(l) => self.emit_let(l),
      AstExpr::Lambda(l) => self.emit_lambda(l),
      AstExpr::Binding(b) => Ok(self.emit_binding(b)),
      AstExpr::Match(m) => self.emit_match(m),
      AstExpr::App(a) => self.emit_app(a),
    }
  }

  fn emit_var(&self, v: ast::Var<'_>) -> String {
    match v.parts() {
      Some(NameParts::Qualified {
        namespace: None,
        module,
        name,
      }) => {
        if let Some(variants) = self.module.extended.enums.get(module.text())
          && variants.iter().any(|var| var.as_ref() == name.text())
        {
          return format!("\"{}\"", name.text());
        }
        v.syntax().text().to_owned()
      },
      Some(NameParts::Bare(tok)) if tok.text() == "none" && !self.is_local("none") => {
        "{ \"is-some\": false, \"value\": 0 }".to_owned()
      },
      _ => v.syntax().text().to_owned(),
    }
  }

  fn emit_object(&mut self, o: ast::Object<'_>) -> Result<String, Vec<TargetDiagnostic>> {
    let mut entries = Vec::new();
    for entry in o.entries() {
      match entry {
        ObjectEntry::Field(f) => {
          let key = f.key().map_or("\"\"", SyntaxToken::text);
          let val = match f.value() {
            Some(v) => self.emit_expr(v)?,
            None => "()".to_owned(),
          };
          entries.push(format!("{key}: {val}"));
        },
        ObjectEntry::Punned(p) => {
          let name = p.key().and_then(SyntaxToken::string_value).unwrap_or_default();
          entries.push(format!("\"{name}\": {name}"));
        },
      }
    }
    Ok(format!("{{ {} }}", entries.join(", ")))
  }

  fn emit_let(&mut self, l: ast::LetExpr<'_>) -> Result<String, Vec<TargetDiagnostic>> {
    let kw = if l.is_sequential() { "let*" } else { "let" };
    let binders: Vec<ast::Binder<'_>> = l.binders().collect();
    let mut rendered_binders = Vec::with_capacity(binders.len());
    let mut bound_names: Vec<String> = Vec::new();

    if l.is_sequential() {
      let mut pushed = 0_usize;
      let mut err = None;
      for b in &binders {
        let param_str = b.param().map_or_else(String::new, |p| self.emit_param(p));
        let val_res = match b.value() {
          Some(v) => self.emit_expr(v),
          None => Ok("()".to_owned()),
        };
        match val_res {
          Ok(val_str) => {
            rendered_binders.push(format!("({param_str} {val_str})"));
            if let Some(name) = b.param().and_then(ast::Param::name) {
              self.push_locals([name.text().to_owned()]);
              pushed += 1;
            }
          },
          Err(e) => {
            err = Some(e);
            break;
          },
        }
      }
      let body_res = if let Some(e) = err {
        Err(e)
      } else {
        self.emit_expr_list(l.body())
      };
      for _ in 0..pushed {
        self.pop_locals();
      }
      let body_strs = body_res?;
      return Ok(format!(
        "({kw} ({}) {})",
        rendered_binders.join(" "),
        body_strs.join(" ")
      ));
    }

    for b in &binders {
      let param_str = b.param().map_or_else(String::new, |p| self.emit_param(p));
      let val_str = match b.value() {
        Some(v) => self.emit_expr(v)?,
        None => "()".to_owned(),
      };
      rendered_binders.push(format!("({param_str} {val_str})"));
      if let Some(name) = b.param().and_then(ast::Param::name) {
        bound_names.push(name.text().to_owned());
      }
    }
    self.push_locals(bound_names);
    let body_res = self.emit_expr_list(l.body());
    self.pop_locals();
    let body_strs = body_res?;
    Ok(format!(
      "({kw} ({}) {})",
      rendered_binders.join(" "),
      body_strs.join(" ")
    ))
  }

  fn emit_lambda(&mut self, l: ast::LambdaExpr<'_>) -> Result<String, Vec<TargetDiagnostic>> {
    let params: Vec<ast::Param<'_>> = l.params().collect();
    let rendered_params: Vec<String> = params.iter().map(|&p| self.emit_param(p)).collect();
    self.push_locals(params.iter().filter_map(|p| p.name().map(|t| t.text().to_owned())));
    let body_res = self.emit_expr_list(l.body());
    self.pop_locals();
    let body_strs = body_res?;
    Ok(format!(
      "(lambda ({}) {})",
      rendered_params.join(" "),
      body_strs.join(" ")
    ))
  }

  fn emit_binding(&self, b: ast::Binding<'_>) -> String {
    let pairs: Vec<String> = b
      .pairs()
      .map(|pair| {
        let key = pair.key().map_or("\"\"", SyntaxToken::text);
        let param = pair.param().map_or_else(String::new, |p| self.emit_param(p));
        format!("{key} := {param}")
      })
      .collect();
    format!("{{ {} }}", pairs.join(", "))
  }

  fn emit_app(&mut self, app: ast::App<'_>) -> Result<String, Vec<TargetDiagnostic>> {
    let Some(head) = app.head() else {
      return Ok("()".to_owned());
    };
    let args: Vec<AstExpr<'_>> = app.args().collect();

    if let AstExpr::Var(v) = head {
      match v.parts() {
        Some(NameParts::Qualified {
          namespace: None,
          module,
          name,
        }) if module.text() == "ledger" => {
          return self.emit_ledger_call(name.text(), &args);
        },
        Some(NameParts::Bare(tok)) if !self.is_local(tok.text()) => {
          if let Some(sugared) = self.try_emit_sugar_app(tok.text(), &args)? {
            return Ok(sugared);
          }
        },
        _ => {},
      }
    }

    let head_str = self.emit_expr(head)?;
    let mut rendered_args = Vec::with_capacity(args.len());
    let mut pushed_scopes = 0_usize;
    let mut err = None;
    for arg in args {
      if let AstExpr::Binding(b) = arg {
        rendered_args.push(self.emit_binding(b));
        let names: Vec<String> = b
          .pairs()
          .filter_map(|p| p.param().and_then(ast::Param::name).map(|t| t.text().to_owned()))
          .collect();
        self.push_locals(names);
        pushed_scopes += 1;
      } else {
        match self.emit_expr(arg) {
          Ok(s) => rendered_args.push(s),
          Err(e) => {
            err = Some(e);
            break;
          },
        }
      }
    }
    for _ in 0..pushed_scopes {
      self.pop_locals();
    }
    if let Some(e) = err {
      return Err(e);
    }

    if rendered_args.is_empty() {
      Ok(format!("({head_str})"))
    } else {
      Ok(format!("({head_str} {})", rendered_args.join(" ")))
    }
  }

  fn try_emit_sugar_app(&mut self, name: &str, args: &[AstExpr<'_>]) -> Result<Option<String>, Vec<TargetDiagnostic>> {
    match name {
      "when" => {
        let Some((cond, body)) = args.split_first() else {
          return Err(self.diag("`when` requires a condition and body expressions"));
        };
        let cond_str = self.emit_expr(*cond)?;
        let mut body_strs = self.emit_expr_list(body.iter().copied())?;
        body_strs.push("()".to_owned());
        Ok(Some(format!("(if {cond_str} (do {}) ())", body_strs.join(" "))))
      },
      "unless" => {
        let Some((cond, body)) = args.split_first() else {
          return Err(self.diag("`unless` requires a condition and body expressions"));
        };
        let cond_str = self.emit_expr(*cond)?;
        let mut body_strs = self.emit_expr_list(body.iter().copied())?;
        body_strs.push("()".to_owned());
        Ok(Some(format!("(if {cond_str} () (do {}))", body_strs.join(" "))))
      },
      "->" => Ok(Some(self.emit_thread(args, true)?)),
      "->>" => Ok(Some(self.emit_thread(args, false)?)),
      "some" => {
        let [val] = args else {
          return Err(self.diag("`some` expects exactly 1 argument"));
        };
        let val_str = self.emit_expr(*val)?;
        Ok(Some(format!("{{ \"is-some\": true, \"value\": {val_str} }}")))
      },
      "none" => {
        if !args.is_empty() {
          return Err(self.diag("`none` expects 0 arguments"));
        }
        Ok(Some("{ \"is-some\": false, \"value\": 0 }".to_owned()))
      },
      "left" => {
        let [val] = args else {
          return Err(self.diag("`left` expects exactly 1 argument"));
        };
        let val_str = self.emit_expr(*val)?;
        Ok(Some(format!(
          "{{ \"is-left\": true, \"left\": {val_str}, \"right\": 0 }}"
        )))
      },
      "right" => {
        let [val] = args else {
          return Err(self.diag("`right` expects exactly 1 argument"));
        };
        let val_str = self.emit_expr(*val)?;
        Ok(Some(format!(
          "{{ \"is-left\": false, \"left\": 0, \"right\": {val_str} }}"
        )))
      },
      _ => Ok(None),
    }
  }

  fn emit_thread(&mut self, args: &[AstExpr<'_>], first: bool) -> Result<String, Vec<TargetDiagnostic>> {
    let Some((init, steps)) = args.split_first() else {
      return Err(self.diag("threading macro requires an initial expression"));
    };
    let mut acc = self.emit_expr(*init)?;
    for &step in steps {
      if let AstExpr::App(step_app) = step {
        let Some(head) = step_app.head() else {
          return Err(self.diag("empty application step in threading macro"));
        };
        let step_args: Vec<AstExpr<'_>> = step_app.args().collect();
        let mut rendered_args = self.emit_expr_list(step_args.iter().copied())?;
        if first {
          rendered_args.insert(0, acc);
        } else {
          rendered_args.push(acc);
        }
        acc = self.emit_threaded_call(head, &rendered_args)?;
      } else {
        let step_fn = self.emit_expr(step)?;
        acc = format!("({step_fn} {acc})");
      }
    }
    Ok(acc)
  }

  fn emit_threaded_call(&mut self, head: AstExpr<'_>, args: &[String]) -> Result<String, Vec<TargetDiagnostic>> {
    if let AstExpr::Var(v) = head {
      match v.parts() {
        Some(NameParts::Bare(tok)) if !self.is_local(tok.text()) => match (tok.text(), args) {
          ("some", [val]) => return Ok(format!("{{ \"is-some\": true, \"value\": {val} }}")),
          ("left", [val]) => return Ok(format!("{{ \"is-left\": true, \"left\": {val}, \"right\": 0 }}")),
          ("right", [val]) => return Ok(format!("{{ \"is-left\": false, \"left\": 0, \"right\": {val} }}")),
          _ => {},
        },
        Some(NameParts::Qualified {
          namespace: None,
          module,
          name,
        }) if module.text() == "ledger" => {
          if let Some((tbl, rest)) = args.split_first() {
            return self.emit_ledger_call_rendered(name.text(), tbl, rest);
          }
        },
        _ => {},
      }
    }
    let head_str = self.emit_expr(head)?;
    Ok(format!("({head_str} {})", args.join(" ")))
  }

  fn emit_ledger_call(&mut self, op: &str, args: &[AstExpr<'_>]) -> Result<String, Vec<TargetDiagnostic>> {
    let Some((first, rest_ast)) = args.split_first() else {
      return Err(self.diag(format!("`ledger.{op}` requires a defledger table as first argument")));
    };
    let tbl_name = match first {
      AstExpr::Var(v) => match v.parts() {
        Some(NameParts::Bare(tok)) => tok.text().to_owned(),
        _ => return Err(self.diag(format!("`ledger.{op}` first argument must be a defledger table"))),
      },
      _ => return Err(self.diag(format!("`ledger.{op}` first argument must be a defledger table"))),
    };
    let rest = self.emit_expr_list(rest_ast.iter().copied())?;
    self.emit_ledger_call_rendered(op, &tbl_name, &rest)
  }

  fn emit_ledger_call_rendered(
    &mut self,
    op: &str,
    tbl: &str,
    rest: &[String],
  ) -> Result<String, Vec<TargetDiagnostic>> {
    let Some(kind) = self.module.extended.ledger_decls.get(tbl).cloned() else {
      return Err(self.diag(format!("`ledger.{op}` target `{tbl}` is not a declared defledger")));
    };
    let user_schema = ledger_uses_user_schema(&kind);

    match (op, rest) {
      ("read", []) => match kind {
        LedgerKind::Counter => {
          let cur = self.fresh_var("__cur");
          Ok(format!(
            "(with-default-read {tbl} \"count\" {{ \"count\": 0 }} {{ \"count\" := {cur} }} {cur})"
          ))
        },
        LedgerKind::Cell(_)
        | LedgerKind::MerkleTree { .. }
        | LedgerKind::HistoricMerkleTree { .. }
        | LedgerKind::PrivateTree { .. }
        | LedgerKind::List(_) => {
          if user_schema {
            Ok(format!("(read {tbl} \"value\")"))
          } else {
            Ok(format!("(at \"value\" (read {tbl} \"value\"))"))
          }
        },
        _ => Err(self.diag(format!("`ledger.read` is not valid for ledger `{tbl}`"))),
      },
      ("set", [val]) if matches!(kind, LedgerKind::Cell(_)) => {
        if user_schema {
          Ok(format!("(write {tbl} \"value\" {val})"))
        } else {
          Ok(format!("(write {tbl} \"value\" {{ \"value\": {val} }})"))
        }
      },
      ("inc" | "dec", [delta]) if matches!(kind, LedgerKind::Counter) => {
        let d_var = self.fresh_var("__delta");
        let c_var = self.fresh_var("__cur");
        let arith = if op == "inc" { "+" } else { "-" };
        Ok(format!(
          "(let (({d_var} {delta})) (with-default-read {tbl} \"count\" {{ \"count\": 0 }} {{ \"count\" := {c_var} }} (write {tbl} \"count\" {{ \"count\": ({arith} {c_var} {d_var}) }})))"
        ))
      },
      ("spend!", [nul]) if matches!(kind, LedgerKind::Nullifier(_)) => {
        Ok(format!("(insert {tbl} {nul} {{ \"spent\": true }})"))
      },
      ("commit!", [val]) => match kind {
        LedgerKind::Set(_) => Ok(format!("(insert {tbl} {val} {{ \"present\": true }})")),
        LedgerKind::MerkleTree { .. }
        | LedgerKind::HistoricMerkleTree { .. }
        | LedgerKind::PrivateTree { .. }
        | LedgerKind::List(_) => {
          let v_var = self.fresh_var("__commit");
          if user_schema {
            Ok(format!("(let (({v_var} {val})) (write {tbl} (hash {v_var}) {v_var}))"))
          } else {
            Ok(format!(
              "(let (({v_var} {val})) (write {tbl} (hash {v_var}) {{ \"value\": {v_var} }}))"
            ))
          }
        },
        _ => Err(self.diag(format!("`ledger.commit!` is not valid for ledger `{tbl}`"))),
      },
      ("get", [key]) if matches!(kind, LedgerKind::Map { .. }) => {
        if user_schema {
          Ok(format!("(read {tbl} {key})"))
        } else {
          Ok(format!("(at \"value\" (read {tbl} {key}))"))
        }
      },
      ("lookup", [key]) if matches!(kind, LedgerKind::Map { .. }) => {
        Ok(self.emit_ledger_map_lookup(tbl, key, &kind, user_schema))
      },
      ("put", [key, val]) if matches!(kind, LedgerKind::Map { .. }) => {
        if user_schema {
          Ok(format!("(write {tbl} {key} {val})"))
        } else {
          Ok(format!("(write {tbl} {key} {{ \"value\": {val} }})"))
        }
      },
      ("has?", [key]) => match kind {
        LedgerKind::Nullifier(_) => {
          let v = self.fresh_var("__has");
          Ok(format!(
            "(with-default-read {tbl} {key} {{ \"spent\": false }} {{ \"spent\" := {v} }} {v})"
          ))
        },
        LedgerKind::Set(_) => {
          let v = self.fresh_var("__has");
          Ok(format!(
            "(with-default-read {tbl} {key} {{ \"present\": false }} {{ \"present\" := {v} }} {v})"
          ))
        },
        LedgerKind::Map { .. } => Ok(format!("(try false (do (read {tbl} {key}) true))")),
        _ => Err(self.diag(format!("`ledger.has?` is not valid for ledger `{tbl}`"))),
      },
      _ => Err(self.diag(format!("invalid `ledger.{op}` operation or arity on `{tbl}`"))),
    }
  }

  fn emit_ledger_map_lookup(&mut self, tbl: &str, key: &str, kind: &LedgerKind, user_schema: bool) -> String {
    let k_var = self.fresh_var("__key");
    let v_var = self.fresh_var("__val");
    if user_schema {
      format!(
        "(let (({k_var} {key})) (if (try false (do (read {tbl} {k_var}) true)) {{ \"is-some\": true, \"value\": (read {tbl} {k_var}) }} {{ \"is-some\": false, \"value\": {{}} }}))"
      )
    } else {
      let def_lit = match kind {
        LedgerKind::Map { value, .. } => default_kadena_literal(value),
        _ => "0",
      };
      format!(
        "(let (({k_var} {key})) (with-default-read {tbl} {k_var} {{ \"value\": {def_lit} }} {{ \"value\" := {v_var} }} (if (try false (do (read {tbl} {k_var}) true)) {{ \"is-some\": true, \"value\": {v_var} }} {{ \"is-some\": false, \"value\": {v_var} }})))"
      )
    }
  }

  fn emit_match(&mut self, m: ast::MatchExpr<'_>) -> Result<String, Vec<TargetDiagnostic>> {
    let Some(scrut_ast) = m.scrutinee() else {
      return Err(self.diag("`match` requires a scrutinee expression"));
    };
    let scrut = self.emit_expr(scrut_ast)?;
    let scrut_var = self.fresh_var("__m");

    let raw_arms: Vec<ast::MatchArm<'_>> = m.arms().collect();
    if raw_arms.is_empty() {
      return Err(self.diag("`match` requires at least one arm"));
    }
    let mut parsed_arms = Vec::with_capacity(raw_arms.len());
    for arm in raw_arms {
      let Some(pat_expr) = arm.pattern() else {
        return Err(self.diag("`match` arm missing pattern"));
      };
      let pat = parse_match_pat(pat_expr).ok_or_else(|| self.diag("invalid `match` pattern"))?;
      parsed_arms.push((pat, arm));
    }

    let body = match classify_match(&parsed_arms) {
      MatchKind::WildcardOnly => self.emit_block_expr(parsed_arms[0].1.body())?,
      MatchKind::Enum => self.emit_enum_match(&scrut_var, &parsed_arms)?,
      MatchKind::Maybe => self.emit_maybe_match(&scrut_var, &parsed_arms)?,
      MatchKind::Either => self.emit_either_match(&scrut_var, &parsed_arms)?,
    };

    Ok(format!("(let (({scrut_var} {scrut})) {body})"))
  }

  fn emit_enum_match(
    &mut self,
    scrut_var: &str,
    arms: &[(MatchPat, ast::MatchArm<'_>)],
  ) -> Result<String, Vec<TargetDiagnostic>> {
    let mut lowered = Vec::with_capacity(arms.len());
    for (pat, arm) in arms {
      let body = self.emit_block_expr(arm.body())?;
      match pat {
        MatchPat::EnumVariant(variant) => lowered.push((Some(variant.clone()), body)),
        MatchPat::Wildcard => lowered.push((None, body)),
        _ => return Err(self.diag("incompatible pattern in enum `match`")),
      }
    }
    let Some((_, mut acc)) = lowered.pop() else {
      return Err(self.diag("empty `match`"));
    };
    while let Some((variant, body)) = lowered.pop() {
      match variant {
        Some(v) => acc = format!("(if (= {scrut_var} \"{v}\") {body} {acc})"),
        None => acc = body,
      }
    }
    Ok(acc)
  }

  fn emit_maybe_match(
    &mut self,
    scrut_var: &str,
    arms: &[(MatchPat, ast::MatchArm<'_>)],
  ) -> Result<String, Vec<TargetDiagnostic>> {
    let mut some_arm: Option<(String, ast::MatchArm<'_>)> = None;
    let mut none_arm: Option<ast::MatchArm<'_>> = None;
    let mut wild_arm: Option<ast::MatchArm<'_>> = None;
    for (pat, arm) in arms {
      match pat {
        MatchPat::Some(b) => some_arm = Some((b.clone(), *arm)),
        MatchPat::None => none_arm = Some(*arm),
        MatchPat::Wildcard => wild_arm = Some(*arm),
        _ => return Err(self.diag("incompatible pattern in maybe `match`")),
      }
    }
    let then_branch = match (some_arm, wild_arm) {
      (Some((bind, arm)), _) => {
        self.push_locals([bind.clone()]);
        let inner = self.emit_block_expr(arm.body());
        self.pop_locals();
        let inner = inner?;
        format!("(let (({bind} (at \"value\" {scrut_var}))) {inner})")
      },
      (None, Some(arm)) => self.emit_block_expr(arm.body())?,
      (None, None) => return Err(self.diag("non-exhaustive maybe `match`")),
    };
    let else_branch = match (none_arm, wild_arm) {
      (Some(arm), _) | (None, Some(arm)) => self.emit_block_expr(arm.body())?,
      (None, None) => return Err(self.diag("non-exhaustive maybe `match`")),
    };
    Ok(format!("(if (at \"is-some\" {scrut_var}) {then_branch} {else_branch})"))
  }

  fn emit_either_match(
    &mut self,
    scrut_var: &str,
    arms: &[(MatchPat, ast::MatchArm<'_>)],
  ) -> Result<String, Vec<TargetDiagnostic>> {
    let mut left_arm: Option<(String, ast::MatchArm<'_>)> = None;
    let mut right_arm: Option<(String, ast::MatchArm<'_>)> = None;
    let mut wild_arm: Option<ast::MatchArm<'_>> = None;
    for (pat, arm) in arms {
      match pat {
        MatchPat::Left(b) => left_arm = Some((b.clone(), *arm)),
        MatchPat::Right(b) => right_arm = Some((b.clone(), *arm)),
        MatchPat::Wildcard => wild_arm = Some(*arm),
        _ => return Err(self.diag("incompatible pattern in either `match`")),
      }
    }
    let then_branch = match (left_arm, wild_arm) {
      (Some((bind, arm)), _) => {
        self.push_locals([bind.clone()]);
        let inner = self.emit_block_expr(arm.body());
        self.pop_locals();
        let inner = inner?;
        format!("(let (({bind} (at \"left\" {scrut_var}))) {inner})")
      },
      (None, Some(arm)) => self.emit_block_expr(arm.body())?,
      (None, None) => return Err(self.diag("non-exhaustive either `match`")),
    };
    let else_branch = match (right_arm, wild_arm) {
      (Some((bind, arm)), _) => {
        self.push_locals([bind.clone()]);
        let inner = self.emit_block_expr(arm.body());
        self.pop_locals();
        let inner = inner?;
        format!("(let (({bind} (at \"right\" {scrut_var}))) {inner})")
      },
      (None, Some(arm)) => self.emit_block_expr(arm.body())?,
      (None, None) => return Err(self.diag("non-exhaustive either `match`")),
    };
    Ok(format!("(if (at \"is-left\" {scrut_var}) {then_branch} {else_branch})"))
  }
}

enum MatchPat {
  Wildcard,
  None,
  Some(String),
  Left(String),
  Right(String),
  EnumVariant(String),
}

enum MatchKind {
  WildcardOnly,
  Enum,
  Maybe,
  Either,
}

fn parse_match_pat(expr: AstExpr<'_>) -> Option<MatchPat> {
  match expr {
    AstExpr::Var(v) => match v.parts()? {
      NameParts::Bare(t) if t.text() == "_" => Some(MatchPat::Wildcard),
      NameParts::Bare(t) if t.text() == "none" => Some(MatchPat::None),
      NameParts::Qualified {
        namespace: None, name, ..
      } => Some(MatchPat::EnumVariant(name.text().to_owned())),
      _ => None,
    },
    AstExpr::App(a) => {
      let AstExpr::Var(head) = a.head()? else {
        return None;
      };
      let NameParts::Bare(ctor) = head.parts()? else {
        return None;
      };
      let args: Vec<_> = a.args().collect();
      let [AstExpr::Var(arg)] = args.as_slice() else {
        return None;
      };
      let NameParts::Bare(bind) = arg.parts()? else {
        return None;
      };
      match ctor.text() {
        "some" => Some(MatchPat::Some(bind.text().to_owned())),
        "left" => Some(MatchPat::Left(bind.text().to_owned())),
        "right" => Some(MatchPat::Right(bind.text().to_owned())),
        _ => None,
      }
    },
    _ => None,
  }
}

fn classify_match(arms: &[(MatchPat, ast::MatchArm<'_>)]) -> MatchKind {
  for (pat, _) in arms {
    match pat {
      MatchPat::Wildcard => {},
      MatchPat::EnumVariant(_) => return MatchKind::Enum,
      MatchPat::Some(_) | MatchPat::None => return MatchKind::Maybe,
      MatchPat::Left(_) | MatchPat::Right(_) => return MatchKind::Either,
    }
  }
  MatchKind::WildcardOnly
}

fn ledger_uses_user_schema(kind: &LedgerKind) -> bool {
  matches!(
    kind,
    LedgerKind::Cell(ExtType::Object(_))
      | LedgerKind::Map {
        value: ExtType::Object(_),
        ..
      }
      | LedgerKind::List(ExtType::Object(_))
      | LedgerKind::MerkleTree {
        value: ExtType::Object(_),
        ..
      }
      | LedgerKind::HistoricMerkleTree {
        value: ExtType::Object(_),
        ..
      }
      | LedgerKind::PrivateTree {
        value: ExtType::Object(_),
        ..
      }
  )
}

fn append_doc_and_model(out: &mut String, node: SyntaxNode<'_>) {
  for child in node.child_nodes() {
    if matches!(child.kind(), K::DocAnnotation | K::DocString | K::ModelAnnotation) {
      let _ = write!(out, " {}", child.text());
    }
  }
}

fn append_doc_only(out: &mut String, node: SyntaxNode<'_>) {
  for child in node.child_nodes() {
    if matches!(child.kind(), K::DocAnnotation | K::DocString) {
      let _ = write!(out, " {}", child.text());
    }
  }
}

fn append_cap_meta(out: &mut String, node: SyntaxNode<'_>) {
  for child in node.child_nodes() {
    if matches!(child.kind(), K::Event | K::Managed) {
      let _ = write!(out, " {}", child.text());
    }
  }
}

fn emit_deftable(t: ast::Deftable<'_>) -> String {
  let name = t.name().map_or("", SyntaxToken::text);
  let schema = t.schema().map_or("", |n| n.syntax().text());
  let mut out = format!("(deftable {name}:{{{schema}}}");
  append_doc_only(&mut out, t.syntax());
  out.push(')');
  out
}

fn emit_defenum(e: ast::Defenum<'_>) -> Vec<String> {
  let enum_name = e.name().map_or("", SyntaxToken::text);
  e.variants()
    .map(|v| {
      let variant = v.text();
      format!("(defconst {enum_name}_{variant}:string \"{variant}\")")
    })
    .collect()
}

fn ledger_ast_user_schema(ty: Option<AstType<'_>>) -> Option<String> {
  let ty = ty?;
  let value_ty = match ty {
    AstType::App(app) => {
      let head = app.head().map_or("", SyntaxToken::text);
      let args: Vec<_> = app.args().collect();
      match (head, args.as_slice()) {
        ("map", [TypeArg::Type(_), TypeArg::Type(v)]) => *v,
        ("cell" | "list", [TypeArg::Type(t)])
        | ("merkle-tree" | "historic-merkle-tree" | "private-tree", [TypeArg::Int(_), TypeArg::Type(t)]) => *t,
        _ => ty,
      }
    },
    _ => ty,
  };
  match value_ty {
    AstType::Schema { head, schema } if head.text() == "object" => Some(schema.syntax().text().to_owned()),
    _ => None,
  }
}

fn lower_ext_type(ty: &ExtType) -> String {
  match ty {
    ExtType::U8
    | ExtType::U16
    | ExtType::U32
    | ExtType::U64
    | ExtType::U128
    | ExtType::I64
    | ExtType::I128
    | ExtType::Field
    | ExtType::Prim(PrimType::Integer) => "integer".to_owned(),
    ExtType::Bytes(_)
    | ExtType::PubKey
    | ExtType::ContractAddr
    | ExtType::Enum(_)
    | ExtType::Prim(PrimType::String) => "string".to_owned(),
    ExtType::Prim(PrimType::Bool) => "bool".to_owned(),
    ExtType::Prim(PrimType::Decimal) => "decimal".to_owned(),
    ExtType::Prim(PrimType::Time) => "time".to_owned(),
    ExtType::Prim(PrimType::Guard) => "guard".to_owned(),
    ExtType::Prim(PrimType::Unit) => "unit".to_owned(),
    ExtType::Vec(_, el) | ExtType::List(el) => format!("[{}]", lower_ext_type(el)),
    ExtType::Maybe(_) | ExtType::Either(_, _) | ExtType::JubjubPoint | ExtType::AnyObject | ExtType::Any => {
      "object".to_owned()
    },
    ExtType::Object(schema) => format!("object{{{schema}}}"),
    ExtType::ModRef(ifaces) => {
      let names: Vec<String> = ifaces.iter().map(ToString::to_string).collect();
      format!("module{{{}}}", names.join(","))
    },
  }
}

fn env_data_decoder(param_name: &str, ty: Option<&ExtType>) -> String {
  let key = escape_pact_string(param_name);
  match ty {
    Some(
      ExtType::U8
      | ExtType::U16
      | ExtType::U32
      | ExtType::U64
      | ExtType::U128
      | ExtType::I64
      | ExtType::I128
      | ExtType::Field
      | ExtType::Prim(PrimType::Integer),
    ) => format!("(read-integer \"{key}\")"),
    Some(ExtType::Prim(PrimType::Decimal)) => format!("(read-decimal \"{key}\")"),
    Some(
      ExtType::Bytes(_) | ExtType::PubKey | ExtType::ContractAddr | ExtType::Enum(_) | ExtType::Prim(PrimType::String),
    ) => format!("(read-string \"{key}\")"),
    Some(ExtType::Prim(PrimType::Guard)) => format!("(read-keyset \"{key}\")"),
    _ => format!("(read-msg \"{key}\")"),
  }
}

fn default_kadena_literal(ty: &ExtType) -> &'static str {
  match ty {
    ExtType::Prim(PrimType::Bool) => "false",
    ExtType::Prim(PrimType::Decimal) => "0.0",
    ExtType::Prim(PrimType::String)
    | ExtType::Bytes(_)
    | ExtType::PubKey
    | ExtType::ContractAddr
    | ExtType::Enum(_) => "\"\"",
    ExtType::List(_) | ExtType::Vec(_, _) => "[]",
    ExtType::Maybe(_) => "{ \"is-some\": false, \"value\": 0 }",
    ExtType::Either(_, _) => "{ \"is-left\": false, \"left\": 0, \"right\": 0 }",
    ExtType::AnyObject | ExtType::Object(_) | ExtType::JubjubPoint => "{}",
    _ => "0",
  }
}

fn escape_pact_string(s: &str) -> String {
  let mut out = String::with_capacity(s.len());
  for ch in s.chars() {
    match ch {
      '\\' => out.push_str("\\\\"),
      '"' => out.push_str("\\\""),
      '\n' => out.push_str("\\n"),
      '\t' => out.push_str("\\t"),
      _ => out.push(ch),
    }
  }
  out
}

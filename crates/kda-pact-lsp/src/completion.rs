//! Completion. The context comes from the tokens before the cursor, which
//! half-written code still has when its tree is mostly error nodes: after
//! `m.` the members of `m`, after `x::` the members of `x`'s interfaces, in
//! an object or binding the fields of its schema, after `object{` the
//! schemas, in the capability position of `with-capability` and its kin
//! the capabilities, in the table position of `insert` and its kin the
//! tables, in the string of `keyset-ref-guard` and its kin the keysets
//! the workspace defines, and anywhere else the names in scope, the
//! members of modules not imported yet (with the `use` that imports
//! them), and the templates of the forms that fit there.
//!
//! Documentation is left out of the list and filled in when the client
//! resolves the item it shows.

use std::collections::BTreeSet;

use kda_pact_ir::Builtin;
use kda_pact_repl::ReplNative;
use kda_pact_syntax::SyntaxKind as K;
use lsp_types::{
  CompletionItem, CompletionItemKind, CompletionItemLabelDetails, CompletionParams, CompletionResponse,
  CompletionTextEdit, Documentation, InsertTextFormat, MarkupContent, MarkupKind, TextEdit,
};
use serde_json::json;

use crate::docs;
use crate::hover::{extended_form_doc, extended_type_doc, ledger_op_doc, signature};
use crate::lines::to_u32;
use crate::model::{DefKind, FileModel, ModName, Span, Target};
use crate::server::{Snapshot, locate};
use crate::workspace::{FileId, Resolved, Workspace};

const EXTENDED_TYPES: [&str; 18] = [
  "u8",
  "u16",
  "u32",
  "u64",
  "u128",
  "i64",
  "i128",
  "field",
  "bytes16",
  "bytes32",
  "bytes64",
  "pubkey",
  "contract-addr",
  "jubjub-point",
  "bytes",
  "vec",
  "maybe",
  "either",
];

const STANDARD_TYPES: [&str; 10] = [
  "integer", "decimal", "string", "bool", "time", "guard", "keyset", "unit", "list", "object",
];

const LEDGER_OPS: [&str; 8] = ["read", "set", "inc", "spend!", "commit!", "get", "put", "has?"];

fn def_kind(kind: DefKind) -> CompletionItemKind {
  match kind {
    DefKind::Defun | DefKind::Defcircuit => CompletionItemKind::FUNCTION,
    DefKind::Defcap => CompletionItemKind::EVENT,
    DefKind::Defconst => CompletionItemKind::CONSTANT,
    DefKind::Defschema => CompletionItemKind::STRUCT,
    DefKind::Deftable | DefKind::Defledger => CompletionItemKind::VARIABLE,
    DefKind::Defpact => CompletionItemKind::METHOD,
    DefKind::Definit => CompletionItemKind::CONSTRUCTOR,
    DefKind::Defenum => CompletionItemKind::ENUM,
  }
}

struct Items<'w> {
  ws: &'w Workspace,
  model: &'w FileModel,
  /// What the chosen item replaces: the name being typed.
  replace: Span,
  seen: BTreeSet<String>,
  out: Vec<CompletionItem>,
}

impl Items<'_> {
  fn push(&mut self, label: String, kind: CompletionItemKind, detail: Option<String>, docs: Option<String>) {
    self.push_text(label.clone(), label, kind, detail, docs);
  }

  fn push_text(
    &mut self,
    label: String,
    text: String,
    kind: CompletionItemKind,
    detail: Option<String>,
    docs: Option<String>,
  ) {
    if !self.seen.insert(label.clone()) {
      return;
    }
    self.out.push(CompletionItem {
      text_edit: Some(CompletionTextEdit::Edit(TextEdit {
        range: self.model.range(&self.replace),
        new_text: text,
      })),
      label,
      kind: Some(kind),
      detail,
      documentation: docs.map(|value| {
        Documentation::MarkupContent(MarkupContent {
          kind: MarkupKind::Markdown,
          value,
        })
      }),
      ..CompletionItem::default()
    });
  }

  fn def(&mut self, file: FileId, d: u32) {
    let def = self.ws.def(file, d);
    if !self.seen.insert(def.name.clone()) {
      return;
    }
    self
      .out
      .push(def_item(self.ws, file, d, self.model.range(&self.replace)));
  }

  fn members(&mut self, file: FileId, module: u32) {
    for d in self.ws.module_decl(file, module).defs.clone() {
      self.def(file, d);
    }
  }

  fn snippet(&mut self, label: &str, detail: &str, body: &str) {
    if !self.seen.insert(label.to_owned()) {
      return;
    }
    self.out.push(CompletionItem {
      label: label.to_owned(),
      kind: Some(CompletionItemKind::SNIPPET),
      detail: Some(detail.to_owned()),
      insert_text_format: Some(InsertTextFormat::SNIPPET),
      text_edit: Some(CompletionTextEdit::Edit(TextEdit {
        range: self.model.range(&self.replace),
        new_text: body.to_owned(),
      })),
      ..CompletionItem::default()
    });
  }

  fn native(&mut self, name: &'static str) {
    let detail = docs::syntax(name).first().map(|s| (*s).to_owned());
    if !self.seen.insert(name.to_owned()) {
      return;
    }
    self.out.push(CompletionItem {
      text_edit: Some(CompletionTextEdit::Edit(TextEdit {
        range: self.model.range(&self.replace),
        new_text: name.to_owned(),
      })),
      label: name.to_owned(),
      kind: Some(CompletionItemKind::FUNCTION),
      detail,
      data: Some(serde_json::Value::String(name.to_owned())),
      ..CompletionItem::default()
    });
  }
}

fn def_item(ws: &Workspace, file: FileId, d: u32, range: lsp_types::Range) -> CompletionItem {
  let def = ws.def(file, d);
  let detail = signature(def).lines().next().map(str::to_owned);
  CompletionItem {
    text_edit: Some(CompletionTextEdit::Edit(TextEdit {
      range,
      new_text: def.name.clone(),
    })),
    label: def.name.clone(),
    kind: Some(def_kind(def.kind)),
    detail,
    data: Some(json!({"file": file.0, "def": d})),
    ..CompletionItem::default()
  }
}

/// The significant tokens before `offset`, nearest first, and the name
/// being typed at `offset` if any.
fn context(model: &FileModel, offset: u32) -> (Vec<usize>, Option<usize>) {
  let tokens = &model.parse.tokens;
  let end = tokens.starts.partition_point(|&s| s < offset);
  let mut before: Vec<usize> = (0..end).rev().filter(|&i| !tokens.kinds[i].is_trivia()).collect();
  let typing = before.first().copied().filter(|&i| {
    tokens.starts[i + 1] >= offset && matches!(tokens.kinds[i], K::Ident | K::Tick) || lone_tick(model, i)
  });
  if typing.is_some() {
    before.remove(0);
  }
  (before, typing)
}

/// A `'` with no name after it yet, which does not lex as a symbol.
fn lone_tick(model: &FileModel, i: usize) -> bool {
  let tokens = &model.parse.tokens;
  tokens.kinds[i] == K::LexError && tokens.text(&model.text, i).starts_with('\'')
}

/// The innermost bracket still open at the first of `before`.
fn opener(model: &FileModel, before: &[usize]) -> Option<usize> {
  let kinds = &model.parse.tokens.kinds;
  let mut depth = 0usize;
  for &i in before {
    match kinds[i] {
      K::RParen | K::RBracket | K::RBrace => depth += 1,
      K::LParen | K::LBracket | K::LBrace => {
        if depth == 0 {
          return Some(i);
        }
        depth -= 1;
      },
      _ => {},
    }
  }
  None
}

/// The module path before a trailing `.`: `[m]` or `[ns, m]`.
fn qualifier(model: &FileModel, before: &[usize]) -> Vec<String> {
  let tokens = &model.parse.tokens;
  let mut parts = Vec::new();
  let mut rest = before;
  while let [dot, name, tail @ ..] = rest
    && tokens.kinds[*dot] == K::Dot
    && tokens.kinds[*name] == K::Ident
  {
    parts.push(tokens.text(&model.text, *name).to_owned());
    rest = tail;
  }
  parts.reverse();
  parts
}

/// The schema whose fields an object or binding opened at `brace` holds:
/// that of the table the enclosing application's first argument names.
fn schema_of_brace(ws: &Workspace, file: FileId, model: &FileModel, brace: usize) -> Option<(FileId, u32)> {
  let tokens = &model.parse.tokens;
  let before: Vec<usize> = (0..brace).rev().filter(|&i| !tokens.kinds[i].is_trivia()).collect();
  let paren = opener(model, &before)?;
  if tokens.kinds[paren] != K::LParen {
    return None;
  }
  let sig: Vec<usize> = (paren + 1..brace).filter(|&i| !tokens.kinds[i].is_trivia()).collect();
  // The last identifier of each argument that is a name, `None` for any
  // other: the head, then the table.
  let mut args: Vec<Option<usize>> = Vec::new();
  for (n, &i) in sig.iter().enumerate() {
    let after_dot = n > 0 && tokens.kinds[sig[n - 1]] == K::Dot;
    match tokens.kinds[i] {
      K::Dot => {},
      K::Ident if after_dot => {
        if let Some(last) = args.last_mut() {
          *last = Some(i);
        }
      },
      K::Ident => args.push(Some(i)),
      _ => args.push(None),
    }
    if args.len() > 2 {
      break;
    }
  }
  let table = (*args.get(1)?)?;
  let Some(Resolved::Def(tf, td)) = ws.symbol_at(file, tokens.starts[table]) else {
    return None;
  };
  let def = ws.def(tf, td);
  if def.kind != DefKind::Deftable {
    return None;
  }
  let table_model = ws.model(tf);
  table_model
    .refs
    .iter()
    .filter(|r| def.span.start <= r.span.start && r.span.end <= def.span.end)
    .find_map(|r| match ws.resolve(tf, r) {
      Some(Resolved::Def(sf, sd)) if ws.def(sf, sd).kind == DefKind::Defschema => Some((sf, sd)),
      _ => None,
    })
}

/// The schemas a file can name: its own, and those of the modules it uses.
fn visible_schemas(ws: &Workspace, file: FileId, model: &FileModel) -> Vec<(FileId, u32)> {
  let mut out: Vec<(FileId, u32)> = model
    .defs
    .iter()
    .enumerate()
    .filter(|(_, d)| d.kind == DefKind::Defschema)
    .map(|(i, _)| (file, to_u32(i)))
    .collect();
  for u in &model.uses {
    if let Some((f, m)) = ws.find_module(file, &u.module) {
      let used = ws.model(f);
      for d in ws.module_decl(f, m).defs.clone() {
        if used.defs[d as usize].kind == DefKind::Defschema {
          out.push((f, d));
        }
      }
    }
  }
  out
}

fn fields(items: &mut Items<'_>, schemas: &[(FileId, u32)], typing_tick: bool) {
  for &(f, d) in schemas {
    let schema = items.ws.def(f, d);
    for field in &schema.params {
      let text = format!("'{}", field.name);
      let label = if typing_tick { text.clone() } else { field.name.clone() };
      let detail = Some(format!(
        "{}{} ({})",
        field.name,
        field.ty.as_ref().map(|t| format!(":{t}")).unwrap_or_default(),
        schema.name
      ));
      items.push_text(label, text, CompletionItemKind::FIELD, detail, None);
    }
  }
}

/// The definitions a bare name can refer to at `offset`: the enclosing
/// module's members, the script's own, and those of the modules used.
fn visible_defs(ws: &Workspace, file: FileId, offset: u32) -> Vec<(FileId, u32)> {
  let model = ws.model(file);
  let module = model.module_at(offset);
  let mut out: Vec<(FileId, u32)> = Vec::new();
  if let Some(m) = module {
    out.extend(model.modules[m as usize].defs.clone().map(|d| (file, d)));
  }
  out.extend(
    (0..to_u32(model.defs.len()))
      .filter(|&d| model.defs[d as usize].module.is_none())
      .map(|d| (file, d)),
  );
  let uses = model
    .uses
    .iter()
    .filter(|u| (module.is_some() && u.owner == module) || (u.owner.is_none() && u.at < offset));
  for u in uses {
    let Some((f, m)) = ws.find_module(file, &u.module) else {
      continue;
    };
    let imported = ws.model(f);
    for d in ws.module_decl(f, m).defs.clone() {
      let def = &imported.defs[d as usize];
      if u
        .imports
        .as_ref()
        .is_none_or(|names| names.iter().any(|n| n.name == def.name))
      {
        out.push((f, d));
      }
    }
  }
  out
}

/// How many members of modules not imported are offered at most: they
/// come from the whole workspace and only help once a prefix narrows
/// them.
const AUTO_IMPORT_LIMIT: usize = 64;

/// Members of modules the code does not import whose names start with
/// `prefix`, each with the edit that adds `(use module)` where the code
/// is: at the top of the enclosing module, or before the top-level form.
fn auto_import(items: &mut Items<'_>, offset: u32, prefix: &str) {
  let ws = items.ws;
  let model = items.model;
  let module = model.module_at(offset);
  let at = match module {
    Some(m) => model.modules[m as usize].items_at,
    None => model
      .root()
      .child_nodes()
      .map(kda_pact_syntax::ast::SyntaxNode::byte_range)
      .find(|r| r.start <= offset && offset <= r.end)
      .map_or(offset, |r| r.start),
  };
  let indent = {
    let line_start = model.text[..at as usize].rfind('\n').map_or(0, |i| i + 1);
    model.text[line_start..at as usize]
      .chars()
      .take_while(|c| c.is_whitespace())
      .collect::<String>()
  };
  let own = module.map(|m| model.modules[m as usize].name.clone());
  let mut added = 0;
  for (f, m) in ws.all_modules() {
    if added >= AUTO_IMPORT_LIMIT {
      break;
    }
    let decl = ws.module_decl(f, m);
    if decl.interface || own.as_ref() == Some(&decl.name) {
      continue;
    }
    for d in decl.defs.clone() {
      let def = ws.def(f, d);
      if !def.name.starts_with(prefix)
        || matches!(def.kind, DefKind::Deftable | DefKind::Defledger | DefKind::Definit)
        || items.seen.contains(&def.name)
        || added >= AUTO_IMPORT_LIMIT
      {
        continue;
      }
      let mut item = def_item(ws, f, d, model.range(&items.replace));
      item.label_details = Some(CompletionItemLabelDetails {
        detail: None,
        description: Some(format!("use {}", decl.name)),
      });
      item.sort_text = Some(format!("~{}", def.name));
      item.additional_text_edits = Some(vec![TextEdit {
        range: model.range(&(at..at)),
        new_text: format!("(use {})\n{indent}", decl.name),
      }]);
      items.out.push(item);
      added += 1;
    }
  }
}

fn scope(items: &mut Items<'_>, file: FileId, offset: u32) {
  let ws = items.ws;
  let model = items.model;
  for l in model.locals_at(offset) {
    let local = &model.locals[l as usize];
    let detail = local.ty.as_ref().map(|t| format!("{}:{t}", local.name));
    items.push(local.name.clone(), CompletionItemKind::VARIABLE, detail, None);
  }
  for (f, d) in visible_defs(ws, file, offset) {
    items.def(f, d);
  }
  for name in Builtin::ALL.iter().filter(|b| !b.is_overload()).map(|b| b.name()) {
    items.native(name);
  }
  for name in docs::core_natives() {
    items.native(name);
  }
  if model.script {
    for n in ReplNative::ALL.iter().filter(|n| n.overload_of().is_none()) {
      items.native(n.name());
    }
  }
  if model.parse_options.syntax_sugars {
    for kw in ["when", "unless", "match", "->", "->>", "some", "none", "left", "right"] {
      items.push(
        kw.to_owned(),
        CompletionItemKind::KEYWORD,
        Some("extended syntax".to_owned()),
        extended_form_doc(kw).map(str::to_owned),
      );
    }
    for op in LEDGER_OPS {
      items.push(
        format!("ledger.{op}"),
        CompletionItemKind::FUNCTION,
        Some("ledger operation".to_owned()),
        ledger_op_doc(op).map(str::to_owned),
      );
    }
  }
  if model.parse_options.extended_types {
    for ty in EXTENDED_TYPES {
      items.push(
        ty.to_owned(),
        CompletionItemKind::TYPE_PARAMETER,
        Some("extended type".to_owned()),
        extended_type_doc(ty).map(str::to_owned),
      );
    }
  }
  let modules: Vec<(FileId, u32)> = ws.all_modules().collect();
  for (f, m) in modules {
    let decl = ws.module_decl(f, m);
    let kind = if decl.interface {
      CompletionItemKind::INTERFACE
    } else {
      CompletionItemKind::MODULE
    };
    items.push(
      decl.name.name.clone(),
      kind,
      Some(decl.name.to_string()),
      decl.docs.clone(),
    );
  }
}

/// Where a form opened by the `(` just before the cursor sits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FormPlace {
  TopLevel,
  ModuleBody,
  Expression,
}

fn form_place(model: &FileModel, before: &[usize], offset: u32) -> FormPlace {
  let tokens = &model.parse.tokens;
  match opener(model, before.get(1..).unwrap_or_default()) {
    None => FormPlace::TopLevel,
    Some(o) => {
      let in_module_body = model
        .module_at(offset)
        .is_some_and(|m| model.modules[m as usize].span.start == tokens.starts[o]);
      if in_module_body {
        FormPlace::ModuleBody
      } else {
        FormPlace::Expression
      }
    },
  }
}

const KEYWORDS: [K; 16] = [
  K::Let,
  K::LetStar,
  K::Lambda,
  K::ModuleKw,
  K::InterfaceKw,
  K::UseKw,
  K::DefunKw,
  K::DefcapKw,
  K::DefconstKw,
  K::DefschemaKw,
  K::DeftableKw,
  K::DefpactKw,
  K::BlessKw,
  K::ImplementsKw,
  K::StepKw,
  K::StepWithRollbackKw,
];

/// The forms that fit after a `(` at `place`, as snippets the client
/// expands, or as keywords when it cannot.
fn forms(items: &mut Items<'_>, place: FormPlace, snippets: bool) {
  let syntax_sugars = items.model.parse_options.syntax_sugars;
  if !snippets {
    for k in KEYWORDS {
      items.push(k.canonical_text().to_owned(), CompletionItemKind::KEYWORD, None, None);
    }
    if syntax_sugars {
      extended_form_keywords(items);
    }
    return;
  }
  let templates: &[(&str, &str, &str)] = match place {
    FormPlace::TopLevel => &[
      (
        "module",
        "a module",
        "module ${1:name} ${2:GOVERNANCE}\n  @doc \"${3}\"\n\n  (defcap ${2:GOVERNANCE} ()\n    ${4:true})\n\n  $0",
      ),
      (
        "interface",
        "an interface",
        "interface ${1:name}\n  @doc \"${2}\"\n\n  $0",
      ),
      ("use", "import a module", "use ${1:module}"),
      ("defun", "a script function", "defun ${1:name} (${2})\n  $0"),
      ("defconst", "a script constant", "defconst ${1:NAME} ${0:value}"),
    ],
    FormPlace::ModuleBody => &[
      (
        "defun",
        "a function",
        "defun ${1:name}:${2:string} (${3})\n  @doc \"${4}\"\n  $0",
      ),
      (
        "defcap",
        "a capability",
        "defcap ${1:NAME} (${2})\n  @doc \"${3}\"\n  ${0:true}",
      ),
      (
        "defcap @managed",
        "a managed capability",
        "defcap ${1:NAME} (${2:amount:decimal})\n  @managed ${3:amount} ${4:${1}-mgr}\n  ${0:true}",
      ),
      (
        "defcap @event",
        "an event",
        "defcap ${1:NAME} (${2})\n  @event\n  ${0:true}",
      ),
      (
        "defconst",
        "a constant",
        "defconst ${1:NAME}:${2:string} ${3:value}\n  @doc \"${0}\"",
      ),
      (
        "defschema",
        "a schema",
        "defschema ${1:name}\n  @doc \"${2}\"\n  ${3:field}:${0:string}",
      ),
      ("deftable", "a table", "deftable ${1:name}:{${0:schema}}"),
      (
        "defpact",
        "a multi-step transaction",
        "defpact ${1:name}:${2:string} (${3})\n  (step\n    $0)",
      ),
      ("use", "import a module", "use ${1:module}"),
      ("implements", "implement an interface", "implements ${1:interface}"),
    ],
    FormPlace::Expression => &[
      ("let", "bind names", "let ((${1:name} ${2:value}))\n  $0"),
      ("let*", "bind names in order", "let* ((${1:name} ${2:value}))\n  $0"),
      ("if", "a conditional", "if ${1:condition}\n  ${2:then}\n  ${0:else}"),
      ("lambda", "a function value", "lambda (${1:x}) $0"),
      (
        "with-capability",
        "acquire a capability",
        "with-capability (${1:CAP})\n  $0",
      ),
      ("enforce", "a precondition", "enforce ${1:condition} \"${0:message}\""),
      (
        "with-read",
        "read a row and bind its fields",
        "with-read ${1:table} ${2:key}\n  { '${3:field} := ${4:name} }\n  $0",
      ),
      ("step", "a defpact step", "step\n  $0"),
    ],
  };
  for (label, detail, body) in templates {
    items.snippet(label, detail, body);
  }
  if syntax_sugars {
    extended_form_snippets(items, place);
  }
}

fn extended_form_keywords(items: &mut Items<'_>) {
  for kw in [
    "defcircuit",
    "defledger",
    "definit",
    "defenum",
    "match",
    "when",
    "unless",
    "->",
    "->>",
  ] {
    items.push(
      kw.to_owned(),
      CompletionItemKind::KEYWORD,
      Some("extended syntax".to_owned()),
      extended_form_doc(kw).map(str::to_owned),
    );
  }
}

fn extended_form_snippets(items: &mut Items<'_>, place: FormPlace) {
  let ext_templates: &[(&str, &str, &str)] = match place {
    FormPlace::ModuleBody => &[
      (
        "defcircuit",
        "a ZK circuit entry point",
        "defcircuit ${1:name}:${2:u64} (${3} (witness ${4:secret:field}))\n  $0",
      ),
      (
        "defledger",
        "a typed ledger declaration",
        "defledger ${1:name}:${2:(cell u64)}",
      ),
      ("definit", "a module constructor", "definit (${1})\n  $0"),
      (
        "defenum",
        "an enumeration type",
        "defenum ${1:Name}\n  ${2:VariantA}\n  ${0:VariantB}",
      ),
    ],
    FormPlace::Expression => &[
      ("match", "pattern match", "match ${1:expr}\n  (${2:_} $0)"),
      ("when", "conditional execution", "when ${1:condition}\n  $0"),
      ("unless", "negated conditional", "unless ${1:condition}\n  $0"),
      ("->", "thread-first pipeline", "-> ${1:value}\n  ($0)"),
      ("->>", "thread-last pipeline", "->> ${1:value}\n  ($0)"),
    ],
    FormPlace::TopLevel => &[],
  };
  for (label, detail, body) in ext_templates {
    items.snippet(label, detail, body);
  }
}

/// The fields an object or binding open before the cursor can hold.
fn object_fields(items: &mut Items<'_>, file: FileId, before: &[usize], typing_tick: bool) {
  let (ws, model) = (items.ws, items.model);
  let schemas = opener(model, before)
    .filter(|&o| model.parse.tokens.kinds[o] == K::LBrace)
    .and_then(|o| schema_of_brace(ws, file, model, o))
    .map_or_else(|| visible_schemas(ws, file, model), |s| vec![s]);
  fields(items, &schemas, typing_tick);
}

/// After `m.` the members of `m` and the modules of namespace `m`; after
/// `ns.m.` the members of `ns.m`.
fn qualified(items: &mut Items<'_>, file: FileId, path: &[String]) {
  let ws = items.ws;
  if let [head] = path
    && items.model.parse_options.syntax_sugars
  {
    if head == "ledger" {
      for op in LEDGER_OPS {
        items.push(
          op.to_owned(),
          CompletionItemKind::FUNCTION,
          Some(format!("ledger.{op}")),
          ledger_op_doc(op).map(str::to_owned),
        );
      }
    }
    for def in &items.model.defs {
      if def.kind == DefKind::Defenum && def.name == *head {
        for v in &def.params {
          items.push(
            v.name.clone(),
            CompletionItemKind::ENUM_MEMBER,
            Some(format!("{head}.{}", v.name)),
            None,
          );
        }
      }
    }
  }
  let module = match path {
    [m] => ModName {
      namespace: None,
      name: m.clone(),
    },
    [ns, m] => ModName {
      namespace: Some(ns.clone()),
      name: m.clone(),
    },
    _ => return,
  };
  if let Some((f, i)) = ws.find_module(file, &module) {
    items.members(f, i);
  }
  if let [ns] = path {
    let in_namespace: Vec<(FileId, u32)> = ws
      .all_modules()
      .filter(|&(f, i)| ws.module_decl(f, i).name.namespace.as_deref() == Some(ns.as_str()))
      .collect();
    for (f, i) in in_namespace {
      let decl = ws.module_decl(f, i);
      items.push(
        decl.name.name.clone(),
        CompletionItemKind::MODULE,
        None,
        decl.docs.clone(),
      );
    }
  }
}

/// The natives whose first argument applies a capability.
const CAPABILITY_NATIVES: [&str; 7] = [
  "with-capability",
  "require-capability",
  "install-capability",
  "compose-capability",
  "emit-event",
  "test-capability",
  "acquire-module-admin",
];

/// The natives whose first argument is a table.
const TABLE_NATIVES: [&str; 15] = [
  "insert",
  "read",
  "update",
  "write",
  "with-read",
  "with-default-read",
  "select",
  "keys",
  "fold-db",
  "create-table",
  "describe-table",
  "txlog",
  "txids",
  "keylog",
  "select-with-fields",
];

/// The natives whose first argument names a keyset.
const KEYSET_NATIVES: [&str; 4] = ["keyset-ref-guard", "define-keyset", "enforce-keyset", "describe-keyset"];

/// Inside the string argument of a keyset native: the keyset names the
/// workspace uses, replacing what is typed between the quotes.
fn keyset_names(s: &Snapshot, file: FileId, offset: u32) -> Option<Vec<CompletionItem>> {
  let ws = &s.ws;
  let model = ws.model(file);
  let tokens = &model.parse.tokens;
  let i = tokens.starts.partition_point(|&st| st < offset).checked_sub(1)?;
  let text = tokens.text(&model.text, i);
  let in_string = matches!(tokens.kinds[i], K::String | K::LexError) && text.starts_with('"');
  if !in_string || tokens.starts[i] >= offset {
    return None;
  }
  let mut sig = (0..i).rev().filter(|&j| !tokens.kinds[j].is_trivia());
  let head = sig.next()?;
  let paren = sig.next()?;
  if tokens.kinds[paren] != K::LParen || !KEYSET_NATIVES.contains(&tokens.text(&model.text, head)) {
    return None;
  }
  let start = tokens.starts[i] + 1;
  let range = model.range(&(start..offset));
  let typed = tokens.starts[i];
  let mut names: Vec<&str> = ws
    .files()
    .flat_map(|(id, f)| {
      f.model
        .keysets
        .iter()
        .filter(move |k| !(id == file && k.span.start == typed))
        .map(|k| k.name.as_str())
    })
    .filter(|n| !n.is_empty())
    .collect();
  names.sort_unstable();
  names.dedup();
  Some(
    names
      .into_iter()
      .map(|name| CompletionItem {
        label: name.to_owned(),
        kind: Some(CompletionItemKind::CONSTANT),
        detail: Some("keyset".to_owned()),
        text_edit: Some(CompletionTextEdit::Edit(TextEdit {
          range,
          new_text: name.to_owned(),
        })),
        ..CompletionItem::default()
      })
      .collect(),
  )
}

pub(crate) fn completion(s: &Snapshot, p: &CompletionParams) -> Option<CompletionResponse> {
  let ws = &*s.ws;
  let (file, offset) = locate(ws, &p.text_document_position)?;
  if let Some(items) = keyset_names(s, file, offset) {
    return Some(CompletionResponse::Array(items));
  }
  let model = ws.model(file);
  let tokens = &model.parse.tokens;
  let (before, typing) = context(model, offset);
  let replace = typing.map_or(offset..offset, |i| tokens.starts[i]..offset);
  let mut items = Items {
    ws,
    model,
    replace,
    seen: BTreeSet::new(),
    out: Vec::new(),
  };
  let kind_at = |n: usize| before.get(n).map(|&i| tokens.kinds[i]);
  let text_at = |n: usize| before.get(n).map_or("", |&i| tokens.text(&model.text, i));
  let typing_tick = typing.is_some_and(|i| tokens.kinds[i] == K::Tick || lone_tick(model, i));
  match kind_at(0) {
    _ if typing_tick => object_fields(&mut items, file, &before, true),
    Some(K::Dot) => qualified(&mut items, file, &qualifier(model, &before)),
    Some(K::DynAcc) => {
      let local = before.get(1).and_then(|&i| model.ref_at(tokens.starts[i]));
      if let Some(Target::Local(l)) = local.map(|r| &r.target) {
        for iface in &model.locals[*l as usize].interfaces {
          if let Some((f, i)) = ws.find_module(file, iface) {
            items.members(f, i);
          }
        }
      }
    },
    Some(K::LBrace) if matches!(text_at(1), "object" | "table") || kind_at(1) == Some(K::Colon) => {
      for (f, d) in visible_schemas(ws, file, model) {
        items.def(f, d);
      }
    },
    Some(K::LBrace | K::Comma) if in_modref(model, &before) => {
      let interfaces: Vec<(FileId, u32)> = ws
        .all_modules()
        .filter(|&(f, i)| ws.module_decl(f, i).interface)
        .collect();
      for (f, i) in interfaces {
        let decl = ws.module_decl(f, i);
        items.push(
          decl.name.to_string(),
          CompletionItemKind::INTERFACE,
          None,
          decl.docs.clone(),
        );
      }
    },
    Some(K::LBrace | K::Comma) if opener(model, &before).is_some_and(|o| tokens.kinds[o] == K::LBrace) => {
      object_fields(&mut items, file, &before, false);
    },
    Some(K::Colon) if kind_at(1) == Some(K::Ident) => type_completions(&mut items, file, offset),
    Some(K::BindAssign) => {},
    Some(K::LParen)
      if kind_at(1) == Some(K::Ident) && kind_at(2) == Some(K::LParen) && CAPABILITY_NATIVES.contains(&text_at(1)) =>
    {
      for (f, d) in visible_defs(ws, file, offset) {
        if ws.def(f, d).kind == DefKind::Defcap {
          items.def(f, d);
        }
      }
    },
    Some(K::Ident) if kind_at(1) == Some(K::LParen) && TABLE_NATIVES.contains(&text_at(0)) => {
      for (f, d) in visible_defs(ws, file, offset) {
        if matches!(ws.def(f, d).kind, DefKind::Deftable | DefKind::Defledger) {
          items.def(f, d);
        }
      }
    },
    k => {
      if k == Some(K::LParen) {
        forms(&mut items, form_place(model, &before, offset), s.snippets());
      }
      scope(&mut items, file, offset);
      if let Some(t) = typing.filter(|&t| tokens.kinds[t] == K::Ident) {
        let prefix = &model.text[tokens.starts[t] as usize..offset as usize];
        if !prefix.is_empty() {
          auto_import(&mut items, offset, prefix);
        }
      }
    },
  }
  Some(CompletionResponse::Array(items.out))
}

fn type_completions(items: &mut Items<'_>, file: FileId, offset: u32) {
  for ty in STANDARD_TYPES {
    items.push(
      ty.to_owned(),
      CompletionItemKind::TYPE_PARAMETER,
      Some("type".to_owned()),
      None,
    );
  }
  if items.model.parse_options.extended_types {
    for ty in EXTENDED_TYPES {
      items.push(
        ty.to_owned(),
        CompletionItemKind::TYPE_PARAMETER,
        Some("extended type".to_owned()),
        extended_type_doc(ty).map(str::to_owned),
      );
    }
  }
  if items.model.parse_options.syntax_sugars {
    for (f, d) in visible_defs(items.ws, file, offset) {
      if items.ws.def(f, d).kind == DefKind::Defenum {
        items.def(f, d);
      }
    }
  }
}

/// Whether the brace open before the cursor is a `module{...}` type's.
fn in_modref(model: &FileModel, before: &[usize]) -> bool {
  let tokens = &model.parse.tokens;
  opener(model, before).is_some_and(|o| {
    tokens.kinds[o] == K::LBrace
      && (0..o)
        .rev()
        .find(|&i| !tokens.kinds[i].is_trivia())
        .is_some_and(|i| tokens.kinds[i] == K::ModuleKw)
  })
}

/// Fills in the documentation of a native or definition, left out of the
/// list to keep it small.
pub(crate) fn resolve(s: &Snapshot, item: &CompletionItem) -> CompletionItem {
  let mut item = item.clone();
  let doc = match &item.data {
    Some(serde_json::Value::String(name)) => docs::markdown(name).map(str::to_owned),
    Some(data) => {
      let index = |key: &str| {
        data
          .get(key)
          .and_then(serde_json::Value::as_u64)
          .and_then(|n| u32::try_from(n).ok())
      };
      match (index("file"), index("def")) {
        (Some(f), Some(d)) => {
          let file = FileId(f);
          s.ws
            .get(file)
            .and_then(|fm| fm.model.defs.get(d as usize))
            .filter(|def| def.name == item.label)
            .and_then(|_| crate::hover::describe(s, Resolved::Def(file, d), &item.label))
        },
        _ => None,
      }
    },
    None => None,
  };
  if let Some(value) = doc {
    item.documentation = Some(Documentation::MarkupContent(MarkupContent {
      kind: MarkupKind::Markdown,
      value,
    }));
  }
  item
}

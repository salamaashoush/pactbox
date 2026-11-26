//! Completion. The context comes from the tokens before the cursor, which
//! half-written code still has when its tree is mostly error nodes: after
//! `m.` the members of `m`, after `x::` the members of `x`'s interfaces, in
//! an object or binding the fields of its schema, after `object{` the
//! schemas, and anywhere else the names in scope.

use std::collections::BTreeSet;

use kda_pact_ir::Builtin;
use kda_pact_repl::ReplNative;
use kda_pact_syntax::SyntaxKind as K;
use lsp_types::{
  CompletionItem, CompletionItemKind, CompletionParams, CompletionResponse, CompletionTextEdit, Documentation,
  MarkupContent, MarkupKind, TextEdit,
};

use crate::docs;
use crate::hover::signature;
use crate::lines::to_u32;
use crate::model::{Def, DefKind, FileModel, ModName, Span, Target};
use crate::server::locate;
use crate::workspace::{FileId, Resolved, Workspace};

fn def_kind(kind: DefKind) -> CompletionItemKind {
  match kind {
    DefKind::Defun => CompletionItemKind::FUNCTION,
    DefKind::Defcap => CompletionItemKind::EVENT,
    DefKind::Defconst => CompletionItemKind::CONSTANT,
    DefKind::Defschema => CompletionItemKind::STRUCT,
    DefKind::Deftable => CompletionItemKind::VARIABLE,
    DefKind::Defpact => CompletionItemKind::METHOD,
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

  fn def(&mut self, def: &Def) {
    let detail = signature(def).lines().next().map(str::to_owned);
    self.push(def.name.clone(), def_kind(def.kind), detail, def.docs.clone());
  }

  fn members(&mut self, file: FileId, module: u32) {
    let ws = self.ws;
    let model = ws.model(file);
    for d in ws.module_decl(file, module).defs.clone() {
      self.def(&model.defs[d as usize]);
    }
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

fn scope(items: &mut Items<'_>, file: FileId, offset: u32, after_paren: bool) {
  let ws = items.ws;
  let model = items.model;
  for l in model.locals_at(offset) {
    let local = &model.locals[l as usize];
    let detail = local.ty.as_ref().map(|t| format!("{}:{t}", local.name));
    items.push(local.name.clone(), CompletionItemKind::VARIABLE, detail, None);
  }
  let module = model.module_at(offset);
  if let Some(m) = module {
    items.members(file, m);
  }
  for d in model.defs.iter().filter(|d| d.module.is_none()) {
    items.def(d);
  }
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
      if u.imports.as_ref().is_none_or(|names| names.contains(&def.name)) {
        items.def(def);
      }
    }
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
  if after_paren {
    let keywords = [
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
    for k in keywords {
      items.push(k.canonical_text().to_owned(), CompletionItemKind::KEYWORD, None, None);
    }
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

pub(crate) fn completion(ws: &Workspace, p: &CompletionParams) -> Option<CompletionResponse> {
  let (file, offset) = locate(ws, &p.text_document_position)?;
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
        items.def(ws.def(f, d));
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
    Some(K::Colon) if kind_at(1) == Some(K::Ident) => {},
    Some(K::BindAssign) => {},
    k => scope(&mut items, file, offset, k == Some(K::LParen)),
  }
  Some(CompletionResponse::Array(items.out))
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

/// Fills in a native's documentation, left out of the list to keep it
/// small.
pub(crate) fn resolve(_: &Workspace, item: &CompletionItem) -> CompletionItem {
  let mut item = item.clone();
  if let Some(serde_json::Value::String(name)) = &item.data
    && let Some(doc) = docs::markdown(name)
  {
    item.documentation = Some(Documentation::MarkupContent(MarkupContent {
      kind: MarkupKind::Markdown,
      value: doc.to_owned(),
    }));
  }
  item
}

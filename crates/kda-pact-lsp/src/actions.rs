//! Code actions: quick fixes for what the check and the lints report, and
//! refactorings at the cursor or over a selected expression.

use kda_pact_ir::Builtin;
use kda_pact_repl::ReplNative;
use kda_pact_syntax::SyntaxKind as K;
use kda_pact_syntax::ast::{App, Expr, LetExpr, SyntaxNode};
use lsp_types::{
  CodeAction, CodeActionKind, CodeActionOrCommand, CodeActionParams, CodeActionResponse, Diagnostic, NumberOrString,
  TextEdit, Uri, WorkspaceEdit,
};

use crate::diagnostics::code;
use crate::docs;
use crate::hover::{inferred, inferred_params, inferred_result};
use crate::inlay::annotation;
use crate::lines::to_u32;
use crate::model::{DefKind, FileModel, LocalKind, ModName, Span, Target};
use crate::server::Snapshot;
use crate::workspace::{FileId, Resolved, Workspace};

struct Actions<'s> {
  s: &'s Snapshot,
  file: FileId,
  uri: Uri,
  out: Vec<CodeActionOrCommand>,
}

impl<'s> Actions<'s> {
  fn model(&self) -> &'s FileModel {
    self.s.ws.model(self.file)
  }

  fn push(&mut self, title: String, kind: CodeActionKind, edits: Vec<TextEdit>, fixes: Option<&Diagnostic>) {
    self.out.push(CodeActionOrCommand::CodeAction(CodeAction {
      title,
      kind: Some(kind),
      diagnostics: fixes.map(|d| vec![d.clone()]),
      edit: Some(WorkspaceEdit {
        changes: Some(std::iter::once((self.uri.clone(), edits)).collect()),
        ..WorkspaceEdit::default()
      }),
      is_preferred: fixes.map(|_| true),
      ..CodeAction::default()
    }));
  }

  fn edit(&self, span: &Span, text: impl Into<String>) -> TextEdit {
    TextEdit {
      range: self.model().range(span),
      new_text: text.into(),
    }
  }
}

fn levenshtein(a: &str, b: &str) -> usize {
  let b: Vec<char> = b.chars().collect();
  let mut row: Vec<usize> = (0..=b.len()).collect();
  for (i, ca) in a.chars().enumerate() {
    let mut prev = row[0];
    row[0] = i + 1;
    for (j, &cb) in b.iter().enumerate() {
      let cur = row[j + 1];
      row[j + 1] = (prev + usize::from(ca != cb)).min(row[j] + 1).min(cur + 1);
      prev = cur;
    }
  }
  row[b.len()]
}

/// The candidates closest to `name`, nearest first, within a third of
/// its length.
pub(crate) fn closest<'c>(name: &str, candidates: impl Iterator<Item = &'c str>) -> Vec<String> {
  let limit = (name.chars().count() / 3).max(1);
  let mut found: Vec<(usize, String)> = candidates
    .filter(|c| *c != name)
    .map(|c| (levenshtein(name, c), c.to_owned()))
    .filter(|(d, _)| *d <= limit)
    .collect();
  found.sort();
  found.dedup();
  found.into_iter().take(3).map(|(_, c)| c).collect()
}

/// The leading whitespace of the line `offset` is on.
fn indentation(model: &FileModel, offset: u32) -> String {
  let start = model.text[..offset as usize].rfind('\n').map_or(0, |i| i + 1);
  model.text[start..offset as usize]
    .chars()
    .take_while(|c| *c == ' ' || *c == '\t')
    .collect()
}

/// `span` widened over the whitespace that separates it from what is
/// before it, or after it when it opens a list, so removing it leaves no
/// gap.
fn with_leading_space(model: &FileModel, span: &Span) -> Span {
  let space = [' ', '\t', '\n', '\r'];
  let before = model.text[..span.start as usize].trim_end_matches(space);
  if before.ends_with(['(', '[', '{']) {
    let after = &model.text[span.end as usize..];
    let skip = after.len() - after.trim_start_matches(space).len();
    return span.start..span.end + to_u32(skip);
  }
  to_u32(before.len())..span.end
}

/// The names a bare name can mean at `offset`.
pub(crate) fn names_in_scope(ws: &Workspace, file: FileId, offset: u32) -> Vec<String> {
  let model = ws.model(file);
  let mut out: Vec<String> = model
    .locals_at(offset)
    .into_iter()
    .map(|l| model.locals[l as usize].name.clone())
    .collect();
  let module = model.module_at(offset);
  out.extend(
    model
      .defs
      .iter()
      .filter(|d| d.module.is_none() || d.module == module)
      .map(|d| d.name.clone()),
  );
  for u in &model.uses {
    if let Some((f, m)) = ws.find_module(file, &u.module) {
      out.extend(
        ws.module_decl(f, m)
          .defs
          .clone()
          .map(|d| ws.def(f, d).name.clone())
          .filter(|n| u.imports.as_ref().is_none_or(|i| i.iter().any(|x| x.name == *n))),
      );
    }
  }
  out.extend(Builtin::ALL.iter().map(|b| b.name().to_owned()));
  out.extend(docs::core_natives().map(str::to_owned));
  if model.script {
    out.extend(ReplNative::ALL.iter().map(|n| n.name().to_owned()));
  }
  out
}

/// The workspace modules with a member `name`.
pub(crate) fn modules_with(ws: &Workspace, name: &str) -> Vec<(FileId, u32)> {
  ws.all_modules()
    .filter(|&(f, m)| !ws.module_decl(f, m).interface && ws.model(f).def_in(Some(m), name).is_some())
    .collect()
}

/// The edit importing `name` from `module` where `at` is: into an import
/// list of that module in scope, or as a new `use`.
fn import_edit(a: &Actions<'_>, module: &ModName, name: &str, at: u32) -> TextEdit {
  let model = a.model();
  let owner = model.module_at(at);
  let existing = model
    .uses
    .iter()
    .find(|u| u.module == *module && u.list.is_some() && (u.owner == owner || (u.owner.is_none() && u.at < at)));
  if let Some(list) = existing.and_then(|u| u.list.clone()) {
    let close = list.end - 1;
    let sep = if existing.is_some_and(|u| u.imports.as_ref().is_some_and(|i| !i.is_empty())) {
      " "
    } else {
      ""
    };
    return a.edit(&(close..close), format!("{sep}{name}"));
  }
  let insert = match owner {
    Some(m) => model.modules[m as usize].items_at,
    None => model
      .root()
      .child_nodes()
      .map(SyntaxNode::byte_range)
      .find(|r| r.start <= at && at <= r.end)
      .map_or(at, |r| r.start),
  };
  let indent = indentation(model, insert);
  a.edit(&(insert..insert), format!("(use {module} [{name}])\n{indent}"))
}

/// Fixes for a bare name nothing defines: import it, qualify it, or
/// correct its spelling.
fn unbound(a: &mut Actions<'_>, span: &Span, fixes: Option<&Diagnostic>) {
  let ws = &*a.s.ws;
  let name = a.model().slice(span).to_owned();
  for (f, m) in modules_with(ws, &name) {
    let module = ws.module_decl(f, m).name.clone();
    let import = import_edit(a, &module, &name, span.start);
    a.push(
      format!("Import `{name}` from `{module}`"),
      CodeActionKind::QUICKFIX,
      vec![import],
      fixes,
    );
    let qualify = a.edit(span, format!("{module}.{name}"));
    a.push(
      format!("Qualify as `{module}.{name}`"),
      CodeActionKind::QUICKFIX,
      vec![qualify],
      fixes,
    );
  }
  let candidates = names_in_scope(ws, a.file, span.start);
  for c in closest(&name, candidates.iter().map(String::as_str)) {
    let e = a.edit(span, c.clone());
    a.push(format!("Change to `{c}`"), CodeActionKind::QUICKFIX, vec![e], fixes);
  }
}

/// A member a module does not have: correct its spelling.
fn no_member(a: &mut Actions<'_>, span: &Span, module: &ModName, fixes: Option<&Diagnostic>) {
  let ws = &*a.s.ws;
  let Some((f, m)) = ws.find_module(a.file, module) else {
    return;
  };
  let name = a.model().slice(span).to_owned();
  let members: Vec<String> = ws
    .module_decl(f, m)
    .defs
    .clone()
    .map(|d| ws.def(f, d).name.clone())
    .collect();
  for c in closest(&name, members.iter().map(String::as_str)) {
    let e = a.edit(span, c.clone());
    a.push(
      format!("Change to `{module}.{c}`"),
      CodeActionKind::QUICKFIX,
      vec![e],
      fixes,
    );
  }
}

/// The members of the interfaces module `m` implements that it lacks, as
/// stubs before its closing parenthesis.
fn implement_members(a: &mut Actions<'_>, m: u32, fixes: Option<&Diagnostic>) {
  let ws = &*a.s.ws;
  let model = a.model();
  let decl = &model.modules[m as usize];
  let mut stubs = Vec::new();
  for (iface, _) in &decl.implements {
    let Some((f, i)) = ws.find_module(a.file, iface) else {
      continue;
    };
    let imodel = ws.model(f);
    for d in ws.module_decl(f, i).defs.clone() {
      let member = &imodel.defs[d as usize];
      let body = match member.kind {
        DefKind::Defun | DefKind::Defcap | DefKind::Defcircuit => "(enforce false \"not implemented\")",
        DefKind::Defpact => "(step (enforce false \"not implemented\"))",
        DefKind::Defconst
        | DefKind::Defschema
        | DefKind::Deftable
        | DefKind::Defledger
        | DefKind::Definit
        | DefKind::Defenum => continue,
      };
      if model.def_in(Some(m), &member.name).is_some() || stubs.iter().any(|(n, _)| n == &member.name) {
        continue;
      }
      let text = imodel.slice(&member.span);
      let head = text.strip_suffix(')').unwrap_or(text).trim_end();
      stubs.push((member.name.clone(), format!("{head}\n    {body})")));
    }
  }
  if stubs.is_empty() {
    return;
  }
  let close = model.text[..decl.span.end as usize]
    .rfind(')')
    .map_or(decl.span.end, to_u32);
  let text = stubs.iter().fold(String::new(), |mut out, (_, s)| {
    out.push_str("\n\n  ");
    out.push_str(s);
    out
  });
  let e = a.edit(&(close..close), text);
  let title = match stubs.as_slice() {
    [(name, _)] => format!("Implement `{name}`"),
    many => format!("Implement {} missing members", many.len()),
  };
  a.push(title, CodeActionKind::QUICKFIX, vec![e], fixes);
}

fn remove_unused(a: &mut Actions<'_>, span: &Span, d: &Diagnostic) {
  let model = a.model();
  let Some(l) = model.local_named_at(span.start) else {
    return;
  };
  let local = &model.locals[l as usize];
  let Some(binder) = local.binder.clone() else {
    return;
  };
  match local.kind {
    LocalKind::Let => {
      let siblings = model
        .locals
        .iter()
        .filter(|o| o.kind == LocalKind::Let && o.scope.end == local.scope.end && o.binder.is_some())
        .count();
      if siblings > 1 {
        let e = a.edit(&with_leading_space(model, &binder), "");
        a.push(
          format!("Remove `{}`", local.name),
          CodeActionKind::QUICKFIX,
          vec![e],
          Some(d),
        );
      }
    },
    LocalKind::Bind => {
      let after = &model.text[binder.end as usize..];
      let comma = after.trim_start().starts_with(',');
      let span = if comma {
        let skip = after.len() - after.trim_start().len() + 1;
        binder.start..binder.end + to_u32(skip)
      } else {
        with_leading_space(model, &binder)
      };
      let e = a.edit(&span, "");
      a.push(
        format!("Remove `{}`", local.name),
        CodeActionKind::QUICKFIX,
        vec![e],
        Some(d),
      );
    },
    LocalKind::Param | LocalKind::Lambda => {},
  }
}

fn remove_import(a: &mut Actions<'_>, span: &Span, d: &Diagnostic) {
  let model = a.model();
  let Some(u) = model
    .uses
    .iter()
    .find(|u| u.span.start <= span.start && span.end <= u.span.end)
  else {
    return;
  };
  if u.span == *span {
    let e = a.edit(&with_leading_space(model, &u.span), "");
    a.push(
      format!("Remove `(use {})`", u.module),
      CodeActionKind::QUICKFIX,
      vec![e],
      Some(d),
    );
  } else {
    let e = a.edit(&with_leading_space(model, span), "");
    let name = model.slice(span).to_owned();
    a.push(
      format!("Remove import `{name}`"),
      CodeActionKind::QUICKFIX,
      vec![e],
      Some(d),
    );
  }
}

fn add_doc(a: &mut Actions<'_>, offset: u32, fixes: Option<&Diagnostic>) {
  let model = a.model();
  if let Some(d) = model.def_named_at(offset) {
    let def = &model.defs[d as usize];
    if def.docs.is_some() {
      return;
    }
    let indent = indentation(model, def.span.start);
    let e = a.edit(&(def.doc_at..def.doc_at), format!("\n{indent}  @doc \"\""));
    a.push(
      format!("Add `@doc` to `{}`", def.name),
      CodeActionKind::REFACTOR_REWRITE,
      vec![e],
      fixes,
    );
  } else if let Some(m) = model.module_named_at(offset) {
    let decl = &model.modules[m as usize];
    if decl.docs.is_some() {
      return;
    }
    let at = decl.items_at;
    let indent = indentation(model, at);
    let e = a.edit(&(at..at), format!("@doc \"\"\n{indent}"));
    a.push(
      format!("Add `@doc` to `{}`", decl.name),
      CodeActionKind::REFACTOR_REWRITE,
      vec![e],
      fixes,
    );
  }
}

/// The inferred type written as an annotation, on a definition's name or
/// an unannotated parameter.
fn add_annotation(a: &mut Actions<'_>, offset: u32) {
  let model = a.model();
  let (def, at, index) = if let Some(d) = model.def_named_at(offset) {
    let def = &model.defs[d as usize];
    if def.ty.is_some() {
      return;
    }
    (d, def.name_span.end, None)
  } else if let Some(l) = model.local_named_at(offset) {
    let local = &model.locals[l as usize];
    let (Some(d), None, LocalKind::Param) = (local.def, &local.ty, local.kind) else {
      return;
    };
    let index = model.defs[d as usize].params.iter().position(|p| p.span == local.span);
    (d, local.span.end, index)
  } else {
    return;
  };
  let d = &model.defs[def as usize];
  let Some(m) = d.module else { return };
  let Some(member) = inferred(a.s, a.file, def) else {
    return;
  };
  let ty = match index {
    Some(i) => inferred_params(&member).get(i).cloned().flatten(),
    None => inferred_result(&member),
  };
  let Some(text) = ty
    .as_ref()
    .and_then(|t| annotation(t, Some(&model.modules[m as usize].name)))
  else {
    return;
  };
  let e = a.edit(&(at..at), format!(":{text}"));
  a.push(
    format!("Annotate with `{text}`"),
    CodeActionKind::REFACTOR_REWRITE,
    vec![e],
    None,
  );
}

/// The nodes from the root down to the innermost one containing `span`.
fn path_to<'a>(root: SyntaxNode<'a>, span: &Span) -> Vec<SyntaxNode<'a>> {
  let mut path = vec![root];
  let mut node = root;
  'descend: loop {
    for child in node.child_nodes() {
      let r = child.byte_range();
      if r.start <= span.start && span.end <= r.end && !r.is_empty() {
        path.push(child);
        node = child;
        continue 'descend;
      }
    }
    return path;
  }
}

/// A call to a definition that requires a capability, made outside any
/// `with-capability` of it: wrap the call in one.
fn wrap_capability(a: &mut Actions<'_>, offset: u32) {
  let ws = &*a.s.ws;
  let model = a.model();
  let path = path_to(model.root(), &(offset..offset));
  let Some(app) = path.iter().rev().find(|n| n.kind() == K::App).map(|n| App(*n)) else {
    return;
  };
  let Some(Expr::Var(head)) = app.head() else { return };
  let Some(name) = head.0.tokens().filter(|t| t.kind() == K::Ident).last() else {
    return;
  };
  let Some(Resolved::Def(f, d)) = ws.symbol_at(a.file, name.offset()) else {
    return;
  };
  let callee = ws.def(f, d);
  let span = app.0.byte_range();
  let enclosing = model.def_at(span.start).map(|c| &model.defs[c as usize]);
  for cap in &callee.requires {
    let acquired = model
      .acquired
      .iter()
      .any(|(s, c)| c == cap && s.start <= span.start && span.end <= s.end)
      || enclosing.is_some_and(|c| c.requires.contains(cap) || (c.kind == DefKind::Defcap && c.name == *cap));
    if acquired {
      continue;
    }
    let params: Vec<String> = callee
      .module
      .and_then(|m| ws.model(f).def_in(Some(m), cap))
      .map(|c| ws.def(f, c).params.iter().map(|p| p.name.clone()).collect())
      .unwrap_or_default();
    let applied = if params.is_empty() {
      format!("({cap})")
    } else {
      format!("({cap} {})", params.join(" "))
    };
    let text = format!(
      "(with-capability {applied}\n{}  {})",
      indentation(model, span.start),
      app.0.text()
    );
    let e = a.edit(&span, text);
    a.push(
      format!("Wrap in `(with-capability {applied} ...)`"),
      CodeActionKind::QUICKFIX,
      vec![e],
      None,
    );
  }
}

fn toggle_let(a: &mut Actions<'_>, offset: u32) {
  let model = a.model();
  let path = path_to(model.root(), &(offset..offset));
  let Some(node) = path.iter().rev().find(|n| n.kind() == K::LetExpr) else {
    return;
  };
  let l = LetExpr(*node);
  let Some(keyword) = node.tokens().find(|t| matches!(t.kind(), K::Let | K::LetStar)) else {
    return;
  };
  let span = keyword.offset()..keyword.offset() + to_u32(keyword.text().len());
  let (to, title) = if l.is_sequential() {
    ("let", "Convert to `let`")
  } else {
    ("let*", "Convert to `let*`")
  };
  let e = a.edit(&span, to);
  a.push(title.to_owned(), CodeActionKind::REFACTOR_REWRITE, vec![e], None);
}

/// A name not bound at `offset`, from `base`, `base1`, ...
fn fresh(model: &FileModel, offset: u32, base: &str) -> String {
  let taken = |n: &str| {
    model
      .locals_at(offset)
      .iter()
      .any(|&l| model.locals[l as usize].name == n)
      || model.defs.iter().any(|d| d.name == n)
  };
  let mut name = base.to_owned();
  let mut i = 0u32;
  while taken(&name) {
    i += 1;
    name = format!("{base}{i}");
  }
  name
}

/// The locals `span` refers to that are bound outside it, in order of
/// first use.
fn free_locals(model: &FileModel, span: &Span) -> Vec<u32> {
  let mut out = Vec::new();
  for r in model
    .refs
    .iter()
    .filter(|r| span.start <= r.span.start && r.span.end <= span.end)
  {
    if let Target::Local(l) = r.target
      && !(span.start <= model.locals[l as usize].span.start && model.locals[l as usize].span.end <= span.end)
      && !out.contains(&l)
    {
      out.push(l);
    }
  }
  out
}

fn extract(a: &mut Actions<'_>, range: &Span) {
  let model = a.model();
  let text = model.slice(range);
  let trimmed =
    range.start + to_u32(text.len() - text.trim_start().len())..range.end - to_u32(text.len() - text.trim_end().len());
  if trimmed.is_empty() {
    return;
  }
  let path = path_to(model.root(), &trimmed);
  let Some(&target) = path.last() else { return };
  if target.byte_range() != trimmed || Expr::cast(target).is_none() {
    return;
  }
  let expr = model.slice(&trimmed).to_owned();
  let free = free_locals(model, &trimmed);

  // Into a `let` around the body expression that contains it, unless a
  // local the expression uses is bound in between.
  let body_parent = |n: &SyntaxNode<'_>| {
    matches!(
      n.kind(),
      K::Defun | K::Defcap | K::LambdaExpr | K::LetExpr | K::Step | K::StepWithRollback
    )
  };
  let statement = path
    .windows(2)
    .rev()
    .find(|w| body_parent(&w[0]) && Expr::cast(w[1]).is_some())
    .map(|w| w[1]);
  if let Some(statement) = statement {
    let outer = statement.byte_range();
    let bound_inside = free
      .iter()
      .any(|&l| outer.start <= model.locals[l as usize].span.start && model.locals[l as usize].span.end <= outer.end);
    if !bound_inside {
      let name = fresh(model, trimmed.start, "value");
      let before = &model.text[outer.start as usize..trimmed.start as usize];
      let after = &model.text[trimmed.end as usize..outer.end as usize];
      let indent = indentation(model, outer.start);
      let text = format!("(let (({name} {expr}))\n{indent}  {before}{name}{after})");
      let e = a.edit(&outer, text);
      a.push(
        format!("Extract into `let` as `{name}`"),
        CodeActionKind::REFACTOR_EXTRACT,
        vec![e],
        None,
      );
    }
  }

  // Into a function of the module, taking the locals it uses.
  let Some(def) = model.def_at(trimmed.start) else { return };
  if model.defs[def as usize].module.is_none() {
    return;
  }
  let def_span = model.defs[def as usize].span.clone();
  let name = fresh(model, trimmed.start, "extracted");
  let params: Vec<String> = free
    .iter()
    .map(|&l| {
      let local = &model.locals[l as usize];
      local
        .ty
        .as_ref()
        .map_or_else(|| local.name.clone(), |t| format!("{}:{t}", local.name))
    })
    .collect();
  let args: Vec<&str> = free.iter().map(|&l| model.locals[l as usize].name.as_str()).collect();
  let call = if args.is_empty() {
    format!("({name})")
  } else {
    format!("({name} {})", args.join(" "))
  };
  let indent = indentation(model, def_span.start);
  let defun = format!("(defun {name} ({})\n{indent}  {expr})\n\n{indent}", params.join(" "));
  let edits = vec![a.edit(&(def_span.start..def_span.start), defun), a.edit(&trimmed, call)];
  a.push(
    format!("Extract into function `{name}`"),
    CodeActionKind::REFACTOR_EXTRACT,
    edits,
    None,
  );
}

/// Replaces every use of a `let` binding with its value and removes it.
fn inline_let(a: &mut Actions<'_>, offset: u32) {
  let model = a.model();
  let local = model
    .local_named_at(offset)
    .or_else(|| match model.ref_at(offset)?.target {
      Target::Local(l) => Some(l),
      _ => None,
    });
  let Some(l) = local else { return };
  let local = &model.locals[l as usize];
  let (LocalKind::Let, Some(binder), Some(value)) = (local.kind, &local.binder, &local.value) else {
    return;
  };
  let value_text = model.slice(value).to_owned();
  let uses: Vec<&Span> = model
    .refs
    .iter()
    .filter(|r| r.target == Target::Local(l))
    .map(|r| &r.span)
    .collect();
  let path = path_to(model.root(), binder);
  let Some(form) = path.iter().rev().find(|n| n.kind() == K::LetExpr).map(|n| LetExpr(*n)) else {
    return;
  };
  let binders = form.binders().count();
  let mut edits: Vec<TextEdit> = uses.iter().map(|s| a.edit(s, value_text.clone())).collect();
  if binders > 1 {
    edits.push(a.edit(&with_leading_space(model, binder), ""));
  } else {
    let body: Vec<Expr<'_>> = form.body().collect();
    let [only] = body.as_slice() else { return };
    let inner = only.syntax().byte_range();
    let mut text = model.slice(&inner).to_owned();
    let mut shifted: Vec<&Span> = uses
      .iter()
      .copied()
      .filter(|s| inner.start <= s.start && s.end <= inner.end)
      .collect();
    shifted.sort_by_key(|s| std::cmp::Reverse(s.start));
    for s in shifted {
      let (from, to) = ((s.start - inner.start) as usize, (s.end - inner.start) as usize);
      text.replace_range(from..to, &value_text);
    }
    edits = vec![a.edit(&form.0.byte_range(), text)];
  }
  a.push(
    format!("Inline `{}`", local.name),
    CodeActionKind::REFACTOR_INLINE,
    edits,
    None,
  );
}

fn fix_unclosed_delimiter(a: &mut Actions<'_>, span: &Span, d: &Diagnostic) {
  let model = a.model();
  if let Some((insert_at, closers)) = crate::syntax_diag::missing_delimiter_fix(model, span.start) {
    let e = a.edit(&(insert_at..insert_at), closers.clone());
    a.push(
      format!("Insert missing `{closers}`"),
      CodeActionKind::QUICKFIX,
      vec![e],
      Some(d),
    );
  }
}

fn fix_mismatched_delimiter(a: &mut Actions<'_>, span: &Span, d: &Diagnostic) {
  let model = a.model();
  if let Some(expected) = crate::syntax_diag::expected_closer_at(model, span.start) {
    let found = model.slice(span).to_owned();
    let replace = a.edit(span, expected.to_string());
    a.push(
      format!("Replace `{found}` with `{expected}`"),
      CodeActionKind::QUICKFIX,
      vec![replace],
      Some(d),
    );
    let insert = a.edit(&(span.start..span.start), expected.to_string());
    a.push(
      format!("Insert missing `{expected}`"),
      CodeActionKind::QUICKFIX,
      vec![insert],
      Some(d),
    );
  }
}

fn fix_extra_delimiter(a: &mut Actions<'_>, span: &Span, d: &Diagnostic) {
  let tok = a.model().slice(span).to_owned();
  if matches!(tok.as_str(), ")" | "]" | "}") && d.message.starts_with("Unexpected `") {
    let e = a.edit(span, "");
    a.push(
      format!("Remove extra `{tok}`"),
      CodeActionKind::QUICKFIX,
      vec![e],
      Some(d),
    );
  }
}

fn is_sink_statement_head(name: &str) -> bool {
  matches!(
    name,
    "insert"
      | "write"
      | "update"
      | "emit-event"
      | "yield"
      | "yield-to-chain"
      | "enforce"
      | "enforce-one"
      | "enforce-guard"
      | "enforce-keyset"
      | "enforce-verifier"
      | "create-table"
      | "define-keyset"
      | "define-namespace"
      | "with-capability"
      | "install-capability"
      | "require-capability"
      | "compose-capability"
  )
}

fn is_wrappable_value_expr(model: &FileModel, span: &Span) -> bool {
  if span.is_empty() {
    return false;
  }
  let path = path_to(model.root(), span);
  let Some(&node) = path.last() else {
    return false;
  };
  if node.byte_range() != *span {
    return false;
  }
  let Some(expr) = Expr::cast(node) else {
    return false;
  };
  if let Expr::App(app) = expr
    && let Some(Expr::Var(head)) = app.head()
    && is_sink_statement_head(head.syntax().text())
  {
    return false;
  }
  true
}

fn wrap_zk_disclose(a: &mut Actions<'_>, span: &Span, d: &Diagnostic) {
  let diag_wrappable = d
    .data
    .as_ref()
    .and_then(|v| v.get("zkDiscloseWrappable"))
    .and_then(serde_json::Value::as_bool)
    .unwrap_or(false);
  if !diag_wrappable {
    return;
  }
  let model = a.model();
  if !is_wrappable_value_expr(model, span) {
    return;
  }
  let expr = model.slice(span);
  if expr.is_empty() {
    return;
  }
  let e = a.edit(span, format!("(zk.disclose {expr})"));
  a.push(
    "Wrap in (zk.disclose ...)".to_owned(),
    CodeActionKind::QUICKFIX,
    vec![e],
    Some(d),
  );
}

fn diagnostic_code(d: &Diagnostic) -> Option<&str> {
  match &d.code {
    Some(NumberOrString::String(c)) => Some(c.as_str()),
    _ => None,
  }
}

pub(crate) fn code_actions(s: &Snapshot, p: &CodeActionParams) -> Option<CodeActionResponse> {
  let ws = &*s.ws;
  let file = ws.lookup(&p.text_document.uri)?;
  let model = ws.model(file);
  let mut a = Actions {
    s,
    file,
    uri: ws.file(file).uri.clone(),
    out: Vec::new(),
  };
  let range = model.offset(p.range.start)..model.offset(p.range.end);
  let mut fixed_unbound = false;
  for d in &p.context.diagnostics {
    let span = model.offset(d.range.start)..model.offset(d.range.end);
    match diagnostic_code(d) {
      Some(code::UNBOUND) => {
        fixed_unbound = true;
        unbound(&mut a, &span, Some(d));
      },
      Some(code::NO_SUCH_MEMBER) => {
        if let Some(r) = model
          .refs
          .iter()
          .rev()
          .find(|r| span.start <= r.span.start && r.span.end <= span.end)
          && let Target::Member(m) = &r.target
        {
          no_member(&mut a, &r.span.clone(), &m.clone(), Some(d));
        }
      },
      Some(code::NOT_IMPLEMENTED) => {
        if let Some(m) = model.module_at(span.start) {
          implement_members(&mut a, m, Some(d));
        }
      },
      Some(code::UNCLOSED_DELIMITER) => fix_unclosed_delimiter(&mut a, &span, d),
      Some(code::MISMATCHED_DELIMITER) => fix_mismatched_delimiter(&mut a, &span, d),
      Some(code::SYNTAX) => fix_extra_delimiter(&mut a, &span, d),
      Some(code::UNUSED_LOCAL) => remove_unused(&mut a, &span, d),
      Some(code::UNUSED_IMPORT) => remove_import(&mut a, &span, d),
      Some(code::MISSING_DOCS) => add_doc(&mut a, span.start, Some(d)),
      Some(code::ZK_TAINT_LEAK) => wrap_zk_disclose(&mut a, &span, d),
      _ => {},
    }
  }
  let offset = range.start;
  if !fixed_unbound && let Some(r) = model.ref_at(offset) {
    match &r.target {
      Target::Global { .. } if ws.resolve(file, r).is_none() => unbound(&mut a, &r.span.clone(), None),
      Target::Member(m) if ws.resolve(file, r).is_none() => no_member(&mut a, &r.span.clone(), &m.clone(), None),
      _ => {},
    }
  }
  if let Some(m) = model.module_at(offset)
    && (model.module_named_at(offset).is_some()
      || model.modules[m as usize]
        .implements
        .iter()
        .any(|(_, s)| s.start <= offset && offset <= s.end))
  {
    implement_members(&mut a, m, None);
  }
  if !p
    .context
    .diagnostics
    .iter()
    .any(|d| diagnostic_code(d) == Some(code::MISSING_DOCS))
  {
    add_doc(&mut a, offset, None);
  }
  add_annotation(&mut a, offset);
  wrap_capability(&mut a, offset);
  toggle_let(&mut a, offset);
  inline_let(&mut a, offset);
  if !range.is_empty() {
    extract(&mut a, &range);
  }
  organize_imports(&mut a);
  fix_all(&mut a);
  if let Some(only) = &p.context.only {
    a.out.retain(|action| match action {
      CodeActionOrCommand::CodeAction(c) => c
        .kind
        .as_ref()
        .is_some_and(|k| only.iter().any(|o| k.as_str().starts_with(o.as_str()))),
      CodeActionOrCommand::Command(_) => false,
    });
  }
  Some(a.out)
}

/// `source.organizeImports`: drops unused `(use ...)` forms and sorts the
/// remaining ones alphabetically within each owner scope.
fn organize_imports(a: &mut Actions<'_>) {
  let ws = &*a.s.ws;
  let model = ws.model(a.file);
  if model.uses.is_empty() {
    return;
  }
  let unused_starts: std::collections::BTreeSet<u32> = crate::lints::lints(ws, a.file, a.s.config.lints)
    .into_iter()
    .filter(|d| diagnostic_code(d) == Some(code::UNUSED_IMPORT))
    .map(|d| model.offset(d.range.start))
    .collect();

  // Group `(use ...)` declarations by owner (`None` for top-level, `Some(m)` for module).
  let mut by_owner: std::collections::BTreeMap<Option<u32>, Vec<&crate::model::UseDecl>> =
    std::collections::BTreeMap::new();
  for u in &model.uses {
    by_owner.entry(u.owner).or_default().push(u);
  }

  let mut edits: Vec<TextEdit> = Vec::new();
  for uses in by_owner.values() {
    let mut kept: Vec<(String, String)> = Vec::new();
    let mut removed_any = false;
    for u in uses {
      if unused_starts.contains(&u.span.start) {
        removed_any = true;
        continue;
      }
      let text = model.slice(&u.span).to_owned();
      let key = u.module.to_string();
      if kept.iter().any(|(_, t)| *t == text) {
        removed_any = true;
      } else {
        kept.push((key, text));
      }
    }
    let already_sorted = kept.windows(2).all(|w| w[0].0 <= w[1].0);
    if !removed_any && already_sorted {
      continue;
    }
    kept.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    // Only rewrite contiguous runs of `use` forms safely (no non-trivia between them).
    let first = uses[0].span.start;
    let last = uses[uses.len() - 1].span.end;
    let contiguous = uses.windows(2).all(|w| {
      model
        .text
        .get(w[0].span.end as usize..w[1].span.start as usize)
        .is_some_and(|gap| gap.trim().is_empty())
    });
    if !contiguous {
      continue;
    }
    let indent = indent_before(&model.text, first);
    let replacement = kept
      .into_iter()
      .enumerate()
      .map(|(i, (_, text))| if i == 0 { text } else { format!("{indent}{text}") })
      .collect::<Vec<_>>()
      .join("\n");
    let span = if replacement.is_empty() {
      with_leading_space(model, &(first..last))
    } else {
      first..last
    };
    edits.push(TextEdit {
      range: model.range(&span),
      new_text: replacement,
    });
  }
  if !edits.is_empty() {
    a.push(
      "Organize imports".to_owned(),
      CodeActionKind::SOURCE_ORGANIZE_IMPORTS,
      edits,
      None,
    );
  }
}

/// `source.fixAll`: combines safe non-overlapping unused-import removals.
fn fix_all(a: &mut Actions<'_>) {
  let ws = &*a.s.ws;
  let model = ws.model(a.file);
  let mut edits: Vec<(u32, TextEdit)> = Vec::new();
  for d in crate::lints::lints(ws, a.file, a.s.config.lints) {
    if diagnostic_code(&d) != Some(code::UNUSED_IMPORT) {
      continue;
    }
    let start = model.offset(d.range.start);
    if let Some(u) = model.uses.iter().find(|u| u.span.start == start) {
      let span = with_leading_space(model, &u.span);
      edits.push((
        span.start,
        TextEdit {
          range: model.range(&span),
          new_text: String::new(),
        },
      ));
    }
  }
  if edits.is_empty() {
    return;
  }
  edits.sort_by_key(|(s, _)| *s);
  edits.dedup_by_key(|(s, _)| *s);
  let text_edits = edits.into_iter().map(|(_, e)| e).collect();
  a.push(
    "Fix all safe Pact issues".to_owned(),
    CodeActionKind::SOURCE_FIX_ALL,
    text_edits,
    None,
  );
}

fn indent_before(text: &str, offset: u32) -> &str {
  let bytes = text.as_bytes();
  let mut line_start = offset as usize;
  while line_start > 0 && bytes[line_start - 1] != b'\n' {
    line_start -= 1;
  }
  let prefix = &text[line_start..offset as usize];
  if prefix.chars().all(|c| c == ' ' || c == '\t') {
    prefix
  } else {
    ""
  }
}

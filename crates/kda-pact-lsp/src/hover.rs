//! Hover: a native's reference documentation; a definition's head, its
//! type as the checker inferred it, its docstring, a constant's value, a
//! table's schema, a capability's metadata; a module's governance and
//! interfaces; a local's annotation; and where each is defined.

use std::fmt::Write as _;

use kda_pact_typecheck::{Member, MemberKind};
use kda_pact_value::Type;
use lsp_types::{Hover, HoverContents, HoverParams, MarkupContent, MarkupKind};

use crate::docs;
use crate::model::{Def, DefKind, LocalKind, Typed};
use crate::server::{Snapshot, locate};
use crate::workspace::{FileId, Resolved, Workspace};

fn typed(t: &Typed) -> String {
  match &t.ty {
    Some(ty) => format!("{}:{ty}", t.name),
    None => t.name.clone(),
  }
}

/// The definition's head as written, without its body.
pub(crate) fn signature(def: &Def) -> String {
  let mut out = format!("({} {}", def.kind.keyword(), def.name);
  match def.kind {
    DefKind::Defun | DefKind::Defcap | DefKind::Defpact => {
      if let Some(ty) = &def.ty {
        let _ = write!(out, ":{ty}");
      }
      let params: Vec<String> = def.params.iter().map(typed).collect();
      let _ = write!(out, " ({})", params.join(" "));
      if let Some(meta) = &def.meta {
        let _ = write!(out, " {meta}");
      }
    },
    DefKind::Defconst => {
      if let Some(ty) = &def.ty {
        let _ = write!(out, ":{ty}");
      }
    },
    DefKind::Defschema => {
      for f in &def.params {
        let _ = write!(out, "\n  {}", typed(f));
      }
    },
    DefKind::Deftable => {
      if let Some(ty) = &def.ty {
        let _ = write!(out, ":{{{ty}}}");
      }
    },
  }
  out.push(')');
  out
}

fn code(text: &str) -> String {
  format!("```pact\n{text}\n```")
}

/// What the checker knows of a definition, if its module checked.
pub(crate) fn inferred(s: &Snapshot, file: FileId, def: u32) -> Option<Member> {
  let ws = &s.ws;
  let d = ws.def(file, def);
  let module = ws.module_decl(file, d.module?);
  let entry = s.analyses.get(ws, file);
  let analyzed = entry.module(&module.name)?;
  analyzed.interface.member(&d.name).cloned()
}

/// The types inference fixed for a member's parameters that declare none.
pub(crate) fn inferred_params(member: &Member) -> Vec<Option<Type>> {
  member
    .callable()
    .map(|c| c.params.iter().map(|p| p.ty.inferred.clone()).collect())
    .unwrap_or_default()
}

/// The type inference fixed for a member's result (a constant's own type)
/// where it declares none.
pub(crate) fn inferred_result(member: &Member) -> Option<Type> {
  match &member.kind {
    MemberKind::Constant { ty, .. } => ty.inferred.clone(),
    _ => member.callable()?.result.inferred.clone(),
  }
}

/// A member's type as declared and inferred: `string -> decimal -> string`,
/// `() -> integer` for no parameters, a constant's or table's own type, `*`
/// where neither fixes one. `None` for a schema, which has no type of its own.
#[must_use]
pub fn member_type(member: &Member) -> Option<String> {
  let show = |t: &kda_pact_typecheck::Typed| t.get().map_or_else(|| "*".to_owned(), ToString::to_string);
  let callable = |c: &kda_pact_typecheck::Callable, result: String| {
    let params = if c.params.is_empty() {
      "()".to_owned()
    } else {
      c.params.iter().map(|p| show(&p.ty)).collect::<Vec<_>>().join(" -> ")
    };
    format!("{params} -> {result}")
  };
  match &member.kind {
    MemberKind::Function(c) | MemberKind::Pact { callable: c, .. } => Some(callable(c, show(&c.result))),
    // What acquiring one gives is a capability, whatever its body returns.
    MemberKind::Capability { callable: c, .. } => Some(callable(c, "capability".to_owned())),
    MemberKind::Constant { ty, .. } => Some(show(ty)),
    MemberKind::Table(schema) => Some(format!("table{{{}}}", schema.name.name)),
    MemberKind::Schema(_) => None,
  }
}

/// A markdown link to where `span` of `file` is.
pub(crate) fn link(ws: &Workspace, file: FileId, span: &crate::model::Span) -> String {
  let f = ws.file(file);
  let at = f.model.range(span).start;
  let name = f
    .path
    .as_ref()
    .and_then(|p| p.file_name())
    // A document with no path (a module's code read back from a chain) is
    // named by the last part of its URI.
    .map_or_else(
      || f.uri.as_str().rsplit('/').next().unwrap_or_default().to_owned(),
      |n| n.to_string_lossy().into_owned(),
    );
  format!("[{name}:{}]({}#L{})", at.line + 1, f.uri.as_str(), at.line + 1)
}

fn describe_def(s: &Snapshot, f: FileId, d: u32) -> String {
  let ws = &s.ws;
  let def = ws.def(f, d);
  let model = ws.model(f);
  let mut out = code(&signature(def));
  if let Some(ty) = inferred(s, f, d).as_ref().and_then(member_type) {
    let _ = write!(out, "\n\n`{ty}`");
  }
  if def.kind == DefKind::Deftable
    && let Some(schema) = &def.ty
    && let Some(Resolved::Def(sf, sd)) = ws.lookup_name(f, def.span.start, schema)
  {
    let _ = write!(out, "\n\n{}", code(&signature(ws.def(sf, sd))));
  }
  if def.kind == DefKind::Defconst
    && let Some(value) = &def.value
  {
    let _ = write!(out, "\n\nvalue: `{}`", model.slice(value));
  }
  if let Some(meta) = &def.meta {
    let what = if meta.starts_with("@event") {
      "an event: acquiring it emits it".to_owned()
    } else if meta.split_whitespace().count() > 1 {
      "managed: installed with a resource its manager function debits".to_owned()
    } else {
      "managed: acquired at most once per installation".to_owned()
    };
    let _ = write!(out, "\n\n{what}");
  }
  if !def.requires.is_empty() {
    let _ = write!(out, "\n\nrequires `{}`", def.requires.join("`, `"));
  }
  if let Some(m) = def.module {
    let _ = write!(out, "\n\nin `{}`", ws.module_decl(f, m).name);
  }
  if let Some(docs) = &def.docs {
    let _ = write!(out, "\n\n{docs}");
  }
  let _ = write!(out, "\n\n{}", link(ws, f, &def.name_span));
  out
}

pub(crate) fn describe(s: &Snapshot, symbol: Resolved, name: &str) -> Option<String> {
  let ws = &s.ws;
  Some(match symbol {
    Resolved::Native => docs::markdown(name)?.to_owned(),
    Resolved::Def(f, d) => describe_def(s, f, d),
    Resolved::Local(f, l) => {
      let local = ws.local(f, l);
      let mut out = code(&match &local.ty {
        Some(ty) => format!("{}:{ty}", local.name),
        None => local.name.clone(),
      });
      let what = match local.kind {
        LocalKind::Param => match local.def {
          Some(d) => format!("parameter of `{}`", ws.def(f, d).name),
          None => "parameter".to_owned(),
        },
        LocalKind::Let => "let binding".to_owned(),
        LocalKind::Lambda => "lambda parameter".to_owned(),
        LocalKind::Bind => "bound from an object field".to_owned(),
      };
      let _ = write!(out, "\n\n{what}");
      out
    },
    Resolved::Module(f, m) => {
      let decl = ws.module_decl(f, m);
      let model = ws.model(f);
      let head = if decl.interface {
        format!("(interface {})", decl.name)
      } else {
        match &decl.governance {
          Some(g) => format!("(module {} {g})", decl.name),
          None => format!("(module {})", decl.name),
        }
      };
      let mut out = code(&head);
      if let Some(g) = &decl.governance {
        if g.starts_with('"') {
          let _ = write!(out, "\n\ngoverned by the keyset {g}");
        } else {
          let _ = write!(out, "\n\ngoverned by the capability `{g}`");
        }
      }
      if !decl.implements.is_empty() {
        let names: Vec<String> = decl.implements.iter().map(|(n, _)| format!("`{n}`")).collect();
        let _ = write!(out, "\n\nimplements {}", names.join(", "));
      }
      let count = |k: DefKind| decl.defs.clone().filter(|&d| model.defs[d as usize].kind == k).count();
      let parts: Vec<String> = [
        (DefKind::Defun, "functions"),
        (DefKind::Defcap, "capabilities"),
        (DefKind::Defpact, "defpacts"),
        (DefKind::Defschema, "schemas"),
        (DefKind::Deftable, "tables"),
        (DefKind::Defconst, "constants"),
      ]
      .into_iter()
      .filter_map(|(k, what)| {
        let n = count(k);
        (n > 0).then(|| format!("{n} {what}"))
      })
      .collect();
      if !parts.is_empty() {
        let _ = write!(out, "\n\n{}", parts.join(", "));
      }
      if let Some(docs) = &decl.docs {
        let _ = write!(out, "\n\n{docs}");
      }
      let _ = write!(out, "\n\n{}", link(ws, f, &decl.name_span));
      out
    },
    Resolved::Keyset(f, k) => {
      let name = &ws.model(f).keysets[k as usize].name;
      let mut out = code(&format!("keyset \"{name}\""));
      if let Some((df, dk)) = ws.keyset_refs(name).into_iter().next()
        && ws.model(df).keysets[dk as usize].define
      {
        let _ = write!(
          out,
          "\n\ndefined by `define-keyset` at {}",
          link(ws, df, &ws.model(df).keysets[dk as usize].span)
        );
      }
      out
    },
    Resolved::TypeName => code(&format!("type {name}")),
    Resolved::Namespace => code(&format!("namespace {name}")),
  })
}

pub(crate) fn hover(s: &Snapshot, p: &HoverParams) -> Option<Hover> {
  let ws = &s.ws;
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  let model = ws.model(file);
  let token = model.token_at(offset)?;
  let symbol = ws.symbol_at(file, offset)?;
  let span = match symbol {
    Resolved::Keyset(f, k) if f == file => model.keysets[k as usize].span.clone(),
    _ => token.offset()..token.offset() + crate::lines::to_u32(token.text().len()),
  };
  describe(s, symbol, token.text()).map(|value| Hover {
    contents: HoverContents::Markup(MarkupContent {
      kind: MarkupKind::Markdown,
      value,
    }),
    range: Some(model.range(&span)),
  })
}

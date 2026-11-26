//! Hover: a native's reference documentation, a definition's signature and
//! docstring, a local's annotation.

use std::fmt::Write as _;

use lsp_types::{Hover, HoverContents, HoverParams, MarkupContent, MarkupKind};

use crate::docs;
use crate::model::{Def, DefKind, LocalKind, Typed};
use crate::server::locate;
use crate::workspace::{Resolved, Workspace};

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

pub(crate) fn describe(ws: &Workspace, symbol: Resolved, name: &str) -> Option<String> {
  Some(match symbol {
    Resolved::Native => docs::markdown(name)?.to_owned(),
    Resolved::Def(f, d) => {
      let def = ws.def(f, d);
      let mut out = code(&signature(def));
      if let Some(m) = def.module {
        let _ = write!(out, "\n\nin `{}`", ws.module_decl(f, m).name);
      }
      if let Some(docs) = &def.docs {
        let _ = write!(out, "\n\n{docs}");
      }
      out
    },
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
      let head = if decl.interface {
        format!("(interface {})", decl.name)
      } else {
        match &decl.governance {
          Some(g) => format!("(module {} {g})", decl.name),
          None => format!("(module {})", decl.name),
        }
      };
      let mut out = code(&head);
      if let Some(docs) = &decl.docs {
        let _ = write!(out, "\n\n{docs}");
      }
      out
    },
    Resolved::TypeName => code(&format!("type {name}")),
    Resolved::Namespace => code(&format!("namespace {name}")),
  })
}

pub(crate) fn hover(ws: &Workspace, p: &HoverParams) -> Option<Hover> {
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  let model = ws.model(file);
  let token = model.token_at(offset)?;
  let symbol = ws.symbol_at(file, offset)?;
  let span = token.offset()..token.offset() + crate::lines::to_u32(token.text().len());
  describe(ws, symbol, token.text()).map(|value| Hover {
    contents: HoverContents::Markup(MarkupContent {
      kind: MarkupKind::Markdown,
      value,
    }),
    range: Some(model.range(&span)),
  })
}

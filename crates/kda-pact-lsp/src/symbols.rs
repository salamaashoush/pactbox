//! Document and workspace symbols: modules, interfaces and their members.

use lsp_types::{
  DocumentSymbol, DocumentSymbolParams, DocumentSymbolResponse, Location, OneOf, SymbolKind, WorkspaceSymbol,
  WorkspaceSymbolParams, WorkspaceSymbolResponse,
};

use crate::hover::signature;
use crate::model::{Def, DefKind, FileModel};
use crate::workspace::Workspace;

pub(crate) fn kind(def: DefKind) -> SymbolKind {
  match def {
    DefKind::Defun => SymbolKind::FUNCTION,
    DefKind::Defcap => SymbolKind::EVENT,
    DefKind::Defconst => SymbolKind::CONSTANT,
    DefKind::Defschema => SymbolKind::STRUCT,
    DefKind::Deftable => SymbolKind::OBJECT,
    DefKind::Defpact => SymbolKind::METHOD,
  }
}

#[expect(
  deprecated,
  reason = "`DocumentSymbol` has no `Default`, so its deprecated field must be named to be left unset"
)]
fn symbol(
  name: String,
  detail: Option<String>,
  kind: SymbolKind,
  range: lsp_types::Range,
  selection_range: lsp_types::Range,
  children: Option<Vec<DocumentSymbol>>,
) -> DocumentSymbol {
  DocumentSymbol {
    name,
    detail,
    kind,
    tags: None,
    deprecated: None,
    range,
    selection_range,
    children,
  }
}

fn def_symbol(model: &FileModel, def: &Def) -> DocumentSymbol {
  let children = (def.kind == DefKind::Defschema).then(|| {
    def
      .params
      .iter()
      .map(|f| {
        let range = model.range(&f.span);
        symbol(f.name.clone(), f.ty.clone(), SymbolKind::FIELD, range, range, None)
      })
      .collect()
  });
  let detail = signature(def);
  let detail = detail.lines().next().map(str::to_owned);
  symbol(
    def.name.clone(),
    detail,
    kind(def.kind),
    model.range(&def.span),
    model.range(&def.name_span),
    children,
  )
}

pub(crate) fn document(ws: &Workspace, p: &DocumentSymbolParams) -> Option<DocumentSymbolResponse> {
  let file = ws.lookup(&p.text_document.uri)?;
  let model = ws.model(file);
  let mut out: Vec<(u32, DocumentSymbol)> = model
    .modules
    .iter()
    .map(|m| {
      let children = m
        .defs
        .clone()
        .map(|d| def_symbol(model, &model.defs[d as usize]))
        .collect();
      let kind = if m.interface {
        SymbolKind::INTERFACE
      } else {
        SymbolKind::MODULE
      };
      let s = symbol(
        m.name.to_string(),
        m.governance.clone(),
        kind,
        model.range(&m.span),
        model.range(&m.name_span),
        Some(children),
      );
      (m.span.start, s)
    })
    .collect();
  out.extend(
    model
      .defs
      .iter()
      .filter(|d| d.module.is_none())
      .map(|d| (d.span.start, def_symbol(model, d))),
  );
  out.sort_by_key(|(start, _)| *start);
  Some(DocumentSymbolResponse::Nested(
    out.into_iter().map(|(_, s)| s).collect(),
  ))
}

/// Whether the characters of `query` occur in `name` in order, ignoring
/// case, as editors filter symbol lists.
fn matches(name: &str, query: &str) -> bool {
  let mut name = name.chars().flat_map(char::to_lowercase);
  query.chars().flat_map(char::to_lowercase).all(|q| name.any(|c| c == q))
}

pub(crate) fn workspace(ws: &Workspace, p: &WorkspaceSymbolParams) -> WorkspaceSymbolResponse {
  let mut out = Vec::new();
  for (id, file) in ws.files() {
    let model = &file.model;
    let location = |span| Location {
      uri: file.uri.clone(),
      range: model.range(span),
    };
    for m in &model.modules {
      if matches(&m.name.name, &p.query) {
        out.push(WorkspaceSymbol {
          name: m.name.to_string(),
          kind: if m.interface {
            SymbolKind::INTERFACE
          } else {
            SymbolKind::MODULE
          },
          tags: None,
          container_name: None,
          location: OneOf::Left(location(&m.name_span)),
          data: None,
        });
      }
    }
    for d in &model.defs {
      if matches(&d.name, &p.query) {
        out.push(WorkspaceSymbol {
          name: d.name.clone(),
          kind: kind(d.kind),
          tags: None,
          container_name: d.module.map(|m| ws.module_decl(id, m).name.to_string()),
          location: OneOf::Left(location(&d.name_span)),
          data: None,
        });
      }
    }
  }
  WorkspaceSymbolResponse::Nested(out)
}

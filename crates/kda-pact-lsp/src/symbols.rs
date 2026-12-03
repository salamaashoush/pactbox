//! Document and workspace symbols: modules, interfaces and their members.

use lsp_types::{
  DocumentSymbol, DocumentSymbolParams, DocumentSymbolResponse, Location, OneOf, SymbolKind, WorkspaceSymbol,
  WorkspaceSymbolParams, WorkspaceSymbolResponse,
};

use crate::hover::signature;
use crate::model::{Def, DefKind, FileModel};
use crate::server::Snapshot;
use crate::workspace::Workspace;

pub(crate) fn kind(def: DefKind) -> SymbolKind {
  match def {
    DefKind::Defun | DefKind::Defcircuit => SymbolKind::FUNCTION,
    DefKind::Defcap => SymbolKind::EVENT,
    DefKind::Defconst => SymbolKind::CONSTANT,
    DefKind::Defschema => SymbolKind::STRUCT,
    DefKind::Deftable | DefKind::Defledger => SymbolKind::OBJECT,
    DefKind::Defpact => SymbolKind::METHOD,
    DefKind::Definit => SymbolKind::CONSTRUCTOR,
    DefKind::Defenum => SymbolKind::ENUM,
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
  let children = if def.kind == DefKind::Defschema {
    Some(
      def
        .params
        .iter()
        .map(|f| {
          let range = model.range(&f.span);
          symbol(f.name.clone(), f.ty.clone(), SymbolKind::FIELD, range, range, None)
        })
        .collect(),
    )
  } else if def.kind == DefKind::Defenum {
    Some(
      def
        .params
        .iter()
        .map(|v| {
          let range = model.range(&v.span);
          symbol(v.name.clone(), None, SymbolKind::ENUM_MEMBER, range, range, None)
        })
        .collect(),
    )
  } else if def.kind == DefKind::Defpact && !def.steps.is_empty() {
    Some(
      def
        .steps
        .iter()
        .enumerate()
        .map(|(idx, (step_span, rollback))| {
          let range = model.range(step_span);
          symbol(
            format!("step {idx}"),
            rollback.then(|| "with rollback".to_owned()),
            SymbolKind::ENUM_MEMBER,
            range,
            range,
            None,
          )
        })
        .collect(),
    )
  } else {
    None
  };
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
  if model.script {
    out.extend(repl_unit_symbols(ws, file));
  }
  out.sort_by_key(|(start, _)| *start);
  Some(DocumentSymbolResponse::Nested(
    out.into_iter().map(|(_, s)| s).collect(),
  ))
}

fn repl_unit_symbols(ws: &Workspace, file: crate::workspace::FileId) -> Vec<(u32, DocumentSymbol)> {
  let f = ws.file(file);
  let model = &f.model;
  let units = kda_pact_repl::select::list_tests(&f.name(), &model.text);
  let mut out = Vec::new();
  for unit in units {
    let range = model.range(&unit.bytes);
    let kind = match unit.kind {
      kda_pact_repl::select::UnitKind::Transaction => SymbolKind::NAMESPACE,
      _ => SymbolKind::FUNCTION,
    };
    let label = unit.path.clone().unwrap_or_else(|| unit.kind.as_str().to_owned());
    out.push((unit.bytes.start, symbol(label, None, kind, range, range, None)));
  }
  out
}

/// How well `name` matches `query` as editors filter symbol lists: the
/// query's characters in order, ignoring case, scored higher where they
/// run together and start words (after `-`, `.`, `_` or a case change);
/// `None` when they do not all occur.
pub(crate) fn fuzzy(name: &str, query: &str) -> Option<u32> {
  let name: Vec<char> = name.chars().collect();
  let mut score = 0u32;
  let mut at = 0usize;
  let mut previous: Option<usize> = None;
  for q in query.chars().flat_map(char::to_lowercase) {
    let found = (at..name.len()).find(|&i| name[i].to_lowercase().eq(std::iter::once(q)))?;
    let boundary = found == 0
      || matches!(name[found - 1], '-' | '.' | '_')
      || (name[found].is_uppercase() && name[found - 1].is_lowercase());
    score += 1;
    if boundary {
      score += 8;
    }
    if previous.is_some_and(|p| p + 1 == found) {
      score += 4;
    }
    if found == 0 {
      score += 8;
    }
    previous = Some(found);
    at = found + 1;
  }
  if query.chars().count() == name.len() {
    score += 16;
  }
  Some(score)
}

/// The most results a workspace query returns; the client filters as the
/// user types, so the best matches are the ones that matter.
const LIMIT: usize = 512;

pub(crate) fn workspace(s: &Snapshot, p: &WorkspaceSymbolParams) -> WorkspaceSymbolResponse {
  let ws = &s.ws;
  let mut found: Vec<(u32, WorkspaceSymbol)> = Vec::new();
  for (id, file) in ws.files() {
    if s.cancelled() {
      break;
    }
    let model = &file.model;
    let location = |span| Location {
      uri: file.uri.clone(),
      range: model.range(span),
    };
    for m in &model.modules {
      if let Some(score) = fuzzy(&m.name.name, &p.query) {
        found.push((
          score,
          WorkspaceSymbol {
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
          },
        ));
      }
    }
    for d in &model.defs {
      if let Some(score) = fuzzy(&d.name, &p.query) {
        found.push((
          score,
          WorkspaceSymbol {
            name: d.name.clone(),
            kind: kind(d.kind),
            tags: None,
            container_name: d.module.map(|m| ws.module_decl(id, m).name.to_string()),
            location: OneOf::Left(location(&d.name_span)),
            data: None,
          },
        ));
      }
    }
  }
  found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
  found.truncate(LIMIT);
  WorkspaceSymbolResponse::Nested(found.into_iter().map(|(_, s)| s).collect())
}

#[cfg(test)]
mod tests {
  use super::fuzzy;

  #[test]
  fn fuzzy_prefers_word_starts_and_runs() {
    assert!(fuzzy("get-balance", "getbal").is_some());
    assert!(fuzzy("get-balance", "xyz").is_none());
    assert!(fuzzy("transfer", "tr") > fuzzy("create-transfer", "tr"));
    assert!(fuzzy("get-balance", "gb") > fuzzy("debug", "gb"));
    assert!(fuzzy("coin", "coin") > fuzzy("coins", "coin"));
  }
}

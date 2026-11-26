//! Go to definition, type definition and implementation, find references,
//! highlights and document links.

use lsp_types::{
  DocumentHighlight, DocumentHighlightKind, DocumentHighlightParams, DocumentLink, DocumentLinkParams,
  GotoDefinitionParams, GotoDefinitionResponse, Location, ReferenceParams,
};

use crate::model::{DefKind, ModName, Span};
use crate::server::locate;
use crate::workspace::{FileId, Resolved, Workspace, path_to_uri};

pub(crate) fn location(ws: &Workspace, file: FileId, span: &Span) -> Location {
  Location {
    uri: ws.file(file).uri.clone(),
    range: ws.model(file).range(span),
  }
}

/// Where a symbol is declared.
pub(crate) fn declaration(ws: &Workspace, symbol: Resolved) -> Option<(FileId, Span)> {
  match symbol {
    Resolved::Local(f, l) => Some((f, ws.local(f, l).span.clone())),
    Resolved::Def(f, d) => Some((f, ws.def(f, d).name_span.clone())),
    Resolved::Module(f, m) => Some((f, ws.module_decl(f, m).name_span.clone())),
    Resolved::Keyset(f, k) => {
      let name = &ws.model(f).keysets[k as usize].name;
      let (df, dk) = ws.keyset_refs(name).into_iter().next()?;
      let k = &ws.model(df).keysets[dk as usize];
      k.define.then(|| (df, k.span.clone()))
    },
    Resolved::Native | Resolved::TypeName | Resolved::Namespace => None,
  }
}

/// The path a `load` in `file` reads.
pub(crate) fn load_target(ws: &Workspace, file: FileId, path: &str) -> std::path::PathBuf {
  kda_pact_repl::setup::load_target(&ws.file(file).name(), path)
}

pub(crate) fn definition(ws: &Workspace, p: &GotoDefinitionParams) -> Option<GotoDefinitionResponse> {
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  let model = ws.model(file);
  if let Some((_, path)) = model.loads.iter().find(|(s, _)| s.start <= offset && offset < s.end) {
    let target = load_target(ws, file, path);
    // A file the client has open counts though nothing is on disk: a browser
    // workspace has no disk at all.
    let exists = ws.lookup_path(&target).is_some() || target.is_file();
    return path_to_uri(&target).filter(|_| exists).map(|uri| {
      GotoDefinitionResponse::Scalar(Location {
        uri,
        range: lsp_types::Range::default(),
      })
    });
  }

  ws.symbol_at(file, offset)
    .and_then(|s| declaration(ws, s))
    .map(|(f, span)| GotoDefinitionResponse::Scalar(location(ws, f, &span)))
}

pub(crate) fn references(ws: &Workspace, p: &ReferenceParams) -> Option<Vec<Location>> {
  let (file, offset) = locate(ws, &p.text_document_position)?;
  let symbol = ws.symbol_at(file, offset)?;
  let refs = ws.references(symbol, p.context.include_declaration);
  Some(refs.iter().map(|(f, s)| location(ws, *f, s)).collect())
}

pub(crate) fn highlight(ws: &Workspace, p: &DocumentHighlightParams) -> Option<Vec<DocumentHighlight>> {
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  let symbol = ws.symbol_at(file, offset)?;
  let declared = declaration(ws, symbol);
  let model = ws.model(file);
  let highlights = ws
    .references(symbol, true)
    .into_iter()
    .filter(|(f, _)| *f == file)
    .map(|(f, span)| DocumentHighlight {
      range: model.range(&span),
      kind: Some(if declared.as_ref() == Some(&(f, span)) {
        DocumentHighlightKind::WRITE
      } else {
        DocumentHighlightKind::READ
      }),
    })
    .collect();
  Some(highlights)
}

/// The schema a type names: `object{s}`, `table{s}`, `[object{s}]`, or a
/// table's `{s}`, resolved from where the type is written.
fn schema_of(ws: &Workspace, file: FileId, at: u32, ty: &str) -> Option<(FileId, u32)> {
  let inner = ty.split_once('{')?.1.split_once('}')?.0.trim();
  let name = match inner.rsplit_once('.') {
    Some((module, member)) => {
      let module = match module.split_once('.') {
        Some((ns, m)) => ModName {
          namespace: Some(ns.to_owned()),
          name: m.to_owned(),
        },
        None => ModName {
          namespace: None,
          name: module.to_owned(),
        },
      };
      return match ws.member(file, &module, member)? {
        Resolved::Def(f, d) => Some((f, d)),
        _ => None,
      };
    },
    None => inner,
  };
  match ws.lookup_name(file, at, name)? {
    Resolved::Def(f, d) if ws.def(f, d).kind == DefKind::Defschema => Some((f, d)),
    _ => None,
  }
}

/// The schema of the symbol at the cursor: of a local's or definition's
/// object or table type, of a table.
pub(crate) fn type_definition(ws: &Workspace, p: &GotoDefinitionParams) -> Option<GotoDefinitionResponse> {
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  let (f, d) = match ws.symbol_at(file, offset)? {
    Resolved::Local(f, l) => {
      let local = ws.local(f, l);
      schema_of(ws, f, local.span.start, local.ty.as_deref()?)?
    },
    Resolved::Def(f, d) => {
      let def = ws.def(f, d);
      match def.kind {
        DefKind::Defschema => (f, d),
        DefKind::Deftable => schema_of(ws, f, def.span.start, &format!("{{{}}}", def.ty.as_deref()?))?,
        _ => schema_of(ws, f, def.span.start, def.ty.as_deref()?)?,
      }
    },
    _ => return None,
  };
  Some(GotoDefinitionResponse::Scalar(location(ws, f, &ws.def(f, d).name_span)))
}

/// The modules implementing the interface `(file, module)`.
pub(crate) fn implementations(ws: &Workspace, file: FileId, module: u32) -> Vec<(FileId, u32)> {
  let name = &ws.module_decl(file, module).name.name;
  let mut out = Vec::new();
  for (f, model) in ws.mentioning(name).map(|f| (f, ws.model(f))) {
    for (i, m) in model.modules.iter().enumerate() {
      if m
        .implements
        .iter()
        .any(|(iface, _)| ws.find_module(f, iface) == Some((file, module)))
      {
        out.push((f, crate::lines::to_u32(i)));
      }
    }
  }
  out
}

/// The interfaces `(file, module)` implements.
pub(crate) fn interfaces(ws: &Workspace, file: FileId, module: u32) -> Vec<(FileId, u32)> {
  ws.module_decl(file, module)
    .implements
    .iter()
    .filter_map(|(iface, _)| ws.find_module(file, iface))
    .collect()
}

/// From an interface, the modules implementing it; from an interface
/// member, its implementations; from a module, the interfaces it
/// implements.
pub(crate) fn implementation(ws: &Workspace, p: &GotoDefinitionParams) -> Option<GotoDefinitionResponse> {
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  let found: Vec<Location> = match ws.symbol_at(file, offset)? {
    Resolved::Module(f, m) if ws.module_decl(f, m).interface => implementations(ws, f, m)
      .into_iter()
      .map(|(f, m)| location(ws, f, &ws.module_decl(f, m).name_span))
      .collect(),
    Resolved::Module(f, m) => interfaces(ws, f, m)
      .into_iter()
      .map(|(f, m)| location(ws, f, &ws.module_decl(f, m).name_span))
      .collect(),
    Resolved::Def(f, d) => {
      let def = ws.def(f, d);
      let m = def.module?;
      if !ws.module_decl(f, m).interface {
        return None;
      }
      implementations(ws, f, m)
        .into_iter()
        .filter_map(|(mf, mi)| {
          let d = ws.model(mf).def_in(Some(mi), &def.name)?;
          Some(location(ws, mf, &ws.def(mf, d).name_span))
        })
        .collect()
    },
    _ => return None,
  };
  Some(GotoDefinitionResponse::Array(found))
}

/// The files `load`s read, as links.
pub(crate) fn links(ws: &Workspace, p: &DocumentLinkParams) -> Option<Vec<DocumentLink>> {
  let file = ws.lookup(&p.text_document.uri)?;
  let model = ws.model(file);
  Some(
    model
      .loads
      .iter()
      .filter_map(|(span, path)| {
        let target = load_target(ws, file, path);
        let uri = path_to_uri(&target)?;
        Some(DocumentLink {
          range: model.range(&(span.start + 1..span.end.saturating_sub(1).max(span.start + 1))),
          target: Some(uri),
          tooltip: Some(target.display().to_string()),
          data: None,
        })
      })
      .collect(),
  )
}

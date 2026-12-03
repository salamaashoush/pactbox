//! Go to definition, type definition and implementation, find references,
//! highlights and document links.

use lsp_types::{
  DocumentHighlight, DocumentHighlightKind, DocumentHighlightParams, DocumentLink, DocumentLinkParams,
  GotoDefinitionParams, GotoDefinitionResponse, Location, LocationLink, ReferenceParams,
};

use crate::model::{DefKind, ModName, Span};
use crate::server::{Snapshot, locate};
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

/// The path a `load` in `file` reads, resolving `@pkg/...` against workspace packages.
pub(crate) fn load_target(ws: &Workspace, file: FileId, path: &str) -> std::path::PathBuf {
  kda_pact_repl::setup::load_target_with(&ws.file(file).name(), path, ws.package_dirs())
}

fn inner_string_span(span: &Span) -> Span {
  let start = span.start.saturating_add(1);
  let end = span.end.saturating_sub(1).max(start);
  start..end
}

pub(crate) fn definition(
  ws: &Workspace,
  p: &GotoDefinitionParams,
  link_support: bool,
) -> Option<GotoDefinitionResponse> {
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  let model = ws.model(file);
  if let Some((span, path)) = model.loads.iter().find(|(s, _)| s.start <= offset && offset < s.end) {
    let target = load_target(ws, file, path);
    // A file the client has open counts though nothing is on disk: a browser
    // workspace has no disk at all.
    let exists = ws.lookup_path(&target).is_some() || target.is_file();
    return path_to_uri(&target).filter(|_| exists).map(|uri| {
      if link_support {
        let origin = model.range(&inner_string_span(span));
        GotoDefinitionResponse::Link(vec![LocationLink {
          origin_selection_range: Some(origin),
          target_uri: uri,
          target_range: lsp_types::Range::default(),
          target_selection_range: lsp_types::Range::default(),
        }])
      } else {
        GotoDefinitionResponse::Scalar(Location {
          uri,
          range: lsp_types::Range::default(),
        })
      }
    });
  }

  let symbol = ws.symbol_at(file, offset)?;
  let (f, span) = declaration(ws, symbol)?;
  if link_support
    && let Resolved::Keyset(_, _) = symbol
    && let Some(ks) = model
      .keysets
      .iter()
      .find(|k| k.span.start <= offset && offset < k.span.end)
  {
    let origin = model.range(&inner_string_span(&ks.span));
    let target_loc = location(ws, f, &span);
    return Some(GotoDefinitionResponse::Link(vec![LocationLink {
      origin_selection_range: Some(origin),
      target_uri: target_loc.uri,
      target_range: target_loc.range,
      target_selection_range: target_loc.range,
    }]));
  }
  Some(GotoDefinitionResponse::Scalar(location(ws, f, &span)))
}

pub(crate) fn references(s: &Snapshot, p: &ReferenceParams) -> Option<Vec<Location>> {
  let ws = &s.ws;
  let (file, offset) = locate(ws, &p.text_document_position)?;
  let symbol = ws.symbol_at(file, offset)?;
  let refs = ws.references_cancellable(symbol, p.context.include_declaration, &|| s.cancelled());
  if s.cancelled() {
    return None;
  }
  Some(refs.iter().map(|(f, s)| location(ws, *f, s)).collect())
}

pub(crate) fn highlight(ws: &Workspace, p: &DocumentHighlightParams) -> Option<Vec<DocumentHighlight>> {
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  let symbol = ws.symbol_at(file, offset)?;
  let declared = declaration(ws, symbol);
  let model = ws.model(file);
  let highlights = ws
    .references_in_file(file, symbol, true)
    .into_iter()
    .map(|span| DocumentHighlight {
      range: model.range(&span),
      kind: Some(if declared.as_ref() == Some(&(file, span)) {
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
        DefKind::Defschema | DefKind::Defenum => (f, d),
        DefKind::Deftable => schema_of(ws, f, def.span.start, &format!("{{{}}}", def.ty.as_deref()?))?,
        _ => schema_of(ws, f, def.span.start, def.ty.as_deref()?)?,
      }
    },
    _ => return None,
  };
  Some(GotoDefinitionResponse::Scalar(location(ws, f, &ws.def(f, d).name_span)))
}

/// The modules implementing the interface `(file, module)` (via inverted index).
pub(crate) fn implementations(ws: &Workspace, file: FileId, module: u32) -> Vec<(FileId, u32)> {
  let name = &ws.module_decl(file, module).name.name;
  ws.implementors(name)
    .iter()
    .copied()
    .filter(|&(f, m)| {
      ws.module_decl(f, m)
        .implements
        .iter()
        .any(|(iface, _)| ws.find_module(f, iface) == Some((file, module)))
    })
    .collect()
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
      if ws.module_decl(f, m).interface {
        implementations(ws, f, m)
          .into_iter()
          .filter_map(|(mf, mi)| {
            let d = ws.model(mf).def_in(Some(mi), &def.name)?;
            Some(location(ws, mf, &ws.def(mf, d).name_span))
          })
          .collect()
      } else {
        // From a module member, jump to the interface member(s) it implements.
        interfaces(ws, f, m)
          .into_iter()
          .filter_map(|(if_file, if_mod)| {
            let d = ws.model(if_file).def_in(Some(if_mod), &def.name)?;
            Some(location(ws, if_file, &ws.def(if_file, d).name_span))
          })
          .collect()
      }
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

/// `workspace/willRenameFiles`: rewrites literal `(load "...")` paths in
/// workspace files that point to a renamed `.pact`/`.repl` file.
pub(crate) fn will_rename_files(ws: &Workspace, p: &lsp_types::RenameFilesParams) -> Option<lsp_types::WorkspaceEdit> {
  use std::path::{Component, Path, PathBuf};

  let mut renames: Vec<(PathBuf, PathBuf)> = Vec::new();
  for f in &p.files {
    let Ok(old_uri) = f.old_uri.parse::<lsp_types::Uri>() else {
      continue;
    };
    let Ok(new_uri) = f.new_uri.parse::<lsp_types::Uri>() else {
      continue;
    };
    let (Some(old_path), Some(new_path)) = (
      crate::workspace::uri_to_path(&old_uri),
      crate::workspace::uri_to_path(&new_uri),
    ) else {
      continue;
    };
    renames.push((
      kda_pact_repl::setup::normalize(&old_path),
      kda_pact_repl::setup::normalize(&new_path),
    ));
  }
  if renames.is_empty() {
    return None;
  }

  let relative_from = |base_dir: &Path, target: &Path| -> String {
    let base: Vec<Component<'_>> = base_dir.components().collect();
    let dest: Vec<Component<'_>> = target.components().collect();
    let common = base.iter().zip(&dest).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in common..base.len() {
      out.push("..");
    }
    for comp in &dest[common..] {
      out.push(comp);
    }
    out.to_string_lossy().replace('\\', "/")
  };

  let mut documents: Vec<lsp_types::TextDocumentEdit> = Vec::new();
  for (id, file) in ws.files() {
    if file.origin.read_only {
      continue;
    }
    let Some(file_path) = &file.path else { continue };
    let base_dir = file_path.parent().unwrap_or(Path::new("."));
    let model = &file.model;
    let mut edits = Vec::new();
    for (span, raw_path) in &model.loads {
      if raw_path.starts_with('@') {
        continue;
      }
      let resolved = load_target(ws, id, raw_path);
      if let Some((_, new_target)) = renames.iter().find(|(old, _)| *old == resolved) {
        let updated = relative_from(base_dir, new_target);
        edits.push(lsp_types::OneOf::Left(lsp_types::TextEdit {
          range: model.range(&(span.start + 1..span.end.saturating_sub(1).max(span.start + 1))),
          new_text: updated,
        }));
      }
    }
    if !edits.is_empty() {
      documents.push(lsp_types::TextDocumentEdit {
        text_document: lsp_types::OptionalVersionedTextDocumentIdentifier {
          uri: file.uri.clone(),
          version: file.version,
        },
        edits,
      });
    }
  }
  (!documents.is_empty()).then_some(lsp_types::WorkspaceEdit {
    document_changes: Some(lsp_types::DocumentChanges::Edits(documents)),
    ..lsp_types::WorkspaceEdit::default()
  })
}

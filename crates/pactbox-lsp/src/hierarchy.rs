//! Call hierarchy over functions, capabilities and defpacts, and type
//! hierarchy over interfaces and the modules implementing them. An item
//! names its symbol by where it is declared, which the next request
//! resolves again in its own snapshot.

use std::collections::BTreeMap;

use lsp_types::{
  CallHierarchyIncomingCall, CallHierarchyIncomingCallsParams, CallHierarchyItem, CallHierarchyOutgoingCall,
  CallHierarchyOutgoingCallsParams, CallHierarchyPrepareParams, Range, SymbolKind, TypeHierarchyItem,
  TypeHierarchyPrepareParams, TypeHierarchySubtypesParams, TypeHierarchySupertypesParams, Uri,
};

use crate::model::{DefKind, Span};
use crate::navigation::{implementations, interfaces};
use crate::server::{Snapshot, locate};
use crate::symbols::kind;
use crate::workspace::{FileId, Resolved, Workspace};

fn callable(ws: &Workspace, f: FileId, d: u32) -> bool {
  matches!(
    ws.def(f, d).kind,
    DefKind::Defun | DefKind::Defcap | DefKind::Defpact | DefKind::Defcircuit | DefKind::Definit
  )
}

fn def_item(ws: &Workspace, f: FileId, d: u32) -> CallHierarchyItem {
  let def = ws.def(f, d);
  let model = ws.model(f);
  CallHierarchyItem {
    name: def.name.clone(),
    kind: kind(def.kind),
    tags: None,
    detail: def.module.map(|m| ws.module_decl(f, m).name.to_string()),
    uri: ws.file(f).uri.clone(),
    range: model.range(&def.span),
    selection_range: model.range(&def.name_span),
    data: None,
  }
}

/// The top level of a script, which calls functions outside any
/// definition.
fn file_item(ws: &Workspace, f: FileId) -> CallHierarchyItem {
  let file = ws.file(f);
  let whole = 0..crate::lines::to_u32(file.model.text.len());
  let range = file.model.range(&whole);
  CallHierarchyItem {
    name: file
      .path
      .as_ref()
      .and_then(|p| p.file_name())
      .map_or_else(|| file.uri.as_str().to_owned(), |n| n.to_string_lossy().into_owned()),
    kind: SymbolKind::FILE,
    tags: None,
    detail: None,
    uri: file.uri.clone(),
    range,
    selection_range: Range::new(range.start, range.start),
    data: None,
  }
}

/// The definition an item declares.
fn item_def(ws: &Workspace, uri: &Uri, at: Range) -> Option<(FileId, u32)> {
  let file = ws.lookup(uri)?;
  let model = ws.model(file);
  let d = model.def_named_at(model.offset(at.start))?;
  Some((file, d))
}

pub(crate) fn prepare_calls(ws: &Workspace, p: &CallHierarchyPrepareParams) -> Option<Vec<CallHierarchyItem>> {
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  match ws.symbol_at(file, offset)? {
    Resolved::Def(f, d) if callable(ws, f, d) => Some(vec![def_item(ws, f, d)]),
    _ => None,
  }
}

pub(crate) fn incoming(s: &Snapshot, p: &CallHierarchyIncomingCallsParams) -> Option<Vec<CallHierarchyIncomingCall>> {
  let ws = &s.ws;
  let (f, d) = item_def(ws, &p.item.uri, p.item.selection_range)?;
  let mut callers: BTreeMap<(FileId, Option<u32>), Vec<Span>> = BTreeMap::new();
  for (file, span) in ws.references_cancellable(Resolved::Def(f, d), false, &|| s.cancelled()) {
    if s.cancelled() {
      return None;
    }
    let caller = ws.model(file).def_at(span.start);
    callers.entry((file, caller)).or_default().push(span);
  }
  Some(
    callers
      .into_iter()
      .map(|((file, caller), spans)| {
        let model = ws.model(file);
        CallHierarchyIncomingCall {
          from: caller.map_or_else(|| file_item(ws, file), |c| def_item(ws, file, c)),
          from_ranges: spans.iter().map(|s| model.range(s)).collect(),
        }
      })
      .collect(),
  )
}

pub(crate) fn outgoing(ws: &Workspace, p: &CallHierarchyOutgoingCallsParams) -> Option<Vec<CallHierarchyOutgoingCall>> {
  let (f, d) = item_def(ws, &p.item.uri, p.item.selection_range)?;
  let model = ws.model(f);
  let def = ws.def(f, d);
  let mut callees: BTreeMap<(FileId, u32), Vec<Span>> = BTreeMap::new();
  for r in model
    .refs
    .iter()
    .filter(|r| def.span.start <= r.span.start && r.span.end <= def.span.end)
  {
    if let Some(Resolved::Def(cf, cd)) = ws.resolve(f, r)
      && callable(ws, cf, cd)
    {
      callees.entry((cf, cd)).or_default().push(r.span.clone());
    }
  }
  Some(
    callees
      .into_iter()
      .map(|((cf, cd), spans)| CallHierarchyOutgoingCall {
        to: def_item(ws, cf, cd),
        from_ranges: spans.iter().map(|s| model.range(s)).collect(),
      })
      .collect(),
  )
}

fn module_item(ws: &Workspace, f: FileId, m: u32) -> TypeHierarchyItem {
  let decl = ws.module_decl(f, m);
  let model = ws.model(f);
  TypeHierarchyItem {
    name: decl.name.to_string(),
    kind: if decl.interface {
      SymbolKind::INTERFACE
    } else {
      SymbolKind::MODULE
    },
    tags: None,
    detail: decl.docs.clone(),
    uri: ws.file(f).uri.clone(),
    range: model.range(&decl.span),
    selection_range: model.range(&decl.name_span),
    data: None,
  }
}

fn item_module(ws: &Workspace, item: &TypeHierarchyItem) -> Option<(FileId, u32)> {
  let file = ws.lookup(&item.uri)?;
  let model = ws.model(file);
  let m = model.module_named_at(model.offset(item.selection_range.start))?;
  Some((file, m))
}

pub(crate) fn prepare_types(ws: &Workspace, p: &TypeHierarchyPrepareParams) -> Option<Vec<TypeHierarchyItem>> {
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  match ws.symbol_at(file, offset)? {
    Resolved::Module(f, m) => Some(vec![module_item(ws, f, m)]),
    Resolved::Def(f, d) => ws.def(f, d).module.map(|m| vec![module_item(ws, f, m)]),
    _ => None,
  }
}

pub(crate) fn supertypes(ws: &Workspace, p: &TypeHierarchySupertypesParams) -> Option<Vec<TypeHierarchyItem>> {
  let (f, m) = item_module(ws, &p.item)?;
  Some(
    interfaces(ws, f, m)
      .into_iter()
      .map(|(f, m)| module_item(ws, f, m))
      .collect(),
  )
}

pub(crate) fn subtypes(ws: &Workspace, p: &TypeHierarchySubtypesParams) -> Option<Vec<TypeHierarchyItem>> {
  let (f, m) = item_module(ws, &p.item)?;
  if !ws.module_decl(f, m).interface {
    return Some(Vec::new());
  }
  Some(
    implementations(ws, f, m)
      .into_iter()
      .map(|(f, m)| module_item(ws, f, m))
      .collect(),
  )
}

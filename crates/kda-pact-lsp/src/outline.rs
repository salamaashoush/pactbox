//! A file's modules and their members as the editor reads them: each
//! definition's head as written, its parameters and declared types, its
//! docstring, a capability's `@managed` or `@event`, and what its body
//! requires. A module explorer shows the same facts the hover does.

use std::sync::Arc;

use crate::hover::signature;
use crate::model::FileModel;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineModule {
  /// As written, with the namespace when one is spelled out or given.
  pub name: String,
  pub interface: bool,
  pub docs: Option<String>,
  /// The governance as written: a keyset name or a capability.
  pub governance: Option<String>,
  pub implements: Vec<String>,
  pub defs: Vec<OutlineDef>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineDef {
  pub name: String,
  /// `defun`, `defcap`, `defconst`, `defschema`, `deftable` or `defpact`.
  pub kind: &'static str,
  /// The head as written, without the body: `(defun transfer:string (from:string ...))`.
  pub head: String,
  /// Parameters, or a schema's fields, each with its declared type.
  pub params: Vec<(String, Option<String>)>,
  /// The declared return type, a constant's type, or a table's schema.
  pub ty: Option<String>,
  pub docs: Option<String>,
  /// `@managed ...` or `@event`.
  pub meta: Option<String>,
  /// The capabilities the body requires with `require-capability`.
  pub requires: Vec<String>,
  /// The capabilities the body acquires with `with-capability`.
  pub acquires: Vec<String>,
  /// Whether the body writes a table itself; what it calls is not followed.
  pub writes: bool,
  /// The zero-based line of its name.
  pub line: u32,
}

/// The modules and interfaces `text` defines, in source order; `namespace`
/// is the one the file is written in when no literal `(namespace ...)`
/// says, as for a module's code read back from a chain.
#[must_use]
pub fn outline(text: &str, namespace: Option<&str>) -> Vec<OutlineModule> {
  let model = FileModel::new(Arc::from(text), false, namespace.map(str::to_owned));
  model
    .modules
    .iter()
    .map(|m| OutlineModule {
      name: m.name.to_string(),
      interface: m.interface,
      docs: m.docs.clone(),
      governance: m.governance.clone(),
      implements: m.implements.iter().map(|(name, _)| name.to_string()).collect(),
      defs: model.defs[m.defs.start as usize..m.defs.end as usize]
        .iter()
        .map(|d| OutlineDef {
          name: d.name.clone(),
          kind: d.kind.keyword(),
          head: signature(d),
          params: d.params.iter().map(|p| (p.name.clone(), p.ty.clone())).collect(),
          ty: d.ty.clone(),
          docs: d.docs.clone(),
          meta: d.meta.clone(),
          requires: d.requires.clone(),
          acquires: d.acquires.clone(),
          writes: d.writes,
          line: model.range(&d.name_span).start.line,
        })
        .collect(),
    })
    .collect()
}

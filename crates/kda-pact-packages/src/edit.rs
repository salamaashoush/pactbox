//! `pact add` and `pact remove` edits to `pact.toml`'s `[dependencies]`,
//! keeping every other byte of the file, comments and layout included.
//! The result is read back by `kda_pact_project::Manifest::parse` before
//! anything is written.

use kda_pact_project::{Dependency, GitPin};
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, Value};

/// `text` with `name` set to `dependency` in `[dependencies]`.
///
/// # Errors
///
/// Text that is not TOML, or a `dependencies` key that is not a table.
pub fn add_dependency(text: &str, name: &str, dependency: &Dependency) -> Result<String, String> {
  let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
  let table = doc
    .entry("dependencies")
    .or_insert_with(|| Item::Table(Table::new()))
    .as_table_like_mut()
    .ok_or("`dependencies` is not a table")?;
  table.insert(name, Item::Value(Value::InlineTable(inline(dependency))));
  Ok(doc.to_string())
}

/// `text` without `name` in `[dependencies]`.
///
/// # Errors
///
/// Text that is not TOML, or no such dependency.
pub fn remove_dependency(text: &str, name: &str) -> Result<String, String> {
  let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
  let removed = doc
    .get_mut("dependencies")
    .and_then(Item::as_table_like_mut)
    .and_then(|t| t.remove(name));
  if removed.is_none() {
    return Err(format!("pact.toml has no dependency `{name}`"));
  }
  Ok(doc.to_string())
}

fn inline(dependency: &Dependency) -> InlineTable {
  let mut t = InlineTable::new();
  match dependency {
    Dependency::Path(p) => {
      t.insert("path", p.as_str().into());
    },
    Dependency::Git { url, pin, path } => {
      t.insert("git", url.as_str().into());
      match pin {
        GitPin::Rev(r) => t.insert("rev", r.as_str().into()),
        GitPin::Tag(tag) => t.insert("tag", tag.as_str().into()),
      };
      if let Some(p) = path {
        t.insert("path", p.as_str().into());
      }
    },
    Dependency::Chain { network, modules } => {
      t.insert("chain", network.as_str().into());
      let modules: Array = modules.iter().map(String::as_str).collect();
      t.insert("modules", Value::Array(modules));
    },
  }
  t.fmt();
  t
}

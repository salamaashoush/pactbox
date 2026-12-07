//! What a local network installs for `[networks.local] packages`: each
//! named package and what it depends on, at their home namespaces, as the
//! network's install hook (`kda_pact_network::LocalPackage`) takes them,
//! after the prelude when it is on.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use kda_pact_api::parse_yaml;
use kda_pact_network::{LocalFile, LocalPackage};
use kda_pact_project::{Code, Data, DataSource, Package, TargetModules, UPGRADE_KEY, When};
use kda_pact_repl::check::bind_file;
use kda_pact_syntax::ast::{Expr, Item, NameParts, SourceFile};
use kda_pact_syntax::{Entry, parse};
use kda_pact_value::{Field, KeySetName, ModuleName, NamespaceName, Object, PactValue, Text};

use crate::resolve::{Resolution, Resolved};
use crate::units::{binding, units};

fn ns(s: &str) -> NamespaceName {
  NamespaceName(Text::from(s))
}

/// Whether the first top-level form in `code` (ignoring leading comments and
/// whitespace) is a `(namespace ...)` call.
fn starts_with_namespace(code: &str) -> bool {
  let parsed = parse(code, Entry::Program);
  let Some(Item::Expr(Expr::App(app))) = SourceFile::new(code, &parsed).items().next() else {
    return false;
  };
  matches!(
    app.head(),
    Some(Expr::Var(v)) if matches!(v.parts(), Some(NameParts::Bare(tok)) if tok.text() == "namespace")
  )
}

/// Overlays `overlay` on top of `base` when both are objects.
fn merge_data(base: &PactValue, overlay: PactValue) -> PactValue {
  match (base, &overlay) {
    (PactValue::Object(b), PactValue::Object(o)) => PactValue::Object(Arc::new(o.merge_left_biased(b))),
    _ => overlay,
  }
}

/// The message data a package's files read, as a local install fills it.
fn data(package: &Package) -> Result<PactValue, String> {
  let mut fields = vec![(Field(Text::from(UPGRADE_KEY)), PactValue::Bool(false))];
  for (key, source) in &package.data {
    let value = match source {
      DataSource::Namespace => PactValue::String(Text::from(package.namespace.as_str())),
      DataSource::Keyset(k) => PactValue::String(Text::from(format!("{}.{k}", package.namespace))),
      DataSource::Value(j) => {
        PactValue::from_json(j).ok_or_else(|| format!("{}: `{key}` is not Pact data", package.name))?
      },
    };
    fields.push((Field(Text::from(key.as_str())), value));
  }
  Ok(PactValue::Object(Arc::new(Object::from_fields(fields))))
}

/// The package's install-time `[[package.deploy]]` steps, after its files.
fn steps(r: &Resolved, package: &Package, root: &Path, base: &PactValue) -> Result<Vec<LocalFile>, String> {
  let mut out = Vec::new();
  for step in package.deploy.iter().filter(|s| s.when != When::Upgrade) {
    let raw_code = match &step.code {
      Code::Inline(c) => c.clone(),
      Code::File(f) => std::fs::read_to_string(root.join(f)).map_err(|e| format!("{}/{f}: {e}", r.name()))?,
    };
    let code = if starts_with_namespace(&raw_code) {
      raw_code
    } else {
      format!("(namespace \"{}\")\n{raw_code}", package.namespace)
    };
    let data = match &step.data {
      None => base.clone(),
      Some(Data::Inline(j)) => {
        let overlay = PactValue::from_json(j).ok_or_else(|| format!("{}: step `{}` data", r.name(), step.name))?;
        merge_data(base, overlay)
      },
      Some(Data::File(f)) => {
        let text = std::fs::read_to_string(root.join(f)).map_err(|e| format!("{}/{f}: {e}", r.name()))?;
        let json = parse_yaml(&text).map_err(|e| format!("{}/{f}: {e}", r.name()))?;
        let overlay = PactValue::from_json(&json).ok_or_else(|| format!("{}/{f}: not Pact data", r.name()))?;
        merge_data(base, overlay)
      },
    };
    out.push(LocalFile {
      name: format!("{} step {}", r.name(), step.name),
      code,
      data,
    });
  }
  Ok(out)
}

/// The packages `names` and their dependencies, in resolution order: an
/// on-chain dependency from its code unless `prelude` already installs
/// that module, every other one from its files.
///
/// # Errors
///
/// A package file that does not lower over the local network's modules,
/// unreadable deploy-step files or data, or a keyset name that is not one.
pub fn local_packages(
  resolution: &Resolution,
  names: &[String],
  prelude: &[LocalPackage],
) -> Result<Vec<LocalPackage>, String> {
  let wanted = closure(resolution, names);
  let mut local = TargetModules::development(prelude)?;
  let home = binding(resolution, &BTreeMap::new());
  let mut out = Vec::new();
  for r in resolution.packages.iter().filter(|r| wanted.contains(r.name())) {
    if let (Some(package), Some(root)) = (&r.package, &r.root) {
      let only = BTreeSet::from([r.name().to_owned()]);
      let base = data(package)?;
      let pkg_units = units(resolution, &only, &home, &local).map_err(|e| e.to_string())?;
      let had_units = !pkg_units.is_empty();
      let mut files = Vec::new();
      for unit in pkg_units {
        if !unit.file.modules.is_empty() && unit.file.modules.iter().all(|m| local.contains(m.name())) {
          continue;
        }
        for m in &unit.file.modules {
          local.insert(m.clone());
        }
        files.push(LocalFile {
          name: format!("{}/{}", unit.package, unit.path),
          code: format!("(namespace \"{}\")\n{}", package.namespace, unit.file.text),
          data: base.clone(),
        });
      }
      if had_units && files.is_empty() {
        continue;
      }
      files.extend(steps(r, package, root, &base)?);
      let keysets: Vec<KeySetName> = package
        .keysets
        .keys()
        .map(|k| {
          let full = format!("{}.{k}", package.namespace);
          KeySetName::parse(&full).ok_or_else(|| format!("{}: `{full}` is not a keyset name", r.name()))
        })
        .collect::<Result<_, _>>()?;
      if files.is_empty() && keysets.is_empty() {
        continue;
      }
      out.push(LocalPackage {
        namespace: ns(&package.namespace),
        admin: None,
        root_keysets: Vec::new(),
        keysets,
        files,
        accounts: Vec::new(),
      });
    } else {
      let mut seen = BTreeSet::new();
      for m in r.modules.iter().filter(|m| seen.insert(m.name.clone())) {
        let Some((namespace, _)) = m.name.split_once('.') else {
          continue;
        };
        let name = ModuleName::new(m.name.split_once('.').map_or("", |(_, n)| n), Some(ns(namespace)));
        if local.contains(&name) {
          continue;
        }
        let file = bind_file(&m.name, &m.code, &local, Some(&ns(namespace)), &home).map_err(|e| e.to_string())?;
        for module in file.modules {
          local.insert(module);
        }
        out.push(LocalPackage {
          namespace: ns(namespace),
          admin: None,
          root_keysets: Vec::new(),
          keysets: Vec::new(),
          files: vec![LocalFile {
            name: format!("{} {}", r.name(), m.name),
            code: format!("(namespace \"{namespace}\")\n{}", m.code),
            data: PactValue::Object(Arc::new(Object::default())),
          }],
          accounts: Vec::new(),
        });
      }
    }
  }
  Ok(out)
}

/// `names` and everything they depend on.
fn closure(resolution: &Resolution, names: &[String]) -> BTreeSet<String> {
  let by_name: BTreeMap<&str, &Resolved> = resolution.packages.iter().map(|r| (r.name(), r)).collect();
  let mut out = BTreeSet::new();
  let mut stack: Vec<&str> = names.iter().map(String::as_str).collect();
  while let Some(n) = stack.pop() {
    if out.insert(n.to_owned())
      && let Some(r) = by_name.get(n)
    {
      stack.extend(r.locked.dependencies.iter().map(String::as_str));
    }
  }
  out
}

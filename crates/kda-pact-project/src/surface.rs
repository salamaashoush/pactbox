//! What a module offers its callers, and the changes to it an upgrade
//! must not make without being asked to (`docs/plans/project-and-deploy.md`
//! section 2.6): the code on chain and the code about to be sent are both
//! lowered by `kda-pact-ir` in their namespace and compared by their
//! declared signatures.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kda_pact_ir::{Def, Governance, ModuleData};
use kda_pact_repl::check::{DiagnosticKind, Host, analyze};
use kda_pact_value::{Field, ModuleName, Type};

struct NoHost;

impl Host for NoHost {
  fn module(&self, _: &ModuleName) -> Option<ModuleData> {
    None
  }

  fn read(&self, _: &str) -> Option<Arc<str>> {
    None
  }
}

#[derive(Debug, PartialEq, Eq)]
enum Entry {
  Callable {
    kind: &'static str,
    args: Vec<Option<Type>>,
    result: Option<Type>,
  },
  Const(Option<Type>),
  Schema(BTreeMap<Field, Type>),
  Table(String),
}

impl Entry {
  fn kind(&self) -> &'static str {
    match self {
      Self::Callable { kind, .. } => kind,
      Self::Const(_) => "defconst",
      Self::Schema(_) => "defschema",
      Self::Table(_) => "deftable",
    }
  }
}

/// A module's definitions as callers see them.
#[derive(Debug)]
pub(crate) struct Surface {
  defs: BTreeMap<String, Entry>,
  implements: BTreeSet<String>,
  governance: String,
}

/// The surface of the module form `code`, lowered in `namespace` as the
/// chain lowers it.
///
/// # Errors
///
/// Code that does not parse or lower, or holds no module.
pub(crate) fn surface(namespace: Option<&str>, code: &str) -> Result<Surface, String> {
  let text = match namespace {
    Some(ns) => format!("(namespace \"{ns}\")\n{code}"),
    None => code.to_owned(),
  };
  let analysis = analyze("module.pact", &text, &NoHost);
  if let Some(d) = analysis
    .diagnostics
    .iter()
    .find(|d| matches!(d.kind, DiagnosticKind::Syntax | DiagnosticKind::Lowering(_)))
  {
    return Err(d.message.clone());
  }
  let Some(ModuleData::Module(m)) = analysis.modules.first().map(|m| &m.data) else {
    return Err(
      analysis
        .diagnostics
        .first()
        .map_or_else(|| "no module".to_owned(), |d| d.message.clone()),
    );
  };
  let callable = |kind, args: &[kda_pact_ir::Arg], result: &Option<Type>| Entry::Callable {
    kind,
    args: args.iter().map(|a| a.ty.clone()).collect(),
    result: result.clone(),
  };
  let defs = m
    .defs
    .iter()
    .map(|d| {
      let entry = match d {
        Def::Defun(f) => callable("defun", &f.args, &f.spec.ty),
        Def::Cap(c) => callable("defcap", &c.args, &c.spec.ty),
        Def::Pact(p) => callable("defpact", &p.args, &p.spec.ty),
        Def::Const(c) => Entry::Const(c.spec.ty.clone()),
        Def::Schema(s) => Entry::Schema(s.schema.fields.clone()),
        Def::Table(t) => Entry::Table(t.schema.name.to_string()),
      };
      (d.name().to_owned(), entry)
    })
    .collect();
  Ok(Surface {
    defs,
    implements: m.implements.iter().map(ToString::to_string).collect(),
    governance: match &m.governance {
      Governance::KeySet(k) => format!("keyset {k}"),
      Governance::Capability(c) => format!("capability {}.{}", c.module, c.name),
    },
  })
}

fn shown(ty: Option<&Type>) -> String {
  ty.map_or_else(|| "untyped".to_owned(), ToString::to_string)
}

/// What `new` breaks of `old`, each change in a sentence: a definition
/// removed or of another kind, a callable with another arity or argument
/// type, or that now returns another declared type, a constant of another
/// declared type, a schema with other fields, a table of another schema,
/// an interface no longer implemented, or other governance. Adding
/// definitions, and dropping a type annotation, break no caller.
pub(crate) fn breaking(old: &Surface, new: &Surface) -> Vec<String> {
  let mut out = Vec::new();
  for (name, before) in &old.defs {
    let Some(after) = new.defs.get(name) else {
      out.push(format!("removes {} {name}", before.kind()));
      continue;
    };
    if before.kind() != after.kind() {
      out.push(format!(
        "makes {name} a {} rather than a {}",
        after.kind(),
        before.kind()
      ));
      continue;
    }
    match (before, after) {
      (
        Entry::Callable {
          args: a,
          result: r,
          kind,
        },
        Entry::Callable { args: b, result: s, .. },
      ) => {
        if a.len() == b.len() {
          for (i, (x, y)) in a.iter().zip(b).enumerate() {
            if y.is_some() && x != y {
              out.push(format!(
                "types argument {} of {name} as {} rather than {}",
                i + 1,
                shown(y.as_ref()),
                shown(x.as_ref())
              ));
            }
          }
        } else {
          out.push(format!(
            "gives {kind} {name} {} arguments rather than {}",
            b.len(),
            a.len()
          ));
        }
        if r.is_some() && r != s {
          out.push(format!(
            "makes {name} return {} rather than {}",
            shown(s.as_ref()),
            shown(r.as_ref())
          ));
        }
      },
      (Entry::Const(x), Entry::Const(y)) if x.is_some() && x != y => {
        out.push(format!(
          "types {name} as {} rather than {}",
          shown(y.as_ref()),
          shown(x.as_ref())
        ));
      },
      (Entry::Schema(x), Entry::Schema(y)) if x != y => out.push(format!("changes the fields of schema {name}")),
      (Entry::Table(x), Entry::Table(y)) if x != y => {
        out.push(format!("gives table {name} schema {y} rather than {x}"));
      },
      _ => {},
    }
  }
  for i in old.implements.difference(&new.implements) {
    out.push(format!("no longer implements {i}"));
  }
  if old.governance != new.governance {
    out.push(format!(
      "changes governance from {} to {}",
      old.governance, new.governance
    ));
  }
  out
}

#[cfg(test)]
mod tests {
  use super::{breaking, surface};

  fn changes(old: &str, new: &str) -> Vec<String> {
    let old = surface(Some("free"), old).unwrap();
    let new = surface(Some("free"), new).unwrap();
    breaking(&old, &new)
  }

  const BASE: &str = r#"(module m "free.admin"
  (defschema row a:string b:integer)
  (deftable rows:{row})
  (defconst LIMIT:integer 10)
  (defcap OWNER (who:string) true)
  (defun get:string (id:string) (at "a" (read rows id)))
  (defun put (id:string a:string b:integer) (write rows id { "a": a, "b": b })))"#;

  #[test]
  fn compatible_changes_pass() {
    assert_eq!(changes(BASE, BASE), Vec::<String>::new());
    let added = BASE.replace("(defconst LIMIT", "(defun extra:integer () 1)\n  (defconst LIMIT");
    assert_eq!(changes(BASE, &added), Vec::<String>::new());
    let untyped = BASE.replace("(defun get:string (id:string)", "(defun get (id)");
    assert_eq!(changes(BASE, &untyped), ["makes get return untyped rather than string"]);
  }

  #[test]
  fn breaking_changes_are_named() {
    let cases = [
      (
        BASE.replace("  (defcap OWNER (who:string) true)\n", ""),
        "removes defcap OWNER",
      ),
      (
        BASE.replace(
          "(defun get:string (id:string)",
          "(defun get:string (id:string n:integer)",
        ),
        "gives defun get 2 arguments rather than 1",
      ),
      (
        BASE.replace("(defun get:string (id:string)", "(defun get:string (id:integer)"),
        "types argument 1 of get as integer rather than string",
      ),
      (
        BASE.replace("(defconst LIMIT:integer 10)", "(defconst LIMIT:decimal 10.0)"),
        "types LIMIT as decimal rather than integer",
      ),
      (
        BASE.replace("a:string b:integer)", "a:string b:integer c:bool)"),
        "changes the fields of schema row",
      ),
      (
        BASE.replace("\"free.admin\"", "\"free.ops\""),
        "changes governance from keyset free.admin to keyset free.ops",
      ),
    ];
    for (new, expected) in cases {
      let found = changes(BASE, &new);
      assert!(found.iter().any(|c| c == expected), "{expected:?} not in {found:?}");
    }
  }
}

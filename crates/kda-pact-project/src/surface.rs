//! What a module offers its callers, and the changes to it an upgrade
//! must not make without being asked to (`docs/plans/project-and-deploy.md`
//! section 2.6): the code on chain and the code about to be sent are both
//! lowered by `kda-pact-ir` in their namespace and compared by their
//! declared signatures.

use kda_pact_ir::Governance;
use kda_pact_repl::check::{DiagnosticKind, Host, analyze};
use kda_pact_typecheck::{Member, MemberKind, ModuleInterface};
use kda_pact_value::Type;

/// The interface of the module form `code`, lowered in `namespace` as the
/// chain lowers it.
///
/// # Errors
///
/// Code that does not parse or lower, or holds no module.
pub(crate) fn surface(namespace: Option<&str>, code: &str, host: &dyn Host) -> Result<ModuleInterface, String> {
  let text = match namespace {
    Some(ns) => format!("(namespace \"{ns}\")\n{code}"),
    None => code.to_owned(),
  };
  let analysis = analyze("module.pact", &text, host);
  if let Some(d) = analysis
    .diagnostics
    .iter()
    .find(|d| matches!(d.kind, DiagnosticKind::Syntax | DiagnosticKind::Lowering(_)))
  {
    return Err(d.message.clone());
  }
  match analysis.modules.into_iter().next() {
    Some(m) if !m.interface.is_interface() => Ok(m.interface),
    _ => Err(
      analysis
        .diagnostics
        .first()
        .map_or_else(|| "no module".to_owned(), |d| d.message.clone()),
    ),
  }
}

fn shown(ty: Option<&Type>) -> String {
  ty.map_or_else(|| "untyped".to_owned(), ToString::to_string)
}

/// Governance by name: a capability's hash moves with every upgrade of
/// its module, which changes nothing for callers.
fn governance(g: Option<&Governance>) -> String {
  match g {
    Some(Governance::KeySet(k)) => format!("keyset {k}"),
    Some(Governance::Capability(c)) => format!("capability {}.{}", c.module, c.name),
    None => "none".to_owned(),
  }
}

/// What `new` breaks of `old`, each change in a sentence, by declared
/// types only: a definition removed or of another kind, a callable with
/// another arity or argument type, or that now returns another declared
/// type, a constant of another declared type, a schema with other fields,
/// a table of another schema, an interface no longer implemented, or
/// other governance. Adding definitions, and dropping a type annotation,
/// break no caller.
pub(crate) fn breaking(old: &ModuleInterface, new: &ModuleInterface) -> Vec<String> {
  let mut out = Vec::new();
  for before in &old.members {
    let name = &before.name;
    let Some(after) = new.member(name) else {
      out.push(format!("removes {} {name}", before.keyword()));
      continue;
    };
    if before.keyword() != after.keyword() {
      out.push(format!(
        "makes {name} a {} rather than a {}",
        after.keyword(),
        before.keyword()
      ));
      continue;
    }
    changes(before, after, &mut out);
  }
  for i in &old.implements {
    if !new.implements.contains(i) {
      out.push(format!("no longer implements {i}"));
    }
  }
  let (was, now) = (governance(old.governance.as_ref()), governance(new.governance.as_ref()));
  if was != now {
    out.push(format!("changes governance from {was} to {now}"));
  }
  out
}

/// The changes between two definitions of one kind.
fn changes(before: &Member, after: &Member, out: &mut Vec<String>) {
  let name = &before.name;
  if let (Some(a), Some(b)) = (before.callable(), after.callable()) {
    if a.params.len() == b.params.len() {
      for (i, (x, y)) in a.params.iter().zip(&b.params).enumerate() {
        let (x, y) = (x.ty.declared.as_ref(), y.ty.declared.as_ref());
        if y.is_some() && x != y {
          out.push(format!(
            "types argument {} of {name} as {} rather than {}",
            i + 1,
            shown(y),
            shown(x)
          ));
        }
      }
    } else {
      out.push(format!(
        "gives {} {name} {} arguments rather than {}",
        before.keyword(),
        b.params.len(),
        a.params.len()
      ));
    }
    let (r, s) = (a.result.declared.as_ref(), b.result.declared.as_ref());
    if r.is_some() && r != s {
      out.push(format!("makes {name} return {} rather than {}", shown(s), shown(r)));
    }
    return;
  }
  match (&before.kind, &after.kind) {
    (MemberKind::Constant { ty: x, .. }, MemberKind::Constant { ty: y, .. })
      if x.declared.is_some() && x.declared != y.declared =>
    {
      out.push(format!(
        "types {name} as {} rather than {}",
        shown(y.declared.as_ref()),
        shown(x.declared.as_ref())
      ));
    },
    (MemberKind::Schema(x), MemberKind::Schema(y)) if x.fields != y.fields => {
      out.push(format!("changes the fields of schema {name}"));
    },
    (MemberKind::Table(x), MemberKind::Table(y)) if x.name != y.name => {
      out.push(format!("gives table {name} schema {} rather than {}", y.name, x.name));
    },
    _ => {},
  }
}

#[cfg(test)]
mod tests {
  use super::{breaking, surface};

  fn changes(old: &str, new: &str) -> Vec<String> {
    let host = crate::target::TargetModules::new();
    let old = surface(Some("free"), old, &host).unwrap();
    let new = surface(Some("free"), new, &host).unwrap();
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

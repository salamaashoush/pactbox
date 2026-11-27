//! `analyze`: what a check reads through its host and what it returns.

#[cfg(test)]
mod analyze {
  use std::sync::Arc;

  use kda_pact_ir::ModuleData;
  use kda_pact_repl::check::{Analysis, DiagnosticKind, Disk, Host, analyze, check};
  use kda_pact_value::ModuleName;

  const LIB: &str = "(module lib g (defcap g () true) (defun double:integer (x:integer) (* x 2)))";

  /// Supplies `lib` and a loadable file from memory.
  struct Memory {
    lib: Analysis,
  }

  impl Host for Memory {
    fn module(&self, name: &ModuleName) -> Option<ModuleData> {
      self
        .lib
        .modules
        .iter()
        .find(|m| m.data.name() == name)
        .map(|m| m.data.clone())
    }

    fn read(&self, path: &str) -> Option<Arc<str>> {
      (path == "dir/defs.pact").then(|| Arc::from("(module defs g (defcap g () true) (defun one () 1))"))
    }
  }

  #[test]
  fn modules_and_files_come_from_the_host() {
    let lib = analyze("lib.pact", LIB, &Disk);
    assert!(lib.diagnostics.is_empty(), "{:?}", lib.diagnostics);
    let sig = &lib.modules[0].signatures;
    assert_eq!(
      sig.iter().map(|s| (&*s.name, s.ty.as_str())).collect::<Vec<_>>(),
      [("g", "() -> capability"), ("double", "integer -> integer")]
    );

    let host = Memory { lib };
    let user = "(load \"defs.pact\")\n(module user g (defcap g () true) (defun f:string () (lib.double (defs.one))))";
    let found = analyze("dir/user.repl", user, &host);
    assert_eq!(found.loaded, ["dir/defs.pact"]);
    assert_eq!(
      found
        .external
        .iter()
        .map(|(n, ok)| (n.to_string(), *ok))
        .collect::<Vec<_>>(),
      [("lib".to_owned(), true)]
    );
    // `lib` is checked against, so the wrong result type is reported.
    assert_eq!(found.diagnostics.len(), 1, "{:?}", found.diagnostics);
    assert!(matches!(found.diagnostics[0].kind, DiagnosticKind::Type));
    assert_eq!(found.modules.len(), 1);

    // Without the host, `lib` is not checked against at all.
    let alone = check("dir/user.repl", user);
    assert!(
      alone.iter().all(|d| matches!(d.kind, DiagnosticKind::NotChecked(_))),
      "{alone:?}"
    );
  }

  #[test]
  fn interfaces_carry_declared_and_inferred_types_and_docs() {
    use kda_pact_repl::check::ModuleInterface;
    use kda_pact_typecheck::{CapabilityMeta, MemberKind};

    let text = r#"
(interface sized "Things with a size."
  (defun size:integer (x:string) @doc "How big.")
  (defpact grow (n:integer)))
(module m g
  "A module."
  (implements sized)
  (defcap g () true)
  (defschema row @doc "A row." a:string b:decimal)
  (deftable rows:{row})
  (defconst LIMIT 10)
  (defconst DERIVED:integer (+ 1 2))
  (defcap MOVE:bool (who:string amount:decimal) @managed amount move-mgr true)
  (defun move-mgr:decimal (m:decimal r:decimal) m)
  (defcap MOVED (who:string) @event true)
  (defun size:integer (x:string) (length x))
  (defun twice (x) "Doubles." (* x 2))
  (defpact grow (n:integer) (step-with-rollback n 0) (step n)))
"#;
    let analysis = analyze("m.pact", text, &Disk);
    assert!(analysis.diagnostics.is_empty(), "{:?}", analysis.diagnostics);
    let sized: &ModuleInterface = &analysis.modules[0].interface;
    assert!(sized.is_interface());
    assert_eq!(sized.docs.as_deref(), Some("Things with a size."));
    assert_eq!(sized.member("size").unwrap().docs.as_deref(), Some("How big."));
    assert!(matches!(
      sized.member("grow").unwrap().kind,
      MemberKind::Pact { steps: None, .. }
    ));

    let m = &analysis.modules[1].interface;
    assert_eq!(m.docs.as_deref(), Some("A module."));
    assert_eq!(
      m.implements.iter().map(ToString::to_string).collect::<Vec<_>>(),
      ["sized"]
    );
    let names: Vec<&str> = m.members.iter().map(|d| &*d.name).collect();
    assert_eq!(
      names,
      [
        "g", "row", "rows", "LIMIT", "DERIVED", "MOVE", "move-mgr", "MOVED", "size", "twice", "grow"
      ]
    );
    let row = m.member("row").unwrap();
    assert_eq!(row.docs.as_deref(), Some("A row."));
    let MemberKind::Constant { ty, value } = &m.member("LIMIT").unwrap().kind else {
      panic!("LIMIT is not a constant");
    };
    assert_eq!(
      (ty.declared.as_ref(), ty.get().map(ToString::to_string)),
      (None, Some("integer".to_owned()))
    );
    assert_eq!(
      value.as_ref().map(kda_pact_value::PactValue::render_show).as_deref(),
      Some("10")
    );
    let MemberKind::Constant { value, .. } = &m.member("DERIVED").unwrap().kind else {
      panic!("DERIVED is not a constant");
    };
    assert!(value.is_none());
    let MemberKind::Capability { meta, callable } = &m.member("MOVE").unwrap().kind else {
      panic!("MOVE is not a capability");
    };
    assert_eq!(
      *meta,
      CapabilityMeta::Managed {
        index: 1,
        param: "amount".into(),
        manager: Some("m.move-mgr".into()),
      }
    );
    assert_eq!(
      callable.params[1]
        .ty
        .declared
        .as_ref()
        .map(ToString::to_string)
        .as_deref(),
      Some("decimal")
    );
    assert!(
      m.member("MOVED")
        .is_some_and(|c| matches!(&c.kind, MemberKind::Capability { meta, .. } if meta.emits()))
    );
    let twice = m.member("twice").unwrap();
    assert_eq!(twice.docs.as_deref(), Some("Doubles."));
    let twice = twice.callable().unwrap();
    assert_eq!(twice.params[0].ty.declared, None);
    assert_eq!(twice.params[0].ty.inferred, None, "`*` on numbers stays open");
    let MemberKind::Pact { steps, .. } = &m.member("grow").unwrap().kind else {
      panic!("grow is not a defpact");
    };
    assert_eq!(steps.as_deref(), Some(&[true, false][..]));
  }
}

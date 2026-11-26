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
}

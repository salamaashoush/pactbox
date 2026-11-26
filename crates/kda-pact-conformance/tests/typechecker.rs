//! The reference's `TypecheckerTests` (`pact-tests/Pact/Core/Test/TypecheckerTests.hs`)
//! over its files in `pact-tests/typechecker`. Each file is first run as a
//! REPL script, which must succeed, and then its module `tc` is checked by
//! the reference's experimental type checker against expected native type
//! schemes (`natives`) or for a failure (`bad`).
//!
//! The type checker here is our own sound one, not the reference's, so the
//! inferred schemes are not compared. What is ported: every file runs
//! without error, as the reference requires before checking, and our
//! checker rejects the files the reference's rejects, but for one design
//! difference: a list literal may mix types (the runtime accepts
//! `[a 1 true]`), which ours types as a list of any value and the
//! reference's rejects (`bad-literal-typed-list.repl`). The runtime's
//! return-type check still fails such a function when it returns `true`.

#[cfg(test)]
mod tests {
  use std::path::PathBuf;

  use kda_pact_repl::ReplConfig;
  use kda_pact_repl::check::{Severity, check};
  use kda_pact_repl::test_runner::{FileStatus, run_file};

  fn repl_files(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
      .unwrap()
      .map(|e| e.unwrap().path())
      .filter(|p| p.extension().is_some_and(|e| e == "repl"))
      .collect();
    files.sort();
    files
  }

  #[test]
  fn typechecker_files_run() {
    let Some(tests) = kda_pact_conformance::pact_tests("typechecker_files_run") else {
      return;
    };
    let dir = tests.join("typechecker");
    let files: Vec<PathBuf> = repl_files(&dir.join("natives"))
      .into_iter()
      .chain(repl_files(&dir.join("bad")))
      .collect();
    assert_eq!(files.len(), 138 + 14);
    let failed: Vec<String> = files
      .iter()
      .filter_map(|f| {
        let report = run_file(f, ReplConfig::default());
        (!matches!(report.status, FileStatus::Passed)).then(|| format!("{}: {:?}", f.display(), report.status))
      })
      .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
  }

  #[test]
  fn bad_programs_fail_to_typecheck() {
    let Some(tests) = kda_pact_conformance::pact_tests("bad_programs_fail_to_typecheck") else {
      return;
    };
    for f in repl_files(&tests.join("typechecker/bad")) {
      if f.ends_with("bad-literal-typed-list.repl") {
        continue;
      }
      let text = std::fs::read_to_string(&f).unwrap();
      let errors = check(&f.to_string_lossy(), &text)
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
      assert!(errors > 0, "{} type checks", f.display());
    }
  }
}

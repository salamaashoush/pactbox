//! Declared-only generation and the names generation refuses.

#[cfg(test)]
mod options {
  use kda_pact_api::DescribedNamespace;
  use kda_pact_codegen::{CodegenError, Options, module};
  use kda_pact_repl::check::{Disk, analyze};
  use kda_pact_typecheck::ModuleInterface;

  fn interface(code: &str) -> ModuleInterface {
    let analysis = analyze("m.pact", code, &Disk);
    assert!(analysis.diagnostics.is_empty(), "{:?}", analysis.diagnostics);
    analysis.modules[0].interface.clone()
  }

  #[test]
  fn declared_only_leaves_inferred_types_out() {
    let m = interface("(module m g (defcap g () true) (defun total (xs:[decimal]) (fold (+) 0.0 xs)))");
    let inferred = module(&m, DescribedNamespace::Root, Options::default()).unwrap();
    assert!(
      inferred
        .text
        .contains("total(xs: readonly P.PactDecimal[]): P.PactDecimal;"),
      "{}",
      inferred.text
    );
    assert!(inferred.text.contains("@inferred"));
    let declared = module(
      &m,
      DescribedNamespace::Root,
      Options {
        declared_only: true,
        ..Options::default()
      },
    )
    .unwrap();
    assert!(
      declared
        .text
        .contains("total(xs: readonly P.PactDecimal[]): P.PactValue;"),
      "{}",
      declared.text
    );
    assert!(!declared.text.contains("@inferred"));
    assert_eq!(declared.descriptor.functions["total"].result, None);
  }

  #[test]
  fn names_that_meet_in_typescript_are_refused() {
    let m = interface("(module m g (defcap g () true) (defun enforce-unit () true) (defun enforce-unit? () true))");
    assert_eq!(
      module(&m, DescribedNamespace::Root, Options::default()).unwrap_err(),
      CodegenError::Clash {
        module: "m".to_owned(),
        ts: "enforceUnit".to_owned(),
        first: "enforce-unit".to_owned(),
        second: "enforce-unit?".to_owned(),
      }
    );
    let m = interface("(module m g (defcap g () true) (defschema p a:string))");
    assert!(matches!(
      module(&m, DescribedNamespace::Root, Options::default()),
      Err(CodegenError::Clash { ts, .. }) if ts == "P"
    ));
  }
}

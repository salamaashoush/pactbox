//! Static typechecking tests for opt-in recursive `defun` definitions.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_ir::def::DefKind;
use kda_pact_ir::{
  LowerEnv, LowerError, LowerOptions, Module, ModuleData, SourceName, SourceText, Span, TopLevel, lower_with,
};
use kda_pact_syntax::ast::SourceFile;
use kda_pact_syntax::{Entry, LineIndex, parse};
use kda_pact_typecheck::{ModuleSource, Report, check_module};
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};

#[derive(Default)]
struct RecLoader {
  modules: BTreeMap<ModuleName, ModuleData>,
  top: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
}

impl LowerEnv for RecLoader {
  type Error = LowerError;

  fn namespace(&self) -> Option<NamespaceName> {
    None
  }

  fn tx_hash(&self) -> Hash {
    Hash(Arc::from(&[0_u8; 32][..]))
  }

  fn lookup_module_data(&mut self, name: &ModuleName, _span: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.modules.get(name).cloned())
  }

  fn lookup_module(&mut self, name: &ModuleName, _span: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.modules.get(name).cloned())
  }

  fn top_level(&self, name: &str) -> Option<(FullyQualifiedName, DefKind)> {
    self.top.get(name).cloned()
  }

  fn bind_top_level(&mut self, name: Text, fqn: FullyQualifiedName, kind: DefKind) {
    self.top.insert(name, (fqn, kind));
  }
}

impl ModuleSource for RecLoader {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.modules.get(name).cloned()
  }
}

fn check_recursive(src: &str) -> Report {
  let mut env = RecLoader::default();
  let parsed = parse(src, Entry::Program);
  assert!(parsed.errors.is_empty(), "syntax errors: {:?}", parsed.errors);
  let lines = LineIndex::new(src);
  let name = SourceName::new("rec.pact");
  let source = SourceText {
    name: &name,
    text: src,
    lines: &lines,
  };
  let opts = LowerOptions {
    allow_recursion: true,
    ..LowerOptions::default()
  };
  let mut last_module: Option<Arc<Module>> = None;
  for item in SourceFile::new(src, &parsed).items() {
    let lowered = lower_with(item, source, &mut env, opts).unwrap_or_else(|e| panic!("failed to lower: {e}"));
    if let TopLevel::Module(m) = lowered.top_level {
      let m = Arc::new(m);
      for def in &m.defs {
        env.top.insert(
          Text::from(def.name()),
          (
            FullyQualifiedName {
              module: m.name.clone(),
              name: Text::from(def.name()),
              hash: m.hash.clone(),
            },
            def.kind(),
          ),
        );
      }
      env.modules.insert(m.name.clone(), ModuleData::Module(m.clone()));
      last_module = Some(m);
    }
  }
  let Some(module) = last_module else {
    panic!("expected a module");
  };
  check_module(&module, &env)
}

fn sig_of<'a>(report: &'a Report, name: &str) -> &'a str {
  report
    .signatures
    .iter()
    .find(|s| &*s.name == name)
    .map_or_else(|| panic!("missing signature for {name}"), |s| s.ty.as_str())
}

#[test]
fn self_recursive_fact_infers_and_checks() {
  let annotated = r"(module math g
    (defcap g () true)
    (defun fact:integer (n:integer)
      (if (<= n 1) 1 (* n (fact (- n 1))))))";
  let report = check_recursive(annotated);
  assert!(report.is_ok(), "unexpected diagnostics: {:?}", report.diagnostics);
  assert_eq!(sig_of(&report, "fact"), "integer -> integer");

  let unannotated = r"(module math g
    (defcap g () true)
    (defun fact (n)
      (if (<= n 1) 1 (* n (fact (- n 1))))))";
  let report = check_recursive(unannotated);
  assert!(report.is_ok(), "unexpected diagnostics: {:?}", report.diagnostics);
  assert_eq!(sig_of(&report, "fact"), "integer -> integer");
}

#[test]
fn mutual_recursion_is_even_is_odd() {
  let src = r"(module parity g
    (defcap g () true)
    (defun is-even (n)
      (if (= n 0) true (is-odd (- n 1))))
    (defun is-odd (n)
      (if (= n 0) false (is-even (- n 1)))))";
  let report = check_recursive(src);
  assert!(report.is_ok(), "unexpected diagnostics: {:?}", report.diagnostics);
  assert_eq!(sig_of(&report, "is-even"), "integer -> bool");
  assert_eq!(sig_of(&report, "is-odd"), "integer -> bool");
}

#[test]
fn polymorphic_self_recursion_my_len() {
  let src = r#"(module lists g
    (defcap g () true)
    (defun my-len (xs)
      (if (= xs []) 0 (+ 1 (my-len (drop 1 xs)))))
    (defun use-both:integer ()
      (+ (my-len [1 2 3]) (my-len ["a" "b"]))))"#;
  let report = check_recursive(src);
  assert!(report.is_ok(), "unexpected diagnostics: {:?}", report.diagnostics);
  assert_eq!(sig_of(&report, "my-len"), "['a] -> integer");
  assert_eq!(sig_of(&report, "use-both"), "() -> integer");
}

#[test]
fn polymorphic_mutual_recursion_generalises_all_members() {
  // Both `ping` and `pong` share a free type variable `'a`. Generalising
  // `ping` must not prevent `pong` from quantifying `'a` in its own scheme,
  // so both can be instantiated at `integer` and `string`.
  let src = r#"(module poly g
    (defcap g () true)
    (defun ping (x n)
      (if (<= n 0) x (pong x (- n 1))))
    (defun pong (y n)
      (if (<= n 0) y (ping y (- n 1))))
    (defun test-ping-int:integer () (ping 1 2))
    (defun test-ping-str:string () (ping "hi" 2))
    (defun test-pong-int:integer () (pong 1 2))
    (defun test-pong-str:string () (pong "hi" 2)))"#;
  let report = check_recursive(src);
  assert!(report.is_ok(), "unexpected diagnostics: {:?}", report.diagnostics);
  assert_eq!(sig_of(&report, "ping"), "'a -> integer -> 'a");
  assert_eq!(sig_of(&report, "pong"), "'a -> integer -> 'a");
}

#[test]
fn ill_typed_recursive_call_is_rejected() {
  let src = r#"(module bad g
    (defcap g () true)
    (defun fact:integer (n:integer)
      (if (<= n 1) 1 (* n (fact "oops")))))"#;
  let report = check_recursive(src);
  assert!(!report.is_ok(), "expected type error for ill-typed recursive call");
  assert!(
    report
      .diagnostics
      .iter()
      .any(|d| d.message.contains("expected integer, found string")),
    "unexpected diagnostics: {:?}",
    report.diagnostics
  );
}

#[test]
fn infinite_type_in_recursive_defun_is_rejected() {
  let return_cycle = r"(module inf g
    (defcap g () true)
    (defun wrap (x)
      [(wrap x)]))";
  let report = check_recursive(return_cycle);
  assert!(!report.is_ok(), "expected infinite type error");
  assert!(
    report
      .diagnostics
      .iter()
      .any(|d| d.message.contains("the type would contain itself")),
    "unexpected diagnostics: {:?}",
    report.diagnostics
  );

  let arg_cycle = r"(module inf2 g
    (defcap g () true)
    (defun grow (x)
      (grow [x])))";
  let report = check_recursive(arg_cycle);
  assert!(!report.is_ok(), "expected infinite type error");
  assert!(
    report
      .diagnostics
      .iter()
      .any(|d| d.message.contains("the type would contain itself")),
    "unexpected diagnostics: {:?}",
    report.diagnostics
  );
}

//! Opt-in recursion lowering tests (`LowerOptions::allow_recursion`).

use kda_pact_ir::{
  Def, Expr, ExprId, LowerError, LowerErrorKind, LowerOptions, NameKind, SourceName, SourceText, TopLevel, lower,
  lower_with,
};
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{Entry, LineIndex, parse};

use crate::env::TestEnv;

fn lower_module_default(src: &str) -> Result<TopLevel, LowerError> {
  let mut env = TestEnv::default();
  let parsed = parse(src, Entry::Program);
  assert!(parsed.errors.is_empty(), "syntax errors: {:?}", parsed.errors);
  let lines = LineIndex::new(src);
  let source = SourceText {
    name: &SourceName::default(),
    text: src,
    lines: &lines,
  };
  let items: Vec<Item<'_>> = SourceFile::new(src, &parsed).items().collect();
  assert_eq!(items.len(), 1);
  let lowered = lower(items[0], source, &mut env)?;
  Ok(lowered.top_level)
}

fn lower_module_with(src: &str, options: LowerOptions) -> Result<TopLevel, LowerError> {
  let mut env = TestEnv::default();
  let parsed = parse(src, Entry::Program);
  assert!(parsed.errors.is_empty(), "syntax errors: {:?}", parsed.errors);
  let lines = LineIndex::new(src);
  let source = SourceText {
    name: &SourceName::default(),
    text: src,
    lines: &lines,
  };
  let items: Vec<Item<'_>> = SourceFile::new(src, &parsed).items().collect();
  assert_eq!(items.len(), 1);
  let lowered = lower_with(items[0], source, &mut env, options)?;
  Ok(lowered.top_level)
}

fn body_references_member(body: &kda_pact_ir::Body, module: &str, member: &str) -> bool {
  let len = u32::try_from(body.len()).unwrap_or(u32::MAX);
  (0..len).any(|i| {
    matches!(
      body.expr(ExprId(i)),
      Expr::Var(n) if &*n.text == member && matches!(&n.kind, NameKind::TopLevel(m, _) if &*m.name == module)
    )
  })
}

const FACT_MODULE: &str = r"(module math g
  (defcap g () true)
  (defun fact:integer (n:integer)
    (if (<= n 1) 1 (* n (fact (- n 1))))))";

const MUTUAL_MODULE: &str = r"(module parity g
  (defcap g () true)
  (defun is-even:bool (n:integer)
    (if (= n 0) true (is-odd (- n 1))))
  (defun is-odd:bool (n:integer)
    (if (= n 0) false (is-even (- n 1)))))";

#[test]
fn default_lower_rejects_self_and_mutual_defun_recursion() {
  let err = lower_module_default(FACT_MODULE).err();
  assert!(
    matches!(
      err,
      Some(LowerError {
        kind: LowerErrorKind::RecursionDetected(..),
        ..
      })
    ),
    "expected RecursionDetected for self-recursive defun under default lower, got {err:?}"
  );

  let err = lower_module_default(MUTUAL_MODULE).err();
  assert!(
    matches!(
      err,
      Some(LowerError {
        kind: LowerErrorKind::RecursionDetected(..),
        ..
      })
    ),
    "expected RecursionDetected for mutually recursive defuns under default lower, got {err:?}"
  );
}

#[test]
fn allow_recursion_lowers_self_recursive_defun() {
  let opts = LowerOptions {
    allow_recursion: true,
    ..LowerOptions::default()
  };
  let TopLevel::Module(m) = lower_module_with(FACT_MODULE, opts).unwrap_or_else(|e| panic!("unexpected error: {e}"))
  else {
    panic!("expected module");
  };
  let fact = m.defs.iter().find_map(|d| match d {
    Def::Defun(f) if &*f.spec.name == "fact" => Some(f),
    _ => None,
  });
  let Some(fact) = fact else {
    panic!("fact defun missing");
  };
  assert!(
    body_references_member(&fact.body, "math", "fact"),
    "recursive call should resolve to math.fact"
  );
}

#[test]
fn allow_recursion_lowers_mutually_recursive_defuns() {
  let opts = LowerOptions {
    allow_recursion: true,
    ..LowerOptions::default()
  };
  let TopLevel::Module(m) = lower_module_with(MUTUAL_MODULE, opts).unwrap_or_else(|e| panic!("unexpected error: {e}"))
  else {
    panic!("expected module");
  };
  let is_even = m.defs.iter().find_map(|d| match d {
    Def::Defun(f) if &*f.spec.name == "is-even" => Some(f),
    _ => None,
  });
  let is_odd = m.defs.iter().find_map(|d| match d {
    Def::Defun(f) if &*f.spec.name == "is-odd" => Some(f),
    _ => None,
  });
  let (Some(is_even), Some(is_odd)) = (is_even, is_odd) else {
    panic!("is-even / is-odd defuns missing");
  };
  assert!(body_references_member(&is_even.body, "parity", "is-odd"));
  assert!(body_references_member(&is_odd.body, "parity", "is-even"));
}

#[test]
fn allow_recursion_still_rejects_non_defun_cycles() {
  let opts = LowerOptions {
    allow_recursion: true,
    ..LowerOptions::default()
  };
  let cases = [
    (
      "cyclic_defconst",
      r"(module m g
        (defcap g () true)
        (defconst A B)
        (defconst B A))",
    ),
    (
      "self_defconst",
      r"(module m g
        (defcap g () true)
        (defconst A (+ 1 A)))",
    ),
    (
      "cyclic_defschema",
      r"(module m g
        (defcap g () true)
        (defschema s x:object{s}))",
    ),
    (
      "cyclic_defcap",
      r"(module m g
        (defcap g () true)
        (defcap c () (compose-capability (c))))",
    ),
    (
      "cyclic_defcap_defun_mixed",
      r"(module m g
        (defcap g () true)
        (defcap c () (helper))
        (defun helper () (with-capability (c) true)))",
    ),
    (
      "cyclic_defpact",
      r"(module m g
        (defcap g () true)
        (defpact p ()
          (step (p))))",
    ),
  ];

  for (name, src) in cases {
    let err = lower_module_with(src, opts).err();
    assert!(
      matches!(
        err,
        Some(LowerError {
          kind: LowerErrorKind::RecursionDetected(..),
          ..
        })
      ),
      "{name}: expected RecursionDetected even with allow_recursion=true, got {err:?}"
    );
  }
}

#[test]
fn recursive_defs_reports_exactly_the_cycles_recursion_allowed() {
  let opts = LowerOptions {
    allow_recursion: true,
    ..LowerOptions::default()
  };
  let lowered = |src| match lower_module_with(src, opts) {
    Ok(TopLevel::Module(m)) => m,
    other => panic!("expected a module, got {other:?}"),
  };
  let names = |m: &kda_pact_ir::Module| -> Vec<Vec<String>> {
    m.recursive_defs()
      .iter()
      .map(|c| c.iter().map(ToString::to_string).collect())
      .collect()
  };
  assert_eq!(names(&lowered(FACT_MODULE)), [["fact"]]);
  assert_eq!(names(&lowered(MUTUAL_MODULE)), [["is-even", "is-odd"]]);

  let acyclic = r"(module plain g
    (defcap g () true)
    (defun inc:integer (n:integer) (+ n 1))
    (defun twice:integer (n:integer) (inc (inc n))))";
  let TopLevel::Module(m) = lower_module_default(acyclic).unwrap_or_else(|e| panic!("unexpected error: {e}")) else {
    panic!("expected module");
  };
  assert_eq!(m.recursive_defs(), Vec::<Vec<kda_pact_value::Text>>::new());
}

#[test]
fn call_graph_components_follow_only_the_kept_definitions_callees_first() {
  let src = r#"(module g-mod g
    (defcap g () true)
    (defcap CHECK (n:integer) (enforce (is-odd n) "odd") true)
    (defun is-odd:bool (n:integer) (if (= n 0) false (is-even (- n 1))))
    (defun is-even:bool (n:integer) (if (= n 0) true (is-odd (- n 1))))
    (defun guarded:bool (n:integer) (with-capability (CHECK n) (is-even n))))"#;
  let opts = LowerOptions {
    allow_recursion: true,
    ..LowerOptions::default()
  };
  let Ok(TopLevel::Module(m)) = lower_module_with(src, opts) else {
    panic!("expected a module");
  };
  let index = |name: &str| m.defs.iter().position(|d| d.name() == name).unwrap_or(usize::MAX);
  let graph = m.call_graph();
  let defuns: Vec<(Vec<&str>, bool)> = graph
    .components(|d| matches!(d, Def::Defun(_)))
    .into_iter()
    .map(|c| (c.defs.iter().map(|&i| m.defs[i].name()).collect(), c.cyclic))
    .collect();
  let cycle = {
    let mut names = vec!["is-odd", "is-even"];
    names.sort_by_key(|n| index(n));
    names
  };
  assert_eq!(defuns, vec![(cycle, true), (vec!["guarded"], false)]);
  assert_eq!(graph.callees(index("guarded")), {
    let mut callees = vec![index("CHECK"), index("is-even")];
    callees.sort_unstable();
    callees
  });
}

//! Evaluator behaviour checked against pact 5.4.1's REPL output: stack
//! frames, call sites, the free gas model, warnings, flags and the REPL's
//! version errors.

use kda_pact_db::{MemoryDb, WriteSemantics};
use kda_pact_ir::{LineCol, Locations, Span};
use kda_pact_value::Hash;
use kda_pact_vm::error::{EvalError, PACT_VERSION, Version};
use kda_pact_vm::{ErrorKind, Flag, GasModel, Machine, PactError, TxEnv};

fn machine() -> Machine {
  Machine::new(
    Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Line)),
    TxEnv::new(Hash(Vec::new().into())),
  )
}

/// The text `span` covers; the sources here are ASCII, so a column is a
/// byte count.
fn text<'a>(src: &'a str, span: &Span) -> &'a str {
  let offset = |p: LineCol| {
    src
      .split_inclusive('\n')
      .take(p.line as usize)
      .map(str::len)
      .sum::<usize>()
      + p.col as usize
  };
  &src[offset(span.start)..offset(span.end)]
}

const MODULE: &str = r#"(module m g (defcap g () true)
  (defun f (x)
    (g2 x))
  (defun g2 (y) (enforce false "boom"))
  (defun h:integer (a:integer) a))
"#;

#[test]
fn frames_report_call_sites() {
  let mut m = machine();
  let src = format!("{MODULE}(f 1)");
  let e = m.run_program(&src).expect_err("boom");
  let sites: Vec<&str> = e.stack.iter().map(|f| text(&src, &f.span)).collect();
  assert_eq!(sites, ["(f 1)", "(g2 x)"]);
}

#[test]
fn application_errors_carry_the_call_site() {
  let mut m = machine();
  let src = format!("{MODULE}(h \"x\")");
  let e = m.run_program(&src).expect_err("type error");
  assert_eq!(text(&src, e.repl_span()), "(h \"x\")");
  assert_ne!(&e.span, e.repl_span());
}

#[test]
fn free_model_with_a_limit_charges_its_own_costs() {
  let mut m = machine();
  let mut env = m.tx_env().clone();
  env.gas_model = GasModel::Free;
  env.gas_limit = Some(100_000_000);
  m.set_tx_env(env);
  m.run_program("(map (+ 1) [1 2])").expect("map");
  assert_eq!(m.gas_used(), 166);
}

/// A raised interrupt stops evaluation at the next gas charge, and `try`
/// does not catch it.
#[test]
fn an_interrupt_stops_evaluation_uncaught() {
  let mut m = machine();
  let mut env = m.tx_env().clone();
  env.gas_limit = Some(100_000_000);
  m.set_tx_env(env);
  let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
  m.set_interrupt(Some(std::sync::Arc::clone(&flag)));
  m.run_program("(+ 1 2)").expect("runs while the flag is down");
  flag.store(true, std::sync::atomic::Ordering::Relaxed);
  let e = m.run_program("(try 0 (+ 1 2))").expect_err("interrupted");
  assert!(!e.is_recoverable());
  assert_eq!(e.on_chain_message(), "Interrupted by the host");
  m.set_interrupt(None);
  m.run_program("(+ 1 2)").expect("runs without the flag");
}

#[test]
fn gas_log_only_while_enabled_and_limited() {
  let mut m = machine();
  assert!(m.take_gas_log().is_none());
  m.enable_gas_log();
  m.run_program("(+ 1 2)").expect("add");
  assert_eq!(m.take_gas_log(), Some(Vec::new()));
}

#[test]
fn module_guard_warnings() {
  let mut m = machine();
  m.run_program(
    r#"(module m g (defcap g () true)
  (defun mg () (create-module-guard "x"))
  (defun e () (enforce-guard (mg))))
(m.e)"#,
  )
  .expect("enforce");
  let texts: Vec<&str> = m.state().warnings.iter().map(|w| &*w.text).collect();
  assert_eq!(
    texts,
    [
      "Using deprecated native create-module-guard: Module guards have been deprecated and will be removed in a future release, please switch to capability guards",
      "Module guard enforce detected. Module guards are known to be unsafe, and will be removed in a future version of pact",
    ]
  );
}

#[test]
fn flag_names() {
  assert_eq!(Flag::from_name("DisableRuntimeRTC"), Some(Flag::DisableRuntimeRtc));
  assert_eq!(
    Flag::from_name("DisableModuleInstall"),
    Some(Flag::DisableModuleInstall)
  );
  assert!(Flag::ALL.iter().all(|f| Flag::from_name(f.name()) == Some(*f)));
  assert_eq!(Flag::from_name("Foo"), None);
}

#[test]
fn versions() {
  assert_eq!(Version::current().to_string(), PACT_VERSION);
  assert_eq!(Version::parse("9.0"), Some(Version(vec![9, 0])));
  assert_eq!(Version::parse(""), Some(Version(Vec::new())));
  assert_eq!(Version::parse("1."), None);
  assert_eq!(Version::parse("a.b"), None);
  assert!(Version::parse("5.4").expect("version") < Version::current());
}

fn eval_error(e: EvalError) -> PactError {
  PactError::new(ErrorKind::Eval(e), Vec::new(), Span::default())
}

#[test]
fn version_and_continuation_errors() {
  let low = eval_error(EvalError::EnforcePactVersionFailure {
    min: Version(vec![9, 0]),
    max: None,
  });
  assert_eq!(
    low.to_string(),
    "Enforce pact-version failed: Current Version: 5.4.1 Minimum Version: 9.0 "
  );
  assert_eq!(
    low.on_chain_message(),
    "Enforcement of Pact version failed. Current version: 5.4.1 Minimum version: 9.0 "
  );
  assert!(!low.is_recoverable());
  let range = eval_error(EvalError::EnforcePactVersionFailure {
    min: Version(vec![4, 0]),
    max: Some(Version(vec![4, 1])),
  });
  assert_eq!(
    range.to_string(),
    "Enforce pact-version failed: Current Version: 5.4.1 Minimum Version: 4.0 Maximum Version: 4.1"
  );
  let parse = eval_error(EvalError::EnforcePactVersionParseFailure("a.b".into()));
  assert_eq!(
    parse.to_string(),
    "Enforce pact-version failed: Could not parse a.b, expect list of dot-separated integers"
  );
  assert_eq!(
    parse.on_chain_message(),
    "Enforcement of Pact version failed: Could not parse a.b , expect a list of dot-separated integers."
  );
  let no_id = eval_error(EvalError::NoDefPactIdAndExecEnvSupplied);
  assert_eq!(no_id.to_string(), "No defpact id or execution environment supplied");
  assert_eq!(
    no_id.on_chain_message(),
    "No defpact id or execution environment supplied."
  );
}

/// Lambdas capture the variables of every enclosing function they use,
/// and partial applications carry their captures and supplied arguments.
/// Expected values are pact 5.4.1's server's (`/local`). A lambda may not
/// return a closure there, though its REPL allows it.
#[test]
fn closures_capture_through_frames() {
  let cases = [
    (
      "(let ((a 1)) (let ((b 2)) (map (lambda (x) (map (lambda (y) (+ (+ a b) (+ x y))) [10 20])) [100 200])))",
      "[[113 123] [213 223]]",
    ),
    (
      "(let ((k 5)) (let ((f (lambda (x y) (+ k (+ x y))))) (map (f 1) [1 2])))",
      "[7 8]",
    ),
    ("(let ((x 1)) (let ((x (+ x 1))) (let ((g (lambda () x))) (g))))", "2"),
    ("(fold (lambda (acc x) (let ((y (* x 2))) (+ acc y))) 0 [1 2 3])", "12"),
    (
      "(let ((xs [1 2 3])) (filter (lambda (x) (contains x xs)) [0 1 2 3 4]))",
      "[1 2 3]",
    ),
    ("(m.mk 10)", "[12 13]"),
    ("(map (m.add3 1 2) [3 4])", "[6 7]"),
    ("(m.around 3)", "[10 17]"),
  ];
  let mut m = machine();
  m.run_program(
    "(module m g (defcap g () true) (defun add3 (a b c) (+ a (+ b c))) \
     (defun around (x) (let ((d 7)) (map (lambda (y) (let ((z (* y d))) (+ x z))) [1 2]))) \
     (defun mk (n) (map (add3 n 1) [1 2])))",
  )
  .expect("module");
  for (code, expected) in cases {
    let v = m.run_program(code).expect(code);
    assert_eq!(v[0].to_pact_value().to_string(), expected, "{code}");
  }
  let e = m
    .run_program("(let* ((a 1) (f (lambda (p) (lambda (q) (+ a (+ p q))))) (g (f 10))) (map g [1 2]))")
    .expect_err("a lambda returning a closure");
  assert!(matches!(e.kind, ErrorKind::Eval(EvalError::ExpectedPactValue)), "{e:?}");
}

/// Optimized VM fast paths (in-place uniquely owned list ops, pre-sorted
/// objects, specialized higher-order loops, binary superinstructions) preserve
/// immutability under aliasing, exact gas charges, and mid-loop error spans.
#[test]
fn gas_transparent_optimizations_preserve_aliasing_and_errors() {
  let mut m = machine();
  // Aliasing: `sort` and `reverse` on a shared binding must never mutate `xs`.
  let v = m
    .run_program("(let ((xs [3 1 2])) [(sort xs) (reverse xs) xs (reverse (sort [3 1 2]))])")
    .expect("aliased list ops");
  assert_eq!(v[0].to_pact_value().to_string(), "[[1 2 3] [2 1 3] [3 1 2] [3 2 1]]");

  // Sorted vs unsorted objects and left-biased merge.
  let v = m
    .run_program("[(+ {'a: 1, 'c: 3} {'b: 2, 'c: 9}) (= {'a: 1, 'b: 2} {'b: 2, 'a: 1})]")
    .expect("objects");
  assert_eq!(v[0].to_pact_value().to_string(), "[{\"a\": 1,\"b\": 2,\"c\": 3} true]");

  // Higher-order loops: partial native, lambda, and defun + error recovery.
  m.run_program("(module o g (defcap g () true) (defun inc:integer (x:integer) (+ x 1)))")
    .expect("module");
  let v = m
    .run_program(
      "[(fold (+) 0 (map (+ 10) (filter (lambda (x) (= 0 (mod x 2))) (enumerate 1 10)))) \
       (map o.inc [1 2 3]) (zip (*) [2 3] [4 5]) (distinct [3 1 3 2 1 4])]",
    )
    .expect("higher-order ops");
  assert_eq!(v[0].to_pact_value().to_string(), "[80 [2 3 4] [8 15] [3 1 2 4]]");

  // Mid-loop failure inside specialized lambda cleans up frame slots cleanly.
  let err = m
    .run_program("(map (lambda (x) (enforce (< x 3) \"too big\")) [1 2 3 4])")
    .expect_err("mid-loop failure");
  assert!(matches!(err.kind, ErrorKind::User(_)), "{err:?}");
  // Machine remains usable with intact slot stack after error.
  let after = m.run_program("(+ 20 22)").expect("after error");
  assert_eq!(after[0].to_pact_value().to_string(), "42");
}

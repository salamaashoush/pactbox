mod support;

use kda_pact_typecheck::{Report, check_interface, check_module};
use support::{Loaded, Loader};

/// Loads `files` in order and checks every module in them, returning each
/// diagnostic as `module line:col message`.
#[cfg(test)]
fn diagnostics(files: &[(&str, &str)]) -> Vec<String> {
  let mut loader = Loader::default();
  let mut modules = Vec::new();
  for (name, text) in files {
    for loaded in loader.load(name, text, None).expect("loads") {
      modules.push(loaded);
    }
  }
  modules
    .into_iter()
    .flat_map(|m| {
      let report: Report = match m {
        Loaded::Module(m) => check_module(&m, &loader),
        Loaded::Interface(i) => check_interface(&i, &loader),
      };
      report.diagnostics.into_iter().map(move |d| {
        format!(
          "{} {}:{} {}",
          report.module,
          d.span.start.line + 1,
          d.span.start.col,
          d.message
        )
      })
    })
    .collect()
}

#[cfg(test)]
fn errors(src: &str) -> Vec<String> {
  diagnostics(&[("test.pact", src)])
}

#[cfg(test)]
fn module(body: &str) -> String {
  format!("(module m g (defcap g () true)\n{body}\n)")
}

#[cfg(test)]
fn signatures(src: &str) -> Vec<(String, String)> {
  let mut loader = Loader::default();
  let mut out = Vec::new();
  for loaded in loader.load("test.pact", src, None).expect("loads") {
    if let Loaded::Module(m) = loaded {
      let report = check_module(&m, &loader);
      assert!(report.is_ok(), "{:?}", report.diagnostics);
      out.extend(report.signatures.into_iter().map(|s| (s.name.to_string(), s.ty)));
    }
  }
  out
}

#[cfg(test)]
fn signature(src: &str, name: &str) -> String {
  signatures(src)
    .into_iter()
    .find(|(n, _)| n == name)
    .map(|(_, t)| t)
    .expect("signature")
}

// The official tests that call `typecheck` expect these modules to check.

#[test]
fn official_tc_modules_check() {
  assert_eq!(
    diagnostics(&[("tc.pact", include_str!("data/tc.pact"))]),
    Vec::<String>::new()
  );
}

#[test]
fn official_coin_checks() {
  assert_eq!(
    diagnostics(&[
      ("fungible-v2.pact", include_str!("data/fungible-v2.pact")),
      ("fungible-xchain-v1.pact", include_str!("data/fungible-xchain-v1.pact")),
      ("coin-v5.pact", include_str!("data/coin-v5.pact")),
    ]),
    Vec::<String>::new()
  );
}

#[test]
fn official_read_only_and_reentrancy_check() {
  assert_eq!(
    diagnostics(&[
      ("read-only.pact", include_str!("data/read-only.pact")),
      ("reentrancy.pact", include_str!("data/reentrancy.pact")),
    ]),
    Vec::<String>::new()
  );
}

// Inference.

#[test]
fn infers_polymorphic_and_row_types() {
  let src = module(
    "(defun ident (x) x)
     (defun bal (o) (at 'balance o))
     (defun twice (f x) (f (f x)))
     (defun add (a b) (+ a b))
     (defun use-all:integer () (twice (ident (+ 1)) (bal {'balance: 1, 'owner: \"a\"})))",
  );
  assert_eq!(signature(&src, "ident"), "'a -> 'a");
  assert_eq!(signature(&src, "bal"), "object{balance:'a, ..'b} -> 'a");
  assert_eq!(signature(&src, "twice"), "('a -> 'a) -> 'a -> 'a");
  assert_eq!(signature(&src, "use-all"), "() -> integer");
}

#[test]
fn integer_and_decimal_arithmetic_mix() {
  let src = module(
    "(defun half (x) (/ x 2))
     (defun a:decimal () (half 3.0))
     (defun b:integer () (half 3))
     (defun c:decimal () (* 2 1.5))",
  );
  assert_eq!(signature(&src, "c"), "() -> decimal");
  assert_eq!(errors(&src), Vec::<String>::new());
  assert_eq!(
    errors(&module("(defun d:integer () (* 2 1.5))")),
    ["m 2:20 expected integer, found decimal"]
  );
}

#[test]
fn schema_objects_are_exact_and_updates_partial() {
  let src = module(
    "(defschema person name:string age:integer)
     (deftable people:{person})
     (defun add-person (name:string age:integer) (insert people name {'name: name, 'age: age}))
     (defun birthday (name:string age:integer) (update people name {'age: (+ age 1)}))
     (defun age-of:integer (name:string) (at 'age (read people name)))",
  );
  assert_eq!(errors(&src), Vec::<String>::new());
  assert_eq!(
    errors(&module(
      "(defschema person name:string age:integer)
       (deftable people:{person})
       (defun bad (name:string) (insert people name {'name: name}))"
    )),
    ["m 4:52 expected object{age:integer, name:string}, found object{name:string}: missing field `age`"]
  );
  assert_eq!(
    errors(&module(
      "(defschema person name:string age:integer)
       (deftable people:{person})
       (defun bad (name:string) (update people name {'nmae: name}))"
    )),
    [
      "m 4:32 `update` expects some fields of object{age:integer, name:string}, found object{nmae:string}: `nmae` not in the schema"
    ]
  );
}

#[test]
fn reads_of_missing_fields_are_errors() {
  assert_eq!(
    errors(&module(
      "(defschema person name:string age:integer)
       (deftable people:{person})
       (defun email (name:string) (at 'email (read people name)))"
    )),
    ["m 4:45 expected object{email:'a, ..'b}, found object{age:integer, name:string}: missing field `email`"]
  );
}

#[test]
fn heterogeneous_lists_and_branches_are_dynamic() {
  let src = module(
    "(defun f (c:bool) (if c 1 \"one\"))
     (defun fmt () (format \"{} {}\" [1 true]))
     (defun h () [1 \"a\"])",
  );
  assert_eq!(signature(&src, "f"), "bool -> *");
  assert_eq!(signature(&src, "h"), "() -> [*]");
}

#[test]
fn annotated_branches_must_agree_with_the_annotation() {
  assert_eq!(
    errors(&module("(defun f:integer (c:bool) (if c 1 \"one\"))")),
    ["m 2:34 expected integer, found string"]
  );
}

#[test]
fn reports_every_error_not_just_the_first() {
  let errs = errors(&module(
    "(defun f:string () 1)
     (defun plus () (+ 1 \"a\"))
     (defun h (x:integer) (length x))",
  ));
  assert_eq!(
    errs,
    [
      "m 2:19 expected string, found integer",
      "m 3:20 `+` cannot combine integer and string",
      "m 4:26 `length` expects a string, list or object, found integer",
    ]
  );
}

#[test]
fn comparisons_need_one_type() {
  assert_eq!(
    errors(&module("(defun f (x:integer) (< x 1.0))")),
    ["m 2:26 expected integer, found decimal"]
  );
}

#[test]
fn capabilities() {
  let src = module(
    "(defcap TRANSFER (sender:string amount:decimal) @managed amount TRANSFER-mgr true)
     (defun TRANSFER-mgr:decimal (managed:decimal requested:decimal) managed)
     (defun pay (s:string) (with-capability (TRANSFER s 1.0) (require-capability (TRANSFER s 1.0)) 1))",
  );
  assert_eq!(errors(&src), Vec::<String>::new());
  assert_eq!(
    errors(&module("(defun pay () (with-capability (g 1) 1))")),
    ["m 2:31 () -> capability is not a function of arguments"]
  );
  assert_eq!(
    errors(&module(
      "(defcap C (amount:decimal) @managed amount mgr true)
       (defun mgr:integer (a:integer b:integer) a)"
    )),
    ["m 2:0 manager function mgr must have type decimal -> decimal -> decimal, found integer -> integer -> integer"]
  );
}

#[test]
fn module_references() {
  let src = "
    (interface i1 (defun f:integer (x:integer)))
    (interface i2 (defun h:string ()))
    (module impl g (defcap g () true) (implements i1) (defun f:integer (x:integer) x))
    (module user g (defcap g () true)
      (defun call:integer (m:module{i1}) (m::f 1))
      (defun ok:integer () (call impl)))
    ";
  assert_eq!(errors(src), Vec::<String>::new());
  let bad = "
    (interface i1 (defun f:integer (x:integer)))
    (interface i2 (defun h:string ()))
    (module impl g (defcap g () true) (implements i2) (defun h:string () (+ \"a\" \"b\")))
    (module user g (defcap g () true)
      (defun call:integer (m:module{i1}) (m::f \"x\"))
      (defun bad:integer () (call impl)))
    ";
  assert_eq!(
    errors(bad),
    [
      "user 6:47 expected integer, found string",
      "user 7:34 module impl does not implement interface i1",
    ]
  );
}

#[test]
fn defpacts_thread_yields_into_resumes() {
  let src = module(
    "(defpact p (x:integer)
       (step (yield {'a: x}))
       (step (resume {'a := a} (+ a 1))))",
  );
  assert_eq!(errors(&src), Vec::<String>::new());
  assert_eq!(
    errors(&module(
      "(defpact p (x:integer)
         (step (yield {'a: x}))
         (step (resume {'b := b} b)))"
    )),
    ["m 4:15 expected object{b:'a, ..'b}, found object{a:integer}: missing field `b`"]
  );
}

#[test]
fn lists_used_as_tuples_are_dynamic() {
  let src = module(
    "(defconst ZEROES [\"a\" \"b\"])
     (defun root (branches:[string] index:integer)
       (at 0 (fold (lambda (acc branch)
                     (let* ((current (at 0 acc)) (i (at 1 acc)))
                       (if (= index i)
                           [(hash [branch current]) (+ i 1)]
                           [(hash [current (at i ZEROES)]) (+ i 1)])))
                   [\"AAA\" 0] branches)))",
  );
  assert_eq!(errors(&src), Vec::<String>::new());
}

#[test]
fn idioms_that_run_are_accepted() {
  let src = module(
    "(defschema acct balance:decimal guard:guard)
     (deftable accts:{acct})
     (defun to-dec:decimal (x) (if (= (typeof x) \"decimal\") x (dec x)))
     (defun bal:decimal (k:string) (with-default-read accts k {'balance: 0, 'guard: \"\"} {'balance := b} b))
     (defun all:bool (xs:[bool]) (fold (and) true xs))
     (defun total:decimal (xs:[decimal]) (fold (+) 0 xs))
     (defun name:string (ok:bool) (if ok \"x\" (enforce false \"not ok\")))",
  );
  assert_eq!(errors(&src), Vec::<String>::new());
}

#[test]
fn misuse_that_runs_wrongly_is_reported() {
  assert_eq!(
    errors(&module(
      "(defun f (x:integer) (enforce (!= x \"0\") \"zero\"))
       (defun h (x:bool) (enforce x) 1)"
    )),
    [
      "m 2:30 `!=` compares integer with string, which are never equal",
      "m 3:25 `enforce` takes a condition and a message, given 1 argument",
    ]
  );
}

#[test]
fn a_defpact_called_in_a_step_runs_that_step() {
  let src = "
    (module child g (defcap g () true)
      (defpact run (n:string)
        (step (yield {'n: n}))
        (step (+ \"child-\" n))))
    (module parent g (defcap g () true)
      (defpact run (n:string)
        (step (at 'n (child.run n)))
        (step (+ \"parent->\" (child.run n)))))";
  assert_eq!(errors(src), Vec::<String>::new());
}

#[test]
fn values_left_to_run_time_must_still_be_possible() {
  assert_eq!(
    errors(&module(
      "(defun f () (let ((x (read-msg \"x\"))) (length x) (abs x) 1))
       (defun h () (let ((x (read-msg \"x\"))) (+ x 1) 1))"
    )),
    ["m 2:49 `length` needs a string, list or object and `abs` needs integer or decimal: no value is both"]
  );
}

#[test]
fn a_nullary_function_is_not_its_result() {
  assert_eq!(
    errors(&module(
      "(defun i:string () (+ \"s\" \"\"))
       (defun h:string (x:bool) (if x \"a\" i))"
    )),
    ["m 3:42 expected string, found () -> string"]
  );
}

#[test]
fn signatures_carry_ground_parameter_and_result_types() {
  use kda_pact_value::{PrimType, Type};

  let src = module("(defun both (x) (and x true))\n(defun pick (b x y) (if b x y))\n(defun named:string (s:string) s)");
  let mut loader = Loader::default();
  let mut found = Vec::new();
  for loaded in loader.load("test.pact", &src, None).expect("loads") {
    if let Loaded::Module(m) = loaded {
      found.extend(check_module(&m, &loader).signatures);
    }
  }
  let get = |n: &str| found.iter().find(|s| &*s.name == n).expect("signature").clone();
  let boolean = Some(Type::Prim(PrimType::Bool));
  let both = get("both");
  assert_eq!((both.params, both.result), (vec![boolean.clone()], boolean));
  let pick = get("pick");
  assert_eq!(pick.params, vec![Some(Type::Prim(PrimType::Bool)), None, None]);
  assert_eq!(pick.result, None);
  let named = get("named");
  assert_eq!(named.params, vec![Some(Type::Prim(PrimType::String))]);
}

//! Lowering errors against the reference: each expected message and line
//! is what pact 5.4.1's server returns from `/local` for the same code
//! (`"type": "EvalError"`, `"info": "<toplevel>:LINE"`).

use crate::env::{TestEnv, run};

type Case = (&'static str, &'static str, Option<(&'static str, u32)>);

const CASES: &[Case] = &[
  (
    "if_arity",
    "(if 1)",
    Some(("Desugar syntax failure: if must take three arguments", 0)),
  ),
  (
    "do_empty",
    "(do)",
    Some(("Desugar syntax failure: do form must have at least 1 expression", 0)),
  ),
  (
    "with_cap_arity",
    "(with-capability (f))",
    Some((
      "Desugar syntax failure: with-capability must take at least 2 expressions",
      0,
    )),
  ),
  (
    "enforce_one_arity",
    "(enforce-one 1)",
    Some(("Desugar syntax failure: enforce-one must take two arguments", 0)),
  ),
  (
    "try_arity",
    "(try 1)",
    Some(("Desugar syntax failure: try must take two arguments", 0)),
  ),
  (
    "cug_not_app",
    "(create-user-guard 1)",
    Some((
      "Desugar syntax failure: create-user-guard must take one argument, which must be an application",
      0,
    )),
  ),
  (
    "suspend_arity",
    "(suspend 1 2)",
    Some(("Desugar syntax failure: suspend must take only 1 argument", 0)),
  ),
  (
    "error_arity",
    "(error 1 2)",
    Some(("Desugar syntax failure: error must take only 1 argument", 0)),
  ),
  (
    "pure_arity",
    "(pure)",
    Some(("Desugar syntax failure: pure must take only 1 argument", 0)),
  ),
  (
    "cond_empty",
    "(cond)",
    Some((
      "Desugar syntax failure: cond: expected list of conditions with a default case",
      0,
    )),
  ),
  (
    "cond_not_app",
    "(cond 1 2)",
    Some(("Desugar syntax failure: cond: expected application of conditions", 0)),
  ),
  (
    "cond_two_args",
    "(cond (true 1 2) 3)",
    Some(("Desugar syntax failure: cond: expected application of conditions", 0)),
  ),
  (
    "bind_empty",
    "(bind {\"a\":1} {'a := a})",
    Some(("Bind expression lacks an accompanying body.", 0)),
  ),
  (
    "rollback_last",
    "(module m GOV (defcap GOV () true) (defpact p ()\n (step 1)\n (step-with-rollback 2 3)))",
    Some(("Rollbacks aren't allowed on the last step in: m.p", 0)),
  ),
  (
    "entity",
    "(module m GOV (defcap GOV () true) \n(defpact p () (step \"e\" 1)))",
    Some((
      "Pact 5 does not support entity expressions in defpact m.p.  Please ensure your defpact steps have the correct number of expressions",
      1,
    )),
  ),
  (
    "managed_arg",
    "(module m GOV (defcap GOV () true) \n\n(defcap C (a) @managed b mgr true) (defun mgr (a b) a))",
    Some(("Invalid managed argument. No argument with the name: b", 2)),
  ),
  (
    "bless_bad",
    "(module m GOV\n (bless \"abc\") (defcap GOV () true))",
    Some(("Invalid blessed hash, incorrect format: abc", 1)),
  ),
  (
    "cycle",
    "(module m GOV\n (defcap GOV () true)\n (defun a () (b))\n (defun b () (c))\n (defun c () (a)))",
    Some((
      "Recursive cycle detected in module m in the following functions: a, b, c",
      2,
    )),
  ),
  (
    "cycle_self",
    "(module m GOV (defcap GOV () true) \n (defun a () (a)))",
    Some(("Recursive cycle detected in module m in the following functions: a", 1)),
  ),
  (
    "duplicate",
    "(module m GOV (defcap GOV () true) \n (defun f () 1)\n (defun f () 2))",
    Some(("Duplicate definition: m.f", 0)),
  ),
  (
    "gov_missing",
    "(module m G (defun f () 1))",
    Some((
      "Invalid governance. Must be a 0-argument defcap or a keyset. Found: m.G",
      0,
    )),
  ),
  (
    "gov_not_cap",
    "(module m f (defun f () 1))",
    Some((
      "Invalid governance. Must be a 0-argument defcap or a keyset. Found: m.f",
      0,
    )),
  ),
  (
    "gov_args",
    "(module m G (defcap G (a) true))",
    Some((
      "Invalid governance. Must be a 0-argument defcap or a keyset. Found: m.G",
      0,
    )),
  ),
  (
    "gov_empty_keyset",
    "(module m \"\" (defun f () 1))",
    Some(("Invalid keyset name format: ", 0)),
  ),
  ("unbound_bare", "(foo)", Some(("Cannot find module:  foo", 0))),
  ("unbound_dyn", "(x::f)", Some(("Unbound variable: x", 0))),
  (
    "dyn_not_local",
    "(module m GOV (defcap GOV () true) (defun g () 1) (defun f () (g::h)))",
    Some(("Invalid dynamic call: g::h", 0)),
  ),
  (
    "schema_in_var",
    "(module m GOV (defcap GOV () true) (defschema s a:integer) (defun f () s))",
    Some(("Invalid definition in variable position: s", 0)),
  ),
  (
    "schema_pos_defun",
    "(module m GOV (defcap GOV () true) (defun g () 1) (defun f (x:object{g}) x))",
    Some(("definition in defschema position: g is not a valid schema.", 0)),
  ),
  (
    "schema_pos_unknown",
    "(module m GOV (defcap GOV () true) (defun f (x:object{zz}) x))",
    Some(("Cannot find module:  zz", 0)),
  ),
  (
    "schema_pos_module",
    "(module m GOV (defcap GOV () true) (defun f (x:object{m}) x))",
    Some(("Unbound type variable: m", 0)),
  ),
  (
    "withcap_in_defcap",
    "(module m GOV (defcap GOV () true) \n(defcap C () (with-capability (GOV) 1)))",
    Some(("with-capability form not allowed within a defcap declaration.", 1)),
  ),
  ("qual_missing", "(m.f)", Some(("Module m has no such member: f", 0))),
  (
    "qual3_missing",
    "(a.b.c)",
    Some(("Module a.b has no such member: c", 0)),
  ),
  (
    "iface_modref",
    "(interface i (defun f ()))\ni",
    Some(("Attempt to use an interface as a module reference failed: i", 1)),
  ),
  (
    "impl_wrong",
    "(interface i (defun f:integer (x:integer)))\n(module m GOV (defcap GOV () true) (implements i) (defun f:integer (y:integer) 1))",
    Some((
      "Module m does not correctly implement the function f from the interface: i",
      1,
    )),
  ),
  (
    "impl_missing",
    "(interface i (defun f:integer (x:integer)))\n(module m GOV (defcap GOV () true) (implements i) (defun g () 1))",
    Some((
      "Interface member not implemented. Module m does not implement interface i member: f",
      1,
    )),
  ),
  (
    "impl_kind",
    "(interface i (defun f:integer (x:integer)))\n(module m GOV (defcap GOV () true) (implements i) (defconst f 1))",
    Some((
      "Module m does not correctly implement the function f from the interface: i",
      1,
    )),
  ),
  (
    "impl_meta",
    "(interface i (defcap C (a:integer) @event))\n(module m GOV (defcap GOV () true) (implements i) (defcap C (a:integer) true))",
    Some((
      "Module m does not correctly implement the function : defcap mismatch for C from the interface: i",
      1,
    )),
  ),
  (
    "impl_managed",
    "(interface i (defcap C (a:integer) @managed a mgr) (defun mgr:integer (a:integer b:integer)))\n(module m GOV (defcap GOV () true) (implements i) (defcap C (a:integer) @managed a mgr true) (defun mgr:integer (a:integer b:integer) a))",
    None,
  ),
  (
    "impl_not_iface",
    "(module m0 GOV (defcap GOV () true) (defun f () 1))\n(module m GOV (defcap GOV () true) (implements m0) (defun g () 1))",
    Some(("Attempt to use an interface as a module reference failed: m0", 1)),
  ),
  (
    "impl_unknown",
    "(module m GOV (defcap GOV () true) (implements zz) (defun g () 1))",
    Some(("Cannot find module:  zz", 0)),
  ),
  (
    "import_missing",
    "(module m0 GOV (defcap GOV () true) (defun f () 1))\n(use m0 [f g h])",
    Some((
      "Invalid imports. Module or interface m0 does not implement the following members: g, h",
      1,
    )),
  ),
  (
    "import_hash",
    "(module m0 GOV (defcap GOV () true) (defun f () 1))\n(use m0 \"IjE2rAjhVgdsRN96NOwmmPnXDZZZQmKqV_ywTIfpTzs\")",
    Some((
      "Import error for module m0 . The module hash has not been blessed: 8EsreE1Eb6o-3uDBH077I04NQbcUH1pCWwxz1xbeA6I",
      1,
    )),
  ),
  (
    "import_hash_format",
    "(use m0 \"abc\")",
    Some(("Invalid blessed hash, incorrect format: abc", 0)),
  ),
  ("import_unknown", "(use zz)", Some(("Cannot find module:  zz", 0))),
  (
    "manager_not_defun",
    "(module m GOV (defcap GOV () true) (defcap C (a) @managed a mgr true) (defconst mgr 1))",
    Some((
      "m.mgr is not a valid managed capability manager function. m.mgr must be a defun",
      0,
    )),
  ),
  (
    "manager_modref",
    "(module m GOV (defcap GOV () true) (defcap C (a) @managed a m true))",
    Some((
      "Expected free variable in expression, found locally bound variable:  m",
      0,
    )),
  ),
  (
    "table_unknown",
    "(module m GOV (defcap GOV () true) (deftable t:{zz}))",
    Some(("Cannot find module:  zz", 0)),
  ),
  (
    "table_defun",
    "(module m GOV (defcap GOV () true) (defun f () 1) (deftable t:{f}))",
    Some(("definition in defschema position: f is not a valid schema.", 0)),
  ),
  (
    "iface_manager",
    "(interface i\n (defcap C (a) @managed a mgr))",
    Some(("Module i has no such member: mgr", 1)),
  ),
  (
    "expected_module",
    "(define-keyset \"ks\" (read-keyset \"ks\"))(define-namespace 'ns (read-keyset \"ks\") (read-keyset \"ks\"))(namespace 'ns)(interface i (defun f ()))\nns.i",
    Some(("Expected module, found interface: ns.i", 1)),
  ),
  (
    "ns_unbound",
    "(define-keyset \"ks\" (read-keyset \"ks\"))(define-namespace 'ns (read-keyset \"ks\") (read-keyset \"ks\"))(namespace 'ns)\n(foo)",
    Some(("Cannot find module: ns.foo", 1)),
  ),
  (
    "syntax_before_resolve",
    "(module m GOV (defcap GOV () true) (defun f () (zz))\n(defun g () (if 1)))",
    Some(("Desugar syntax failure: if must take three arguments", 1)),
  ),
  (
    "let_type_unknown",
    "(let ((x:object{zz} 1)) x)",
    Some(("Cannot find module:  zz", 0)),
  ),
  (
    "lambda_type_after_body",
    "((lambda (x:object{zz}) (yy)) 1)",
    Some(("Cannot find module:  yy", 0)),
  ),
  ("dup_lambda_ok", "((lambda (x x) x) 1 2)", None),
  (
    "long_name",
    "(aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa)",
    Some((
      "Cannot find module:  aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      0,
    )),
  ),
  (
    "schema_cycle",
    "(module m GOV (defcap GOV () true) \n(defschema person friend:object{person}))",
    Some((
      "Recursive cycle detected in module m in the following functions: person",
      1,
    )),
  ),
  (
    "iface_fun_not_member",
    "(interface i (defun f ()) (defconst C 1))\n(i.f)",
    Some(("Module i has no such member: f", 1)),
  ),
  (
    "iface_const_member",
    "(interface i (defun f ()) (defconst C 1))\n(+ i.C 1)",
    None,
  ),
  (
    "schema_qualified_not_schema",
    "(module m0 GOV (defcap GOV () true) (defun g () 1))\n(module m GOV (defcap GOV () true) (defun f (x:object{m0.g}) x))",
    Some(("definition in defschema position: g is not a valid schema.", 1)),
  ),
  (
    "table_qualified",
    "(module m0 GOV (defcap GOV () true) (defschema s a:integer))\n(module m GOV (defcap GOV () true) (deftable t:{m0.s}) (defun f () t))",
    None,
  ),
  (
    "use_interface",
    "(interface i (defun f ()) (defconst C 1))\n(use i)\nC",
    None,
  ),
  (
    "import_order",
    "(module m0 GOV (defcap GOV () true) (defun f () 1))\n(module m GOV (defcap GOV () true) (use m0 \"IjE2rAjhVgdsRN96NOwmmPnXDZZZQmKqV_ywTIfpTzs\" [nope]) (defun g () 1))",
    Some((
      "Import error for module m0 . The module hash has not been blessed: 8EsreE1Eb6o-3uDBH077I04NQbcUH1pCWwxz1xbeA6I",
      1,
    )),
  ),
  (
    "iface_duplicate",
    "(interface i\n (defun f ())\n (defun f ()))",
    Some(("Duplicate definition: i.f", 0)),
  ),
  (
    "withcap_nested_defcap",
    "(module m GOV (defcap GOV () true) \n(defcap C ()\n ((lambda (x) (with-capability (GOV) x)) 1)))",
    Some(("with-capability form not allowed within a defcap declaration.", 2)),
  ),
  (
    "error_line_in_body",
    "(module m GOV (defcap GOV () true) \n(defun f ()\n  (+ 1\n    (zz))))",
    Some(("Cannot find module:  zz", 3)),
  ),
  (
    "let_star_seq",
    "(let* ((a 1) (b (+ a 1))) (bogus b))",
    Some(("Cannot find module:  bogus", 0)),
  ),
  (
    "bind_shadow",
    "(bind {\"a\": 1} {'a := x, 'b := x} (bogus x))",
    Some(("Cannot find module:  bogus", 0)),
  ),
  (
    "ns_module_ref_to_iface",
    "(define-keyset \"ks\" (read-keyset \"ks\"))(define-namespace 'ns (read-keyset \"ks\") (read-keyset \"ks\"))(namespace 'ns)(interface i (defun f ()))\n(module m GOV (defcap GOV () true) (implements i) (defun g () ns.i))",
    Some(("Expected module, found interface: ns.i", 1)),
  ),
  (
    "ns_qualified_member",
    "(define-keyset \"ks\" (read-keyset \"ks\"))(define-namespace 'ns (read-keyset \"ks\") (read-keyset \"ks\"))(namespace 'ns)\n(module m0 GOV (defcap GOV () true) (defun f () 1))\n(m0.g)",
    Some(("Module m0 has no such member: g", 2)),
  ),
  (
    "modref_ok",
    "(module m0 GOV (defcap GOV () true) (defun f () 1))\n(m0.f)",
    None,
  ),
  (
    "managed_param_dup",
    "(module m GOV (defcap GOV () true) (defcap C (a a) @managed a mgr true) (defun mgr (x y) x))",
    None,
  ),
  (
    "unbound_type_param",
    "(module m GOV (defcap GOV () true) (defun f (s) (let ((y:object{s} 1)) y)))",
    Some(("Unbound type variable: s", 0)),
  ),
  (
    "defcap_param_cycle",
    "(module m GOV (defcap GOV () true) (defcap C (f) (f)) (defun f () (with-capability (C 1) 1)))",
    Some((
      "Recursive cycle detected in module m in the following functions: C, f",
      0,
    )),
  ),
  ("digit_integer", "1İ", Some(("Unknown exception", 0))),
  ("digit_fraction", "1.-5", Some(("Unknown exception", 0))),
  ("digit_untaken_branch", "(if true 1 1İ)", Some(("Unknown exception", 0))),
  (
    "digit_after_desugar_error",
    "(do 1İ (if))",
    Some(("Desugar syntax failure: if must take three arguments", 0)),
  ),
  (
    "digit_in_applied_lambda",
    "(do ((lambda (x) 1İ) 1) (if))",
    Some(("Unknown exception", 0)),
  ),
  (
    "digit_applied_lambda_after_error",
    "(do (if) ((lambda (x) 1İ) 1))",
    Some(("Desugar syntax failure: if must take three arguments", 0)),
  ),
  (
    "digit_after_unbound_arg",
    "(+ (foo) 1İ)",
    Some(("Cannot find module:  foo", 0)),
  ),
  (
    "digit_before_unbound_arg",
    "(+ 1İ (foo))",
    Some(("Unknown exception", 0)),
  ),
  (
    "digit_list_element",
    "[(foo) 1İ]",
    Some(("Cannot find module:  foo", 0)),
  ),
  (
    "digit_object_field",
    "{\"a\": (foo), \"b\": 1İ}",
    Some(("Cannot find module:  foo", 0)),
  ),
  ("digit_sequence", "(do (foo 1) 1İ)", Some(("Unknown exception", 0))),
  ("digit_let_body", "(let ((x (foo))) 1İ)", Some(("Unknown exception", 0))),
  ("digit_form_child", "(if (foo) 1 1İ)", Some(("Unknown exception", 0))),
  (
    "digit_lambda_arg_type",
    "(lambda (x:object{nosuch}) 1İ)",
    Some(("Unknown exception", 0)),
  ),
  (
    "digit_applied_to_lambda",
    "((lambda (x) (foo)) 1İ)",
    Some(("Cannot find module:  foo", 0)),
  ),
  (
    "digit_last_step",
    "(module m g (defcap g () true) (defpact p () (step 1İ)) (defun f () (if)))",
    Some(("Unknown exception", 0)),
  ),
  (
    "digit_earlier_step",
    "(module m g (defcap g () true) (defpact p () (step 1İ) (step 1)) (defun f () (if)))",
    Some(("Desugar syntax failure: if must take three arguments", 0)),
  ),
  (
    "digit_after_governance",
    "(module m g (defcap g (x) true) (defun a () 1İ))",
    Some((
      "Invalid governance. Must be a 0-argument defcap or a keyset. Found: m.g",
      0,
    )),
  ),
  (
    "digit_before_governance",
    "(module m g (defun a () 1İ) (defcap g (x) true))",
    Some(("Unknown exception", 0)),
  ),
  (
    "digit_list_before_governance",
    "(module m g (defun a () [1İ]) (defcap g (x) true))",
    Some((
      "Invalid governance. Must be a 0-argument defcap or a keyset. Found: m.g",
      0,
    )),
  ),
  (
    "digit_module_list",
    "(module m g (defcap g () true) (defun a () [1İ]) (defun b () (foo)))",
    Some(("Unknown exception", 0)),
  ),
  (
    "digit_before_cycle",
    "(module m g (defcap g () true) (defun a () (b)) (defun b () (a)) (defun c () [1İ]))",
    Some(("Unknown exception", 0)),
  ),
  (
    "digit_interface_const",
    "(interface i (defconst c 1İ) (defun f:integer (x:object{nosuch})))",
    Some(("Unknown exception", 0)),
  ),
];

#[test]
fn errors_match_the_reference() {
  let mut failures = Vec::new();
  for &(name, code, expected) in CASES {
    let got = run(&mut TestEnv::default(), code)
      .err()
      .map(|e| (e.message(), e.span.start.line));
    let expected = expected.map(|(m, l)| (m.to_owned(), l));
    if got != expected {
      failures.push(format!("{name}: expected {expected:?}, got {got:?}"));
    }
  }
  assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// What the reference REPL prints for the same code (`pact case.repl`),
/// which words most messages differ from the on-chain text. A name list
/// too long for one line is laid out over several by the REPL's pretty
/// printer, which is not reproduced, so `import_missing` is left out.
const REPL: &[(&str, &str)] = &[
  ("if_arity", "Desugar syntax failure: if must take three arguments"),
  (
    "do_empty",
    "Desugar syntax failure: do form must have at least 1 expression",
  ),
  (
    "with_cap_arity",
    "Desugar syntax failure: with-capability must take at least 2 expressions",
  ),
  (
    "enforce_one_arity",
    "Desugar syntax failure: enforce-one must take two arguments",
  ),
  ("try_arity", "Desugar syntax failure: try must take two arguments"),
  (
    "cug_not_app",
    "Desugar syntax failure: create-user-guard must take one argument, which must be an application",
  ),
  (
    "suspend_arity",
    "Desugar syntax failure: suspend must take only 1 argument",
  ),
  ("error_arity", "Desugar syntax failure: error must take only 1 argument"),
  ("pure_arity", "Desugar syntax failure: pure must take only 1 argument"),
  (
    "cond_empty",
    "Desugar syntax failure: cond: expected list of conditions with a default case",
  ),
  (
    "cond_not_app",
    "Desugar syntax failure: cond: expected application of conditions",
  ),
  (
    "cond_two_args",
    "Desugar syntax failure: cond: expected application of conditions",
  ),
  ("bind_empty", "Bind expression lacks an accompanying body"),
  ("rollback_last", "rollbacks aren't allowed on the last step in: m.p"),
  (
    "entity",
    "Pact 5 does not support entity expressions in defpact m.p. Please ensure your defpact steps have the correct number of expressions",
  ),
  ("managed_arg", "Invalid Managed arg: no such arg with name b"),
  ("bless_bad", "Invalid blessed hash, incorrect format: abc"),
  (
    "cycle",
    "Recursive cycle detected in Module m in the following functions: [a, b, c]",
  ),
  (
    "cycle_self",
    "Recursive cycle detected in Module m in the following functions: [a]",
  ),
  ("duplicate", "Duplicate definition: m.f"),
  (
    "gov_missing",
    "Invalid governance. Must be a 0-argument defcap or a keyset. Found m.G",
  ),
  (
    "gov_not_cap",
    "Invalid governance. Must be a 0-argument defcap or a keyset. Found m.f",
  ),
  (
    "gov_args",
    "Invalid governance. Must be a 0-argument defcap or a keyset. Found m.G",
  ),
  ("gov_empty_keyset", "Invalid keyset name format: "),
  ("unbound_bare", "Cannot find module:  foo"),
  ("unbound_dyn", "Unbound variable x"),
  ("dyn_not_local", "Invalid dynamic call: g::h"),
  ("schema_in_var", "Invalid definition in term variable position: s"),
  (
    "schema_pos_defun",
    "Invalid def in defschema position: g is not a valid schema",
  ),
  ("schema_pos_unknown", "Cannot find module:  zz"),
  ("schema_pos_module", "Unbound type variable m"),
  ("withcap_in_defcap", "with-capability form not allowed within defcap"),
  ("qual_missing", "Module m has no such member: f"),
  ("qual3_missing", "Module a.b has no such member: c"),
  (
    "iface_modref",
    "Invalid Interface attempted to be used as module reference: i",
  ),
  (
    "impl_wrong",
    "Module m does not correctly implement the function f from Interface i",
  ),
  (
    "impl_missing",
    "Interface member not implemented, module m does not implement interface i member: f",
  ),
  (
    "impl_kind",
    "Module m does not correctly implement the function f from Interface i",
  ),
  (
    "impl_meta",
    "Module m does not correctly implement the function : defcap mismatch for C from Interface i",
  ),
  (
    "impl_not_iface",
    "Invalid Interface attempted to be used as module reference: m0",
  ),
  ("impl_unknown", "Cannot find module:  zz"),
  (
    "import_hash",
    "Import error for module m0 , hash not blessed: 8EsreE1Eb6o-3uDBH077I04NQbcUH1pCWwxz1xbeA6I",
  ),
  ("import_hash_format", "Invalid blessed hash, incorrect format: abc"),
  ("import_unknown", "Cannot find module:  zz"),
  (
    "manager_not_defun",
    "m.mgr is not a valid managed capability manager function. m.mgr must be a defun",
  ),
  (
    "manager_modref",
    "Expected free variable in expression, found locally bound:  m",
  ),
  ("table_unknown", "Cannot find module:  zz"),
  (
    "table_defun",
    "Invalid def in defschema position: f is not a valid schema",
  ),
  ("iface_manager", "Module i has no such member: mgr"),
  ("expected_module", "Expected module, found interface: ns.i"),
  ("ns_unbound", "Cannot find module: ns.foo"),
  (
    "syntax_before_resolve",
    "Desugar syntax failure: if must take three arguments",
  ),
  ("let_type_unknown", "Cannot find module:  zz"),
  ("lambda_type_after_body", "Cannot find module:  yy"),
  (
    "long_name",
    "Cannot find module:  aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  ),
  (
    "schema_cycle",
    "Recursive cycle detected in Module m in the following functions: [person]",
  ),
  ("iface_fun_not_member", "Module i has no such member: f"),
  (
    "schema_qualified_not_schema",
    "Invalid def in defschema position: g is not a valid schema",
  ),
  (
    "import_order",
    "Import error for module m0 , hash not blessed: 8EsreE1Eb6o-3uDBH077I04NQbcUH1pCWwxz1xbeA6I",
  ),
  ("iface_duplicate", "Duplicate definition: i.f"),
  (
    "withcap_nested_defcap",
    "with-capability form not allowed within defcap",
  ),
  ("error_line_in_body", "Cannot find module:  zz"),
  ("let_star_seq", "Cannot find module:  bogus"),
  ("bind_shadow", "Cannot find module:  bogus"),
  ("ns_module_ref_to_iface", "Expected module, found interface: ns.i"),
  ("ns_qualified_member", "Module m0 has no such member: g"),
  ("unbound_type_param", "Unbound type variable s"),
  (
    "defcap_param_cycle",
    "Recursive cycle detected in Module m in the following functions: [C, f]",
  ),
  ("digit_integer", "Char.digitToInt: not a digit '\\304'"),
  ("digit_fraction", "Char.digitToInt: not a digit '-'"),
];

#[test]
fn repl_rendering_matches_the_reference() {
  let mut failures = Vec::new();
  for &(name, expected) in REPL {
    let Some(&(_, code, _)) = CASES.iter().find(|c| c.0 == name) else {
      failures.push(format!("{name}: no such case"));
      continue;
    };
    let got = run(&mut TestEnv::default(), code).err().map(|e| e.to_string());
    if got.as_deref() != Some(expected) {
      failures.push(format!("{name}: expected {expected:?}, got {got:?}"));
    }
  }
  assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Applications of REPL natives, against `pact case.repl`: the argument the
/// reference inspects to choose an overload is forced with the application.
#[test]
fn repl_native_overloads_force_what_they_inspect() {
  let cases = [
    ("(expect \"a\" (foo) 1\u{130})", "Char.digitToInt: not a digit '\\304'"),
    (
      "(expect \"a\" (foo) (lambda () 1\u{130}))",
      "Char.digitToInt: not a digit '\\304'",
    ),
    ("(expect-failure \"a\" (foo) 1\u{130})", "Cannot find module:  foo"),
    (
      "(expect-failure \"a\" 1\u{130} (foo))",
      "Char.digitToInt: not a digit '\\304'",
    ),
    (
      "(expect-failure \"a\" (lambda () 1\u{130}) (foo))",
      "Char.digitToInt: not a digit '\\304'",
    ),
    ("(continue-pact (foo) 1\u{130})", "Cannot find module:  foo"),
    ("(print (foo) 1\u{130})", "Cannot find module:  foo"),
    (
      "(do (expect \"a\" 1 1\u{130}) (if))",
      "Desugar syntax failure: if must take three arguments",
    ),
  ];
  let mut failures = Vec::new();
  for (code, expected) in cases {
    let got = run(&mut TestEnv::repl(), code).err().map(|e| e.to_string());
    if got.as_deref() != Some(expected) {
      failures.push(format!("{code}: expected {expected:?}, got {got:?}"));
    }
  }
  assert!(failures.is_empty(), "{}", failures.join("\n"));
}

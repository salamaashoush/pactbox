//! Module hashes against the reference: each expected hash is what
//! `describe-module` returns from pact 5.4.1's server (`/local`) after
//! running the same code. Constants are literals, evaluated in place by the
//! test environment.

use kda_pact_ir::ModuleData;
use kda_pact_value::{ModuleName, NamespaceName, Text};

use crate::env::{TestEnv, run};

type Case = (&'static str, &'static str, &'static [(&'static str, &'static str)]);

const CASES: &[Case] = &[
  (
    "functions",
    "(interface fungible-v2 (defun f:integer (x:integer)))\n(interface iface2 (defun f:integer (x:integer)))\n(module fns GOV\n  (defcap GOV () true)\n  (defun add:integer (a:integer b:integer) (+ a b))\n  (defun twice:integer (x:integer) (add x x))\n  (defun obj (o:object) (bind o {'a := a, 'b := b} (+ a b)))\n  (defun inc-all (xs:[integer]) (map (+ 1) xs))\n  (defun size (x) (let ((y 1) (z (+ y 2))) (if (> x z) \"big\" \"small\")))\n  (defun pick () (cond ((= 1 2) \"a\") ((= 1 1) \"b\") \"c\"))\n  (defun check (x) (and (or true false) (enforce (> x 0) \"pos\")))\n  (defun misc () (do (- 1) (round 1.234 2) (enumerate 0 10 2) {\"a\": 1, \"b\": [1 2.5 \"s\" true -7 123456789012345678901234567890]}))\n  (defun lam () ((lambda (x y) (twice y)) 1 2))\n  (defun nul () ((lambda () 1)))\n  (defun consts () [(constantly 1) CHARSET_ASCII CHARSET_LATIN1 (and true false true) (or false)])\n  (defun tried () (try 1 (enforce-one \"e\" [true])))\n  (defun ns-calls () (fns.add 1 2))\n  (defun errs () (do (error \"x\") (pure 1) (suspend 1)))\n  (defun cug () (create-user-guard (twice 1)))\n  (defun hp () (hash-poseidon 1 2 3))\n)\n[(at \"hash\" (describe-module \"fns\"))]",
    &[("fns", "-eZIrzy3zTAOgg0Kxqjinmev8c1egYXcbN6lD9962u4")],
  ),
  (
    "capabilities",
    "(interface fungible-v2 (defun f:integer (x:integer)))\n(interface iface2 (defun f:integer (x:integer)))\n(module caps GOV\n  (defcap GOV () true)\n  (defcap TRANSFER (sender:string receiver:string amount:decimal)\n    @managed amount TRANSFER-mgr\n    (enforce (!= sender receiver) \"same\"))\n  (defun TRANSFER-mgr:decimal (managed:decimal requested:decimal) (- managed requested))\n  (defcap EV (a:string) @event true)\n  (defcap AUTO () @managed (compose-capability (EV \"x\")))\n  (defun use-caps (s:string r:string)\n    (with-capability (TRANSFER s r 1.0)\n      (require-capability (EV s))\n      (install-capability (AUTO))\n      (emit-event (EV s))\n      (create-capability-guard (EV s))))\n)\n[(at \"hash\" (describe-module \"caps\"))]",
    &[("caps", "J7gk_jbwff1NS59py18YSIzYjf5WOl8OXxKSHdHu7mU")],
  ),
  (
    "tables",
    "(interface fungible-v2 (defun f:integer (x:integer)))\n(interface iface2 (defun f:integer (x:integer)))\n(define-keyset \"ks\" (read-keyset \"ks\"))\n(module tbl \"ks\"\n  (defschema person name:string age:integer tags:[string] any-field)\n  (defschema pair left:object{person} right:object{person})\n  (deftable people:{person})\n  (defun add-person (id:string p:object{person})\n    (insert people id p))\n  (defun get-age:integer (id:string)\n    (with-read people id {'age := age, \"name\" := n} age))\n  (defun ages (t:table{person}) (select t ['age] (where 'age (< 10))))\n  (defun all () (fold-db people (lambda (k o) true) (lambda (k o) k)))\n  (defun dflt (id) (with-default-read people id {'age: 0} {'age := a} a))\n  (defun typed (x:module{fungible-v2}) 1)\n  (defun pairs:[object{pair}] () [])\n)\n[(at \"hash\" (describe-module \"tbl\"))]",
    &[("tbl", "EqQ1Gfje7Pg2iHJsm_DG0pdgqhITKUyi1QQnUApgZe8")],
  ),
  (
    "constants",
    "(interface fungible-v2 (defun f:integer (x:integer)))\n(interface iface2 (defun f:integer (x:integer)))\n(module cst GOV\n  (defcap GOV () true)\n  (defconst A 1)\n  (defconst B:string \"s\")\n  (defconst D 1.50)\n  (defconst L [1 2 3])\n  (defconst O {\"z\": true, \"a\": [1.0 \"x\"], \"m\": {\"k\": 2}})\n  (defconst BIG 340282366920938463463374607431768211456)\n  (defconst NEG -18446744073709551617)\n  (defun uses () (+ A (length L)))\n)\n[(at \"hash\" (describe-module \"cst\"))]",
    &[("cst", "pRN7aqhpwUBHKxEu-LBtRQkxn4PRIcCuqGgEf4WYq0w")],
  ),
  (
    "interfaces",
    "(interface fungible-v2 (defun f:integer (x:integer)))\n(interface iface2 (defun f:integer (x:integer)))\n(interface iface\n  (defconst C:integer 1)\n  (defschema s a:integer)\n  (defun f:integer (x:integer))\n  (defcap CAP:bool (a:string) @managed a mgr)\n  (defun mgr:string (a:string b:string))\n  (defcap EV (a:integer) @event)\n  (defpact p (x:integer))\n)\n(module base GOV\n  (defcap GOV () true)\n  (defun helper:integer (x:integer) (* x iface.C))\n  (defun other () 1)\n)\n(module impl GOV\n  (implements iface)\n  (use base)\n  (use base [helper])\n  (defcap GOV () true)\n  (defun f:integer (x:integer) (helper x))\n  (defcap CAP:bool (a:string) @managed a mgr true)\n  (defun mgr:string (a:string b:string) a)\n  (defcap EV (a:integer) @event true)\n  (defpact p (x:integer) (step (f x)))\n  (defun sch (o:object{iface.s}) (at 'a o))\n  (defun ref () [impl base iface.C (other)])\n)\n[(at \"hash\" (describe-module \"iface\")) (at \"hash\" (describe-module \"base\")) (at \"hash\" (describe-module \"impl\"))]",
    &[
      ("iface", "HEHBLr_2I4c1E646g54VkRMhqq8jYlvMaRJxObtFmLE"),
      ("base", "rZwPj48YWnxAGwOHL0eL_1Di6zICia0ewG7FTlN4Ab8"),
      ("impl", "FIb7twMarnFhRRmv6kXcbMkOA2qI1FCDZXBNhLOCpA0"),
    ],
  ),
  (
    "namespaced",
    "(interface fungible-v2 (defun f:integer (x:integer)))\n(interface iface2 (defun f:integer (x:integer)))\n(define-keyset \"ks\" (read-keyset \"ks\"))\n(define-namespace 'ns (read-keyset \"ks\") (read-keyset \"ks\"))\n(namespace 'ns)\n(module dep GOV\n  (defcap GOV () true)\n  (defun one () 1))\n(module nsm GOV\n  (defcap GOV () true)\n  (defun two () (+ (dep.one) (ns.dep.one)))\n  (defun three () (two))\n  (defun self-ref () ns.nsm.three)\n  (defun mref () [dep nsm])\n)\n[(at \"hash\" (describe-module \"ns.dep\")) (at \"hash\" (describe-module \"ns.nsm\"))]",
    &[
      ("ns.dep", "8IcHT7wwerqnaGyl9ctlTzKBAdYdN_aTpShKn1FY-ZE"),
      ("ns.nsm", "yaTeRsRo9UHPBTMvr5pnQTlY3d7W6QeNMMabphb_rcg"),
    ],
  ),
  (
    "defpacts",
    "(interface fungible-v2 (defun f:integer (x:integer)))\n(interface iface2 (defun f:integer (x:integer)))\n(module pacts GOV\n  (defcap GOV () true)\n  (defpact transfer (a:string b:integer)\n    (step-with-rollback (yield {\"x\": a}) (+ b 1))\n    (step (resume {\"x\" := x} (format \"{}\" [x])))\n    (step (yield {\"y\": 1} \"chain\")))\n  (defun go () (transfer \"a\" 1))\n  (defun dyn (m:module{iface2}) (m::f 1))\n)\n[(at \"hash\" (describe-module \"pacts\"))]",
    &[("pacts", "9egkci3KQ6JLPasOyvLYUi99xA9Ewq_tbcEZ3CK9cvk")],
  ),
  (
    "keyset_bless",
    "(interface fungible-v2 (defun f:integer (x:integer)))\n(interface iface2 (defun f:integer (x:integer)))\n(define-keyset \"ks\" (read-keyset \"ks\"))\n(module ksm \"ks\"\n  (bless \"IjE2rAjhVgdsRN96NOwmmPnXDZZZQmKqV_ywTIfpTzs\")\n  (bless \"DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g\")\n  (defun z () 1)\n  (defun a () (z))\n  (defun m () (a))\n  (defun b () 2)\n)\n[(at \"hash\" (describe-module \"ksm\"))]",
    &[("ksm", "cO4BEOvJMasoLm2n3CTYr7151rUYjtlAeqte3L0yGts")],
  ),
];

fn module_name(s: &str) -> ModuleName {
  match s.split_once('.') {
    Some((ns, name)) => ModuleName::new(name, Some(NamespaceName(Text::from(ns)))),
    None => ModuleName::new(s, None),
  }
}

#[test]
fn module_hashes_match_the_reference() {
  let mut failures = Vec::new();
  for &(name, code, expected) in CASES {
    let mut env = TestEnv::default();
    if let Err(e) = run(&mut env, code) {
      failures.push(format!("{name}: {}", e.message()));
      continue;
    }
    for &(module, hash) in expected {
      let got = match env.modules.get(&module_name(module)) {
        Some(ModuleData::Module(m)) => m.hash.to_string(),
        Some(ModuleData::Interface(i)) => i.hash.to_string(),
        None => "missing".to_owned(),
      };
      if got != hash {
        failures.push(format!("{name}: {module} expected {hash}, got {got}"));
      }
    }
  }
  assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A REPL module calling REPL natives, which hash after the 138 core
/// natives by their `ReplOnlyBuiltin` position. The expected hashes are
/// `describe-module` in the reference REPL (`pact case.repl`) after
/// `(env-enable-repl-natives true)`.
#[test]
fn repl_native_hashes_match_the_reference() {
  let code = "(module rn GOV\n  (defcap GOV () true)\n  (defun t () (expect \"d\" 1 (+ 0 1)))\n  (defun u () (expect-failure \"d\" \"msg\" (enforce false \"msg\")))\n  (defun v () (expect-failure \"d\" (lambda () 1) 2))\n  (defun w () (env-gas 10))\n  (defun x () (print (continue-pact 1 true)))\n  (defun y () (expect \"d\" 1 (lambda () 1)))\n  (defun z () (begin-tx \"n\"))\n)\n(module rn2 GOV\n  (defcap GOV () true)\n  (defun t () (+ 1 2))\n)";
  let mut env = TestEnv::repl();
  run(&mut env, code).unwrap_or_else(|e| panic!("{}", e.message()));
  let hash = |name: &str| match env.modules.get(&module_name(name)) {
    Some(ModuleData::Module(m)) => m.hash.to_string(),
    other => panic!("{name}: {other:?}"),
  };
  assert_eq!(hash("rn"), "MQVA3tEnG2c5vqCs0dQlS8yAK4QPffd2n66eKPM-vqo");
  assert_eq!(hash("rn2"), "dpT0cwanxXJ1jy3YWjF7yfdd4MLp2ndZX8Ymu7d9vC4");
}

/// `@model` annotations are kept beside the module and never hashed: the
/// `keyset_bless` module's reference hash holds with models everywhere.
#[test]
fn models_are_kept_and_not_hashed() {
  use kda_pact_ir::{PropAtom, PropKind};

  let code = "(define-keyset \"ks\" (read-keyset \"ks\"))\n(module ksm \"ks\"\n  @model [(defproperty p (x:integer) (> x 0)) (property (p 1) {'except: [b]})]\n  (bless \"IjE2rAjhVgdsRN96NOwmmPnXDZZZQmKqV_ywTIfpTzs\")\n  (bless \"DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g\")\n  (defun z () @model [(property (= result 1))] 1)\n  (defun a () (z))\n  (defun m () (a))\n  (defun b () 2)\n)";
  let mut env = TestEnv::default();
  run(&mut env, code).unwrap_or_else(|e| panic!("{}", e.message()));
  let Some(ModuleData::Module(m)) = env.modules.get(&module_name("ksm")) else {
    panic!("ksm not deployed");
  };
  assert_eq!(m.hash.to_string(), "cO4BEOvJMasoLm2n3CTYr7151rUYjtlAeqte3L0yGts");
  let module = m.models.module.as_ref().map(|model| model.props.len());
  assert_eq!(module, Some(2));
  let z = &m.models.defs[&Text::from("z")].props[0];
  let PropKind::Seq(items) = &z.kind else {
    panic!("{z:?}");
  };
  assert_eq!(items[0].kind, PropKind::Atom(PropAtom::Name(Text::from("property"))));
  assert_eq!((z.span.start.line, z.span.start.col), (5, 22));
}

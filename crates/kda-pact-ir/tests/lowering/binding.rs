//! Namespace binding: each kind of site lowering rebinds, the recorded
//! byte ranges, and the check that the rewritten source lowers unbound to
//! the modules the binding produced.

use kda_pact_ir::bind::{Binding, Bound, Mismatch, Rebound, check, rewrite};
use kda_pact_ir::{LowerError, LowerErrorKind, ModuleData, SourceName, SourceText, TopLevel, lower};
use kda_pact_syntax::ast::SourceFile;
use kda_pact_syntax::{Entry, LineIndex, parse};
use kda_pact_value::{ModuleName, NamespaceName, Text};

use crate::env::{TestEnv, run};

/// Modules the bound sources depend on, in the namespaces the binding
/// moves them to; `home` holds the same modules under their home names.
const TARGET_DEPS: &str = r"
(namespace 'n_kip)
(interface iface (defun f:integer (x:integer)) (defschema info id:string))
(namespace 'n_lib)
(module helper G (defcap G () true) (defun two:integer () 2))
";

fn ns(name: &str) -> NamespaceName {
  NamespaceName(Text::from(name))
}

fn binding() -> Binding {
  let mut b = Binding::new();
  b.bind(ns("kip"), ns("n_kip"), [Text::from("iface")]);
  b.bind(
    ns("lib"),
    ns("n_lib"),
    [Text::from("admin"), Text::from("helper"), Text::from("user")],
  );
  b
}

fn env_with(deps: &str) -> TestEnv {
  let mut env = TestEnv::default();
  run(&mut env, deps).unwrap_or_else(|e| panic!("deps: {}", e.message()));
  env.namespace = None;
  env
}

/// Each form lowered under `binding` and committed, with the sites it
/// recorded.
fn lower_bound(env: &mut TestEnv, binding: &Binding, src: &str) -> Result<(Vec<TopLevel>, Vec<Rebound>), LowerError> {
  let parsed = parse(src, Entry::Repl);
  assert!(parsed.errors.is_empty(), "syntax errors: {:?}", parsed.errors);
  let lines = LineIndex::new(src);
  let name = SourceName::default();
  let mut forms = Vec::new();
  let mut sites = Vec::new();
  for item in SourceFile::new(src, &parsed).items() {
    let source = SourceText {
      name: &name,
      text: src,
      lines: &lines,
    };
    let mut bound = Bound {
      env: &mut *env,
      binding,
    };
    let lowered = lower(item, source, &mut bound)?;
    sites.extend(lowered.rebound);
    forms.push(env.commit(lowered.top_level));
  }
  Ok((forms, sites))
}

/// The bound forms, the rewritten source, and the rewritten source's forms
/// lowered unbound in a fresh environment with the same dependencies.
struct Proof {
  sites: Vec<Rebound>,
  emitted: String,
  result: Result<(), Mismatch>,
}

fn prove(src: &str) -> Proof {
  let binding = binding();
  let mut env = env_with(TARGET_DEPS);
  let (bound, sites) = lower_bound(&mut env, &binding, src).unwrap_or_else(|e| panic!("bound: {}", e.message()));
  let emitted = rewrite(src, &sites).unwrap_or_else(|e| panic!("{e}"));
  let mut fresh = env_with(TARGET_DEPS);
  let unbound = run(&mut fresh, &emitted).unwrap_or_else(|e| panic!("emitted: {}\n{emitted}", e.message()));
  assert_eq!(bound.len(), unbound.len());
  let result = bound.iter().zip(&unbound).try_for_each(|(b, u)| check(b, u));
  Proof { sites, emitted, result }
}

fn texts(sites: &[Rebound]) -> Vec<&str> {
  sites.iter().map(|s| &*s.text).collect()
}

#[test]
fn rebinds_qualified_names_imports_and_types() {
  let src = r"(namespace 'lib)
(module app G
  (defcap G () true)
  (implements kip.iface)
  (use kip.iface [info])
  (defun f:integer (x:integer) (+ x (lib.helper.two)))
  (defun info-of:object{kip.iface.info} (o:object{kip.iface.info}) o)
  (defun mods:[module{kip.iface}] (m:module{kip.iface}) [m])
)";
  let p = prove(src);
  assert_eq!(p.result, Ok(()));
  assert_eq!(
    texts(&p.sites),
    [
      "\"n_lib\"",
      "n_kip",
      "n_kip",
      "n_lib",
      "n_kip",
      "n_kip",
      "n_kip",
      "n_kip"
    ]
  );
  assert_eq!(
    p.emitted,
    r#"(namespace "n_lib")
(module app G
  (defcap G () true)
  (implements n_kip.iface)
  (use n_kip.iface [info])
  (defun f:integer (x:integer) (+ x (n_lib.helper.two)))
  (defun info-of:object{n_kip.iface.info} (o:object{n_kip.iface.info}) o)
  (defun mods:[module{n_kip.iface}] (m:module{n_kip.iface}) [m])
)"#
  );
}

#[test]
fn each_site_is_the_bytes_of_its_token() {
  let src = "(namespace 'lib)\n(module app G (defcap G () true) (defun f () (lib.helper.two)))";
  let p = prove(src);
  let starts: Vec<&str> = p.sites.iter().map(|s| &src[s.start as usize..s.end as usize]).collect();
  assert_eq!(starts, ["'lib", "lib"]);
}

#[test]
fn a_two_part_name_binds_only_when_read_as_namespace_and_module() {
  // `lib.helper` names module `helper` in `lib`: bound. `helper.two` is a
  // member of the module `helper`, which is not a namespace: untouched.
  let src = "(namespace 'lib)\n(module app G (defcap G () true) (defun m () lib.helper) (defun t () (helper.two)))";
  let p = prove(src);
  assert_eq!(p.result, Ok(()));
  assert_eq!(texts(&p.sites), ["\"n_lib\"", "n_lib"]);
  assert!(p.emitted.contains("(defun m () n_lib.helper)"));
  assert!(p.emitted.contains("(helper.two)"));
}

#[test]
fn a_root_module_named_like_a_home_namespace_keeps_its_members() {
  let deps = format!("(module kip G (defcap G () true) (defun iface () 1))\n{TARGET_DEPS}");
  let mut env = env_with(&deps);
  env.namespace = Some(ns("n_lib"));
  let (_, sites) = lower_bound(
    &mut env,
    &binding(),
    "(module app G (defcap G () true) (defun f () (kip.iface)))",
  )
  .unwrap_or_else(|e| panic!("{}", e.message()));
  assert_eq!(sites, []);
}

#[test]
fn keyset_literals_and_governance_rebind_when_declared() {
  let src = r#"(namespace 'lib)
(module app "lib.admin"
  (defconst USER:string "lib.user")
  (defconst NS:string "lib")
  (defconst OTHER:string "library.user")
  (defun g () (enforce-keyset "lib.user"))
)"#;
  let p = prove(src);
  assert_eq!(p.result, Ok(()));
  assert_eq!(
    texts(&p.sites),
    [
      "\"n_lib\"",
      "\"n_lib.admin\"",
      "\"n_lib.user\"",
      "\"n_lib\"",
      "\"n_lib.user\""
    ]
  );
  assert!(p.emitted.contains("\"library.user\""));
}

#[test]
fn an_undeclared_name_in_a_bound_namespace_is_an_error_at_the_literal() {
  let mut env = env_with(TARGET_DEPS);
  let src = "(namespace 'lib)\n(module app G (defcap G () true)\n  (defconst X \"lib.secret\"))";
  let e = lower_bound(&mut env, &binding(), src)
    .err()
    .unwrap_or_else(|| panic!("lowered"));
  assert_eq!(
    e.kind,
    LowerErrorKind::UndeclaredBoundName {
      namespace: ns("lib"),
      literal: Text::from("lib.secret"),
    }
  );
  assert_eq!((e.span.start.line, e.span.start.col), (2, 14));
}

#[test]
fn an_identity_binding_records_nothing() {
  let mut b = Binding::new();
  b.bind(ns("n_lib"), ns("n_lib"), [Text::from("admin")]);
  let mut env = env_with(TARGET_DEPS);
  let src = "(namespace 'n_lib)\n(module app \"n_lib.admin\" (defun f () (n_lib.helper.two)))";
  let (_, sites) = lower_bound(&mut env, &b, src).unwrap_or_else(|e| panic!("{}", e.message()));
  assert_eq!(sites, []);
  assert_eq!(rewrite(src, &sites).as_deref(), Ok(src));
}

#[test]
fn a_dropped_site_is_caught_by_the_check() {
  let binding = binding();
  let src =
    "(namespace 'lib)\n(module app G (defcap G () true) (defconst U \"lib.user\") (defun f () (lib.helper.two)))";
  let mut env = env_with(TARGET_DEPS);
  let (bound, mut sites) = lower_bound(&mut env, &binding, src).unwrap_or_else(|e| panic!("{}", e.message()));
  sites.retain(|s| &*s.text != "\"n_lib.user\"");
  let emitted = rewrite(src, &sites).unwrap_or_else(|e| panic!("{e}"));
  let unbound = run(&mut env_with(TARGET_DEPS), &emitted).unwrap_or_else(|e| panic!("{}", e.message()));
  let Some(TopLevel::Module(m)) = bound.get(1) else {
    panic!("no module")
  };
  let mismatch = check(&bound[1], &unbound[1]).err().unwrap_or_else(|| panic!("passed"));
  assert_eq!(mismatch.bound.0, m.name);
  assert_eq!(mismatch.emitted.as_ref().map(|e| &e.0), Some(&m.name));
  assert_ne!(mismatch.emitted.map(|e| e.1), Some(mismatch.bound.1));
}

#[test]
fn a_form_lowering_to_another_module_is_a_mismatch() {
  let mut env = env_with(TARGET_DEPS);
  let forms = run(
    &mut env,
    "(module a G (defcap G () true))\n(module b G (defcap G () true))",
  )
  .unwrap_or_else(|e| panic!("{}", e.message()));
  let e = check(&forms[0], &forms[1]).err().unwrap_or_else(|| panic!("passed"));
  assert_eq!(e.bound.0, ModuleName::new("a", None));
  assert_eq!(e.emitted.map(|e| e.0), Some(ModuleName::new("b", None)));
}

#[test]
fn overlapping_sites_are_refused() {
  let site = |start, end, text: &str| Rebound {
    start,
    end,
    text: Text::from(text),
  };
  assert_eq!(
    rewrite("abcdef", &[site(1, 3, "X"), site(1, 3, "X")]).as_deref(),
    Ok("aXdef")
  );
  assert!(rewrite("abcdef", &[site(1, 3, "X"), site(2, 4, "Y")]).is_err());
  assert!(rewrite("abcdef", &[site(1, 3, "X"), site(1, 3, "Y")]).is_err());
  assert!(rewrite("abc", &[site(2, 9, "X")]).is_err());
}

#[test]
fn bound_modules_carry_target_names() {
  let mut env = env_with(TARGET_DEPS);
  let (forms, _) = lower_bound(
    &mut env,
    &binding(),
    "(namespace 'lib)\n(module app G (defcap G () true) (implements kip.iface) (defun f:integer (x:integer) x))",
  )
  .unwrap_or_else(|e| panic!("{}", e.message()));
  let Some(TopLevel::Module(m)) = forms.get(1) else {
    panic!("no module")
  };
  assert_eq!(m.name, ModuleName::new("app", Some(ns("n_lib"))));
  assert_eq!(m.implements, [ModuleName::new("iface", Some(ns("n_kip")))]);
  assert!(matches!(env.modules.get(&m.name), Some(ModuleData::Module(_))));
}

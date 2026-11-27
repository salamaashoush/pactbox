//! Binding real libraries into principal namespaces and deploying them as
//! a chain would: marmalade-v2 (`kda-community/marmalade` at `0404eb7`,
//! in the reference checkout) with its `kip` interfaces, over the
//! `util` modules mainnet stores (`pact-corpus` at
//! `1cf5550`, chain 0). Each form is lowered under the binding, its
//! recorded sites rewritten, the rewritten form lowered again unbound and
//! checked, and only the rewritten text is run, under Chainweb's namespace
//! policy (`ns.validate`) and `RequireKeysetNs`.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kda_pact_db::{ExecutionMode, MemoryDb, WriteSemantics};
use kda_pact_ir::bind::{Binding, Bound, Mismatch, Rebound, check, rewrite};
use kda_pact_ir::{Locations, LowerErrorKind, ModuleData, SourceName, SourceText, lower};
use kda_pact_repl::check::{Host, analyze, bind_file};
use kda_pact_syntax::ast::SourceFile;
use kda_pact_syntax::{Entry, LineIndex, parse};
use kda_pact_value::{Hash, ModuleHash, ModuleName, NamespaceName, PactValue, QualifiedName, Text};
use kda_pact_vm::{CompileValue, ErrorKind, Flag, Machine, NamespacePolicy, PactError, TxEnv};

const MARMALADE_KEY: &str = "d1c8a1b2a9f0e3d4c5b6a7980f1e2d3c4b5a69788f7e6d5c4b3a291807f6e5d4";
const KIP_KEY: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";
const UTIL_KEY: &str = "f0e1d2c3b4a5968778695a4b3c2d1e0ff0e1d2c3b4a5968778695a4b3c2d1e0f";

fn read(path: &Path) -> String {
  std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn marmalade(refs: &Path, file: &str) -> String {
  read(&refs.join("marmalade/pact").join(file))
}

fn corpus(refs: &Path, file: &str) -> String {
  read(&refs.join("pact-corpus/0/latest").join(file))
}

fn genesis(file: &str) -> String {
  read(
    &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
      .join("../kda-pact-network/genesis/development/pact")
      .join(file),
  )
}

fn ns(name: &str) -> NamespaceName {
  NamespaceName(Text::from(name))
}

fn fail(e: &PactError) -> String {
  format!("{} at {:?}", e.on_chain_message(), e.span)
}

/// The value of a Pact expression.
fn value(m: &mut Machine, code: &str) -> PactValue {
  match m.run_program(code).map_err(|e| fail(&e)).as_deref() {
    Ok([CompileValue::Value(v)]) => v.clone(),
    other => panic!("{code}: {other:?}"),
  }
}

fn keyset(key: &str) -> String {
  format!("{{\"keys\": [\"{key}\"], \"pred\": \"keys-all\"}}")
}

/// A chain as Chainweb's development genesis leaves it, as far as these
/// libraries need: `fungible-v2`, coin and `ns` at root, then namespaces decided
/// by `ns.validate` and keysets required to be namespaced.
fn chain() -> Machine {
  let mut m = Machine::new(
    Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)),
    TxEnv::new(Hash(Vec::new().into())),
  );
  // `pact/genesis/ns-v2.yaml`'s data.
  let operator = keyset(MARMALADE_KEY);
  let data = value(
    &mut m,
    &format!(
      "{{\"ns-admin-keyset\": {operator}, \"ns-operate-keyset\": {operator}, \"ns-genesis-keyset\": {{\"keys\": [], \"pred\": \"=\"}}}}"
    ),
  );
  let mut env = m.tx_env().clone();
  env.data = data;
  m.set_tx_env(env);
  for file in [
    "coin-contract/v2/fungible-v2.pact",
    "coin-contract/v4/fungible-xchain-v1.pact",
    "coin-contract/coin-install.pact",
    "namespaces/ns-install.pact",
  ] {
    in_tx(&mut m, |m| m.run_program(&genesis(file)).map(drop)).unwrap_or_else(|e| panic!("{file}: {e}"));
  }
  let mut env = m.tx_env().clone();
  env.flags = env.flags.with(Flag::RequireKeysetNs);
  env.namespace_policy = NamespacePolicy::Smart {
    allow_root: false,
    manager: QualifiedName {
      name: Text::from("validate"),
      module: ModuleName::new("ns", None),
    },
  };
  m.set_tx_env(env);
  m
}

fn in_tx<T>(m: &mut Machine, run: impl FnOnce(&mut Machine) -> Result<T, Box<PactError>>) -> Result<T, String> {
  m.reset_state();
  m.db_mut()
    .begin_tx(ExecutionMode::Transactional)
    .map_err(|e| format!("{e:?}"))?;
  match run(m) {
    Ok(v) => {
      m.db_mut().commit_tx().map_err(|e| format!("{e:?}"))?;
      Ok(v)
    },
    Err(e) => {
      let _ = m.db_mut().rollback_tx();
      Err(fail(&e))
    },
  }
}

fn sign_with(m: &mut Machine, keys: &[&str], data: PactValue) {
  let mut env = m.tx_env().clone();
  env.signers = keys.iter().map(|k| (Text::from(*k), Vec::new())).collect();
  env.data = data;
  m.set_tx_env(env);
}

/// Defines the principal namespace of the single-key keyset `key`, as
/// `ns.validate` allows anyone holding the key to.
fn principal(m: &mut Machine, key: &str) -> NamespaceName {
  let data = value(m, &format!("{{\"ks\": {}}}", keyset(key)));
  sign_with(m, &[key], data);
  let name = in_tx(m, |m| {
    m.run_program(
      "(let ((ks (read-keyset 'ks))) (define-namespace (ns.create-principal-namespace ks) ks ks) (ns.create-principal-namespace ks))",
    )
  })
  .unwrap_or_else(|e| panic!("principal namespace: {e}"));
  match name.as_slice() {
    [CompileValue::Value(PactValue::String(s))] => ns(s),
    other => panic!("{other:?}"),
  }
}

/// What deploying a file sent and installed.
struct Deployed {
  emitted: String,
  sites: Vec<Rebound>,
  modules: Vec<(ModuleName, ModuleHash)>,
}

#[derive(Debug)]
enum DeployError {
  Pact(String),
  Lower(LowerErrorKind, u32),
  Mismatch(Mismatch),
}

impl fmt::Display for DeployError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Pact(e) => f.write_str(e),
      Self::Lower(kind, line) => write!(f, "line {line}: {kind:?}"),
      Self::Mismatch(m) => write!(f, "{m}"),
    }
  }
}

/// Deploys `text` form by form: lowered under `binding`, the form's sites
/// rewritten (less any whose replacement is `drop`), the rewritten form
/// lowered unbound and checked against the bound one, then run. Only
/// rewritten text reaches the chain.
fn deploy_form_by_form(
  m: &mut Machine,
  binding: &Binding,
  text: &str,
  drop: Option<&str>,
) -> Result<Deployed, DeployError> {
  let name = SourceName::default();
  let parsed = parse(text, Entry::Program);
  assert!(parsed.errors.is_empty(), "syntax errors: {:?}", parsed.errors);
  let lines = LineIndex::new(text);
  let source = SourceText {
    name: &name,
    text,
    lines: &lines,
  };
  let mut sites = Vec::new();
  let mut modules = Vec::new();
  for item in SourceFile::new(text, &parsed).items() {
    let bound = lower(item, source, &mut Bound { env: &mut *m, binding }).map_err(|e| match e.kind {
      ErrorKind::Lower(l) => DeployError::Lower(l.kind, l.span.start.line),
      _ => DeployError::Pact(fail(&e)),
    })?;
    let range = item.syntax().byte_range();
    let local: Vec<Rebound> = bound
      .rebound
      .iter()
      .filter(|s| drop != Some(&*s.text))
      .map(|s| Rebound {
        start: s.start - range.start,
        end: s.end - range.start,
        text: s.text.clone(),
      })
      .collect();
    sites.extend(bound.rebound.iter().filter(|s| drop != Some(&*s.text)).cloned());
    let form =
      rewrite(&text[range.start as usize..range.end as usize], &local).map_err(|e| DeployError::Pact(e.to_string()))?;
    let form_parse = parse(&form, Entry::Program);
    let form_lines = LineIndex::new(&form);
    let form_source = SourceText {
      name: &name,
      text: &form,
      lines: &form_lines,
    };
    let [emitted_item] = SourceFile::new(&form, &form_parse).items().collect::<Vec<_>>()[..] else {
      return Err(DeployError::Pact(format!("not one form: {form}")));
    };
    let unbound = lower(emitted_item, form_source, m).map_err(|e| DeployError::Pact(fail(&e)))?;
    check(&bound.top_level, &unbound.top_level).map_err(DeployError::Mismatch)?;
    match m
      .run_item(emitted_item, form_source)
      .map_err(|e| DeployError::Pact(fail(&e)))?
    {
      CompileValue::LoadedModule(n, h) | CompileValue::LoadedInterface(n, h) => modules.push((n, h)),
      _ => {},
    }
  }
  let emitted = rewrite(text, &sites).map_err(|e| DeployError::Pact(e.to_string()))?;
  Ok(Deployed {
    emitted,
    sites,
    modules,
  })
}

/// Deploys each file of one package in its own transaction, signed by
/// `key`, with the package's data.
fn deploy(m: &mut Machine, binding: &Binding, key: &str, data: &str, files: &[String]) -> Vec<Deployed> {
  let data = value(m, data);
  sign_with(m, &[key], data);
  files
    .iter()
    .map(|text| {
      let mut out = None;
      in_tx(m, |m| {
        out = Some(deploy_form_by_form(m, binding, text, None));
        Ok(())
      })
      .unwrap_or_else(|e| panic!("{e}"));
      match out {
        Some(Ok(d)) => d,
        Some(Err(e)) => panic!("{e}"),
        None => unreachable!("the transaction ran"),
      }
    })
    .collect()
}

const MARMALADE_MODULES: &[&str] = &[
  "ledger-v1",
  "ledger-v2",
  "sale-v2",
  "policy-manager",
  "ledger",
  "util-v1",
  "non-fungible-policy-v1",
  "royalty-policy-v1",
  "collection-policy-v1",
  "guard-policy-v1",
  "non-updatable-uri-policy-v1",
];

const KIP_MODULES: &[&str] = &[
  "account-protocols-v1",
  "token-manifest",
  "token-policy-v2",
  "updatable-uri-policy-v1",
  "poly-fungible-v3",
];

const UTIL_MODULES: &[&str] = &["fungible-util", "guards"];

struct Namespaces {
  marmalade: NamespaceName,
  kip: NamespaceName,
  util: NamespaceName,
}

fn binding_for(n: &Namespaces, admin_declared: bool) -> Binding {
  let names = |modules: &[&str]| modules.iter().map(|m| Text::from(*m)).collect::<Vec<_>>();
  let mut marmalade = names(MARMALADE_MODULES);
  if admin_declared {
    marmalade.push(Text::from("marmalade-contract-admin"));
  }
  let mut b = Binding::new();
  b.bind(ns("marmalade-v2"), n.marmalade.clone(), marmalade);
  b.bind(ns("kip"), n.kip.clone(), names(KIP_MODULES));
  b.bind(ns("util"), n.util.clone(), names(UTIL_MODULES));
  b
}

/// A chain with three principal namespaces and the `kip` and `util`
/// packages deployed into two of them.
fn with_dependencies(refs: &Path) -> (Machine, Namespaces, Vec<Deployed>) {
  let mut m = chain();
  let n = Namespaces {
    marmalade: principal(&mut m, MARMALADE_KEY),
    kip: principal(&mut m, KIP_KEY),
    util: principal(&mut m, UTIL_KEY),
  };
  let binding = binding_for(&n, true);
  let kip_data = format!("{{\"ns\": \"{}\", \"upgrade\": false}}", n.kip.0);
  let kip_files: Vec<String> = [
    "kip/account-protocols-v1.pact",
    "kip/manifest.pact",
    "kip/token-policy-v2.pact",
    "kip/updatable-uri-policy-v1.pact",
    "kip/poly-fungible-v3.pact",
  ]
  .iter()
  .map(|f| marmalade(refs, f))
  .collect();
  let mut deployed = deploy(&mut m, &binding, KIP_KEY, &kip_data, &kip_files);
  // Stored module code carries no `(namespace ...)` form: the deployer
  // selects the namespace before it.
  let util_data = format!("{{\"ns\": \"{}\"}}", n.util.0);
  let util_files: Vec<String> = ["util.fungible-util-10650267.pact", "util.guards-526026.pact"]
    .iter()
    .map(|f| format!("(namespace (read-msg 'ns))\n{}", corpus(refs, f)))
    .collect();
  deployed.extend(deploy(&mut m, &binding, UTIL_KEY, &util_data, &util_files));
  (m, n, deployed)
}

fn marmalade_files(refs: &Path) -> Vec<String> {
  [
    "marmalade-ns/ns-contract-admin.pact",
    "ledger/ledger.interface.pact",
    "ledger/ledger-v2.interface.pact",
    "policy-manager/sale.interface.pact",
    "policy-manager/policy-manager.pact",
    "ledger/ledger.pact",
    "marmalade-util/util-v1.pact",
    "concrete-policies/non-fungible-policy/non-fungible-policy-v1.pact",
    "concrete-policies/royalty-policy/royalty-policy-v1.pact",
    "concrete-policies/collection-policy/collection-policy-v1.pact",
    "concrete-policies/guard-policy/guard-policy-v1.pact",
    "concrete-policies/non-updatable-uri-policy/non-updatable-uri-policy-v1.pact",
    "policy-manager/manager-init.pact",
  ]
  .iter()
  .map(|f| marmalade(refs, f))
  .collect()
}

fn marmalade_data(n: &Namespaces) -> String {
  let target = &n.marmalade.0;
  format!(
    "{{\"ns\": \"{target}\", \"upgrade\": false, \"{target}.marmalade-contract-admin\": {}}}",
    keyset(MARMALADE_KEY)
  )
}

#[test]
fn marmalade_v2_deploys_into_principal_namespaces_from_rewritten_source() {
  let Some(refs) = kda_pact_conformance::refs("marmalade_v2_deploys_into_principal_namespaces_from_rewritten_source")
  else {
    return;
  };
  let (mut chain, n, deps) = with_dependencies(&refs);
  assert!(n.marmalade.0.starts_with("n_") && n.kip.0.starts_with("n_") && n.util.0.starts_with("n_"));
  let binding = binding_for(&n, true);
  let deployed = deploy(
    &mut chain,
    &binding,
    MARMALADE_KEY,
    &marmalade_data(&n),
    &marmalade_files(&refs),
  );

  let installed: Vec<String> = deps
    .iter()
    .chain(&deployed)
    .flat_map(|d| d.modules.iter().map(|(name, _)| name.to_string()))
    .collect();
  let expected: Vec<String> = KIP_MODULES
    .iter()
    .map(|x| format!("{}.{x}", n.kip.0))
    .chain(UTIL_MODULES.iter().map(|x| format!("{}.{x}", n.util.0)))
    .chain(MARMALADE_MODULES.iter().map(|x| format!("{}.{x}", n.marmalade.0)))
    .collect();
  assert_eq!(installed, expected);

  let ledger = &deployed[5];
  let (marm, kip, util) = (&n.marmalade.0, &n.kip.0, &n.util.0);
  for line in [
    format!("(implements {marm}.ledger-v2)"),
    format!("(implements {kip}.poly-fungible-v3)"),
    format!("(use {kip}.token-policy-v2 [token-info])"),
    format!("(use {util}.fungible-util)"),
    format!("(use {marm}.policy-manager)"),
    format!("(defconst ADMIN-KS:string \"{marm}.marmalade-contract-admin\")"),
    format!("policies:[module{{{kip}.token-policy-v2}}]"),
    format!("({marm}.policy-manager.enforce-init"),
  ] {
    assert!(ledger.emitted.contains(&line), "{line}");
  }
  assert_eq!(
    rewrite(&marmalade(&refs, "ledger/ledger.pact"), &ledger.sites).as_deref(),
    Ok(&*ledger.emitted)
  );

  // The rewritten modules run: a token id from the bound ledger.
  let id = in_tx(&mut chain, |m| {
    m.run_program(&format!(
      "({marm}.ledger.create-token-id {{'uri: \"u\", 'precision: 0, 'policies: []}} (keyset-ref-guard \"{marm}.marmalade-contract-admin\"))"
    ))
  })
  .unwrap_or_else(|e| panic!("{e}"));
  assert!(matches!(id.as_slice(), [CompileValue::Value(PactValue::String(token))] if token.starts_with("t:")));
}

#[test]
fn util_modules_from_mainnet_bind_only_their_kip_reference() {
  let Some(refs) = kda_pact_conformance::refs("util_modules_from_mainnet_bind_only_their_kip_reference") else {
    return;
  };
  let (_, n, deps) = with_dependencies(&refs);
  let util: Vec<&Deployed> = deps.iter().skip(KIP_MODULES.len()).collect();
  let sites: Vec<Vec<&str>> = util
    .iter()
    .map(|d| d.sites.iter().map(|s| &*s.text).collect())
    .collect();
  assert_eq!(sites, [vec![&*n.kip.0], vec![]]);
  assert!(
    util[0]
      .emitted
      .contains(&format!("(implements {}.account-protocols-v1)", n.kip.0))
  );
  assert_eq!(
    util[1].emitted,
    format!(
      "(namespace (read-msg 'ns))\n{}",
      corpus(&refs, "util.guards-526026.pact")
    )
  );
}

#[test]
fn an_undeclared_keyset_literal_stops_the_deploy_at_its_line() {
  let Some(refs) = kda_pact_conformance::refs("an_undeclared_keyset_literal_stops_the_deploy_at_its_line") else {
    return;
  };
  let (mut m, n, _) = with_dependencies(&refs);
  let data = value(&mut m, &marmalade_data(&n));
  sign_with(&mut m, &[MARMALADE_KEY], data);
  let full = binding_for(&n, true);
  let files = marmalade_files(&refs);
  for file in &files[..5] {
    in_tx(&mut m, |m| {
      deploy_form_by_form(m, &full, file, None)
        .map_err(|e| panic!("{e}"))
        .map(drop)
    })
    .unwrap_or_else(|e| panic!("{e}"));
  }
  let partial = binding_for(&n, false);
  let mut result = None;
  let _ = in_tx(&mut m, |m| {
    result = Some(deploy_form_by_form(m, &partial, &files[5], None));
    Ok(())
  });
  match result {
    Some(Err(DeployError::Lower(LowerErrorKind::UndeclaredBoundName { namespace, literal }, line))) => {
      assert_eq!(namespace, ns("marmalade-v2"));
      assert_eq!(&*literal, "marmalade-v2.marmalade-contract-admin");
      // `ledger.pact:54`, zero-based.
      assert_eq!(line, 53);
    },
    Some(Ok(_)) => panic!("deployed"),
    Some(Err(e)) => panic!("{e}"),
    None => unreachable!("the transaction ran"),
  }
}

#[test]
fn a_site_left_out_of_the_rewrite_is_refused_before_sending() {
  let Some(refs) = kda_pact_conformance::refs("a_site_left_out_of_the_rewrite_is_refused_before_sending") else {
    return;
  };
  let (mut m, n, _) = with_dependencies(&refs);
  let data = value(&mut m, &marmalade_data(&n));
  sign_with(&mut m, &[MARMALADE_KEY], data);
  let binding = binding_for(&n, true);
  let files = marmalade_files(&refs);
  for file in &files[..5] {
    in_tx(&mut m, |m| {
      deploy_form_by_form(m, &binding, file, None)
        .map_err(|e| panic!("{e}"))
        .map(drop)
    })
    .unwrap_or_else(|e| panic!("{e}"));
  }
  let admin = format!("\"{}.marmalade-contract-admin\"", n.marmalade.0);
  let mut result = None;
  let _ = in_tx(&mut m, |m| {
    result = Some(deploy_form_by_form(m, &binding, &files[5], Some(&admin)));
    Ok(())
  });
  let ledger = ModuleName::new("ledger", Some(n.marmalade.clone()));
  match result {
    Some(Err(DeployError::Mismatch(Mismatch { bound, emitted }))) => {
      assert_eq!(bound.0, ledger);
      assert_eq!(emitted.as_ref().map(|e| &e.0), Some(&ledger));
      assert_ne!(emitted.map(|e| e.1), Some(bound.1));
    },
    Some(Ok(_)) => panic!("deployed"),
    Some(Err(e)) => panic!("{e}"),
    None => unreachable!("the transaction ran"),
  }
  let stored = in_tx(&mut m, |m| m.run_program(&format!("(describe-module \"{ledger}\")"))).err();
  assert!(stored.is_some(), "the ledger must not be installed");
}

/// Modules for the checker's binding: the genesis root modules, lowered
/// once, then whatever each bound file installs.
#[derive(Default)]
struct Modules(BTreeMap<ModuleName, ModuleData>);

impl Host for Modules {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.0.get(name).cloned()
  }

  fn read(&self, _: &str) -> Option<Arc<str>> {
    None
  }
}

#[test]
fn the_checkers_binding_emits_what_the_vms_did() {
  let Some(refs) = kda_pact_conformance::refs("the_checkers_binding_emits_what_the_vms_did") else {
    return;
  };
  let (mut m, n, mut vm) = with_dependencies(&refs);
  let binding = binding_for(&n, true);
  vm.extend(deploy(
    &mut m,
    &binding,
    MARMALADE_KEY,
    &marmalade_data(&n),
    &marmalade_files(&refs),
  ));
  let mut host = Modules::default();
  for file in [
    "coin-contract/v2/fungible-v2.pact",
    "coin-contract/v4/fungible-xchain-v1.pact",
    "coin-contract/coin-install.pact",
  ] {
    for module in analyze(file, &genesis(file), &host).modules {
      host.0.insert(module.data.name().clone(), module.data);
    }
  }
  let kip = [
    "kip/account-protocols-v1.pact",
    "kip/manifest.pact",
    "kip/token-policy-v2.pact",
    "kip/updatable-uri-policy-v1.pact",
    "kip/poly-fungible-v3.pact",
  ]
  .map(|f| (n.kip.clone(), marmalade(&refs, f)));
  let util = ["util.fungible-util-10650267.pact", "util.guards-526026.pact"].map(|f| {
    (
      n.util.clone(),
      format!("(namespace (read-msg 'ns))\n{}", corpus(&refs, f)),
    )
  });
  let files = kip
    .into_iter()
    .chain(util)
    .chain(marmalade_files(&refs).into_iter().map(|f| (n.marmalade.clone(), f)));
  for ((namespace, text), vm) in files.zip(&vm) {
    let bound = bind_file("deploy.pact", &text, &host, Some(&namespace), &binding).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(bound.text, vm.emitted);
    assert_eq!(bound.rebound, vm.sites);
    for module in bound.modules {
      host.0.insert(module.name().clone(), module);
    }
  }
}

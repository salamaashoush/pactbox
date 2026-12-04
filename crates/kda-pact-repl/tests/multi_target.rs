//! Multi-target Pact REPL Phase 1 integration tests:
//! - `HostNatives::intercept_defun` via a mock `ReplTargetFactory`
//! - `env-target`, `env-witness`, `env-caller`, `env-init`, `deploy-contract`,
//!   `env-zk-mode`, `env-zk-verify`, `env-privacy-audit`, `env-ledger-state`,
//!   `zk-merkle-path`, `zk-audit`, `zk-stats`
//! - `expect-privacy-clean`, `expect-taint-error`, `expect-zk-constraints`
//! - Atomic rollback across `begin-tx`/`rollback-tx`/`expect-failure`/`expect-taint-error`
//! - `on_load_pact` (`Standard`, `RewriteSource`, `Handled`)
//! - `select::list_tests` / `test_runner` discovery for new `UnitKind`s
//! - Opt-in extended Pact syntax (`defcircuit`, `defledger`, `definit`, `defenum`, `u64`)
//!   vs strict Pact 5.4.1 default `ReplConfig`

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

use kda_pact_ir::LowerOptions;
use kda_pact_num::Integer;
use kda_pact_repl::select::{UnitKind, list_tests};
use kda_pact_repl::{
  AuditPolicy, AuditSummary, Capture, CircuitStats, Discard, Files, LoadAction, Repl, ReplConfig, ReplTargetFactory,
  ReplTargetRuntime, TargetErrorKind, TargetRuntimeError, TargetRuntimeOptions, TestOutcome, ZkExecMode, test_runner,
};
use kda_pact_syntax::ParseOptions;
use kda_pact_target::TargetId;
use kda_pact_value::{Field, FullyQualifiedName, ModuleName, Object, PactValue, Text};
use kda_pact_vm::{ChainData, Machine};

#[derive(Clone, Debug, Default)]
struct MockState {
  ledger: BTreeMap<String, i64>,
  witnesses: BTreeMap<String, PactValue>,
  deployed: BTreeMap<String, Vec<PactValue>>,
  caller: Option<String>,
  init_data: Option<PactValue>,
  last_block_height: u64,
  last_sender: String,
  last_keys: Vec<String>,
  last_data: Option<PactValue>,
  zk_mode: ZkExecMode,
  verify_zkir: bool,
  privacy_audit: AuditPolicy,
  intercepted_calls: Vec<String>,
}

#[derive(Debug)]
struct MockTargetRuntime {
  target: TargetId,
  state: MockState,
  tx_saved: Option<MockState>,
  snaps: Mutex<(u64, BTreeMap<u64, MockState>)>,
  load_mode: LoadMode,
  log: Arc<Mutex<Vec<String>>>,
}

#[derive(Clone, Copy, Debug, Default)]
enum LoadMode {
  #[default]
  Standard,
  Rewrite,
  HandledProxy,
}

#[derive(Debug, Default)]
struct MockTargetFactory {
  load_mode: LoadMode,
  log: Arc<Mutex<Vec<String>>>,
}

impl ReplTargetFactory for MockTargetFactory {
  fn create(&self, options: &TargetRuntimeOptions) -> Box<dyn ReplTargetRuntime> {
    if let Ok(mut log) = self.log.lock() {
      log.push(format!("create:{}", options.target));
    }
    Box::new(MockTargetRuntime {
      target: options.target.clone(),
      state: MockState {
        zk_mode: if options.zk_prove {
          ZkExecMode::Prove
        } else {
          ZkExecMode::Check
        },
        verify_zkir: options.verify_zkir,
        privacy_audit: options.privacy_audit,
        ..MockState::default()
      },
      tx_saved: None,
      snaps: Mutex::new((1, BTreeMap::new())),
      load_mode: self.load_mode,
      log: self.log.clone(),
    })
  }
}

impl ReplTargetRuntime for MockTargetRuntime {
  fn target_id(&self) -> &TargetId {
    &self.target
  }

  fn on_load_pact(&mut self, _m: &mut Machine, path: &str, source: &str) -> Result<LoadAction, TargetRuntimeError> {
    if let Ok(mut log) = self.log.lock() {
      log.push(format!("load:{path}"));
    }
    match self.load_mode {
      LoadMode::Standard => Ok(LoadAction::Standard),
      LoadMode::Rewrite => Ok(LoadAction::RewriteSource {
        source: source.replace("41", "42"),
        virtual_name: format!("rewritten/{path}"),
      }),
      LoadMode::HandledProxy => Ok(LoadAction::Handled {
        proxy_source: Some(
          "(module vault G (defcap G () true) (defun deposit:integer (amt:integer) 0) (defun leaky:integer () 0) (defun fail-after-mutate:integer (amt:integer) 0) (defun local-helper:integer (x:integer) (+ x 10)))".to_owned(),
        ),
        message: format!("Compiled {path} for {}", self.target),
      }),
    }
  }

  fn invoke_module_fn(
    &mut self,
    _m: &mut Machine,
    fqn: &FullyQualifiedName,
    args: &[PactValue],
  ) -> Option<Result<PactValue, TargetRuntimeError>> {
    let key = format!("{}.{}", fqn.module, fqn.name);
    if fqn.module.name.as_ref() != "vault" {
      return None;
    }
    match fqn.name.as_ref() {
      "deposit" => {
        self.state.intercepted_calls.push(key);
        let amt = match args {
          [PactValue::Integer(n)] => n.to_i64().unwrap_or(0),
          _ => {
            return Some(Err(TargetRuntimeError::new(
              TargetErrorKind::Execution,
              "deposit expects 1 integer argument",
            )));
          },
        };
        let bonus = match self.state.witnesses.get("bonus") {
          Some(PactValue::Integer(n)) => n.to_i64().unwrap_or(0),
          _ => 0,
        };
        let entry = self.state.ledger.entry("balance".to_owned()).or_insert(0);
        *entry += amt + bonus;
        Some(Ok(PactValue::Integer(Integer::from(*entry))))
      },
      "fail-after-mutate" => {
        self.state.intercepted_calls.push(key);
        let amt = match args {
          [PactValue::Integer(n)] => n.to_i64().unwrap_or(0),
          _ => 0,
        };
        *self.state.ledger.entry("balance".to_owned()).or_insert(0) += amt;
        Some(Err(TargetRuntimeError::new(
          TargetErrorKind::ConstraintFailed,
          "constraint unsatisfied after mutation",
        )))
      },
      "leaky" => {
        self.state.intercepted_calls.push(key);
        *self.state.ledger.entry("balance".to_owned()).or_insert(0) += 999;
        Some(Err(TargetRuntimeError::new(
          TargetErrorKind::TaintLeak,
          "private witness secret leaked to public return value",
        )))
      },
      // Leave `local-helper` and other defuns unintercepted to verify Pact VM fallback.
      _ => None,
    }
  }

  fn deploy_contract(
    &mut self,
    _m: &mut Machine,
    module: &ModuleName,
    args: &[PactValue],
  ) -> Result<PactValue, TargetRuntimeError> {
    let initial = match args.first() {
      Some(PactValue::Integer(n)) => n.to_i64().unwrap_or(0),
      _ => 0,
    };
    self.state.deployed.insert(module.to_string(), args.to_vec());
    self.state.ledger.insert("balance".to_owned(), initial);
    self.state.ledger.insert(
      "height".to_owned(),
      i64::try_from(self.state.last_block_height).unwrap_or(0),
    );
    Ok(PactValue::Object(Arc::new(Object::from_fields([
      (Field("module".into()), PactValue::String(module.to_string().into())),
      (Field("initial".into()), PactValue::Integer(Integer::from(initial))),
      (
        Field("caller".into()),
        PactValue::String(self.state.caller.clone().unwrap_or_default().into()),
      ),
    ]))))
  }

  fn set_witnesses(&mut self, values: &BTreeMap<String, PactValue>) -> Result<(), TargetRuntimeError> {
    self.state.witnesses.clone_from(values);
    Ok(())
  }

  fn clear_witnesses(&mut self) {
    self.state.witnesses.clear();
  }

  fn on_env_chain_data(&mut self, chain: &ChainData) -> Result<(), TargetRuntimeError> {
    self.state.last_block_height = chain.block_height;
    self.state.last_sender = chain.sender.to_string();
    Ok(())
  }

  fn on_env_data(&mut self, data: &PactValue) {
    self.state.last_data = Some(data.clone());
  }

  fn on_env_keys(&mut self, keys: &[Text]) {
    self.state.last_keys = keys.iter().map(ToString::to_string).collect();
  }

  fn set_caller(&mut self, caller_hex: &str) -> Result<(), TargetRuntimeError> {
    self.state.caller = Some(caller_hex.to_owned());
    Ok(())
  }

  fn set_init_data(&mut self, data: &PactValue) -> Result<(), TargetRuntimeError> {
    self.state.init_data = Some(data.clone());
    Ok(())
  }

  fn begin_tx(&mut self) {
    self.tx_saved = Some(self.state.clone());
  }

  fn commit_tx(&mut self) {
    self.tx_saved = None;
  }

  fn rollback_tx(&mut self) {
    if let Some(saved) = self.tx_saved.take() {
      self.state = saved;
    }
  }

  fn snapshot(&self) -> u64 {
    let Ok(mut guard) = self.snaps.lock() else {
      return 0;
    };
    let id = guard.0;
    guard.0 += 1;
    guard.1.insert(id, self.state.clone());
    id
  }

  fn revert_to(&mut self, snap: u64) {
    if let Ok(mut guard) = self.snaps.lock()
      && let Some(saved) = guard.1.remove(&snap)
    {
      self.state = saved;
    }
  }

  fn reset(&mut self) {
    self.state = MockState::default();
    self.tx_saved = None;
    if let Ok(mut guard) = self.snaps.lock() {
      guard.1.clear();
    }
  }

  fn set_zk_mode(&mut self, mode: ZkExecMode) -> Result<(), TargetRuntimeError> {
    self.state.zk_mode = mode;
    Ok(())
  }

  fn set_verify_zkir(&mut self, enabled: bool) -> Result<(), TargetRuntimeError> {
    self.state.verify_zkir = enabled;
    Ok(())
  }

  fn set_privacy_audit(&mut self, policy: AuditPolicy) -> Result<(), TargetRuntimeError> {
    self.state.privacy_audit = policy;
    Ok(())
  }

  fn read_ledger_state(&self, _module: &ModuleName, field: Option<&str>) -> Result<PactValue, TargetRuntimeError> {
    if let Some(name) = field {
      match self.state.ledger.get(name) {
        Some(v) => Ok(PactValue::Integer(Integer::from(*v))),
        None => Err(TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("unknown ledger field '{name}'"),
        )),
      }
    } else {
      let fields = self
        .state
        .ledger
        .iter()
        .map(|(k, v)| (Field(k.clone().into()), PactValue::Integer(Integer::from(*v))));
      Ok(PactValue::Object(Arc::new(Object::from_fields(fields))))
    }
  }

  fn merkle_path(
    &self,
    module: &ModuleName,
    field: &str,
    leaf: &PactValue,
    index: Option<u64>,
  ) -> Result<PactValue, TargetRuntimeError> {
    Ok(PactValue::Object(Arc::new(Object::from_fields([
      (Field("module".into()), PactValue::String(module.to_string().into())),
      (Field("field".into()), PactValue::String(field.into())),
      (Field("leaf".into()), leaf.clone()),
      (
        Field("index".into()),
        PactValue::Integer(Integer::from(i64::try_from(index.unwrap_or(0)).unwrap_or(0))),
      ),
    ]))))
  }

  fn audit_module(&self, module: &ModuleName, fn_name: Option<&str>) -> Result<AuditSummary, TargetRuntimeError> {
    let clean = fn_name != Some("leaky");
    let findings = if clean {
      Vec::new()
    } else {
      vec!["[zk-taint-leak] private witness flows to public return".to_owned()]
    };
    let raw = PactValue::Object(Arc::new(Object::from_fields([
      (Field("target".into()), PactValue::String(self.target.as_str().into())),
      (Field("module".into()), PactValue::String(module.to_string().into())),
      (Field("clean".into()), PactValue::Bool(clean)),
      (
        Field("findings".into()),
        PactValue::List(findings.iter().cloned().map(|s| PactValue::String(s.into())).collect()),
      ),
    ])));
    Ok(AuditSummary {
      target: self.target.to_string(),
      module: module.to_string(),
      clean,
      findings,
      raw,
    })
  }

  fn circuit_stats(&self, module: &ModuleName, fn_name: &str) -> Result<CircuitStats, TargetRuntimeError> {
    let count = match fn_name {
      "deposit" => 1200,
      "heavy" => 50_000,
      other => {
        return Err(TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("unknown circuit '{other}'"),
        ));
      },
    };
    let raw = PactValue::Object(Arc::new(Object::from_fields([
      (Field("target".into()), PactValue::String(self.target.as_str().into())),
      (Field("module".into()), PactValue::String(module.to_string().into())),
      (Field("circuit".into()), PactValue::String(fn_name.into())),
      (
        Field("constraints".into()),
        PactValue::Integer(Integer::from(i64::try_from(count).unwrap_or(0))),
      ),
    ])));
    Ok(CircuitStats {
      target: self.target.to_string(),
      module: module.to_string(),
      circuit: fn_name.to_owned(),
      constraint_or_instr_count: count,
      raw,
    })
  }
}

#[derive(Debug)]
struct MemFiles(BTreeMap<String, String>);

impl Files for MemFiles {
  fn read(&self, path: &str) -> io::Result<String> {
    self
      .0
      .get(path)
      .cloned()
      .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("missing virtual file: {path}")))
  }
}

#[test]
#[expect(
  clippy::too_many_lines,
  reason = "end-to-end mock target runtime integration test covering all target hooks"
)]
fn mock_target_runtime_intercepts_defuns_handles_tx_rollback_and_assertions() {
  let log = Arc::new(Mutex::new(Vec::new()));
  let factory = Arc::new(MockTargetFactory {
    load_mode: LoadMode::HandledProxy,
    log: log.clone(),
  });
  let files = Arc::new(MemFiles(BTreeMap::from([(
    "vault.pact".to_owned(),
    ";; placeholder handled by target runtime".to_owned(),
  )])));

  let config = ReplConfig {
    files,
    ..ReplConfig::default()
  }
  .with_target_options(TargetRuntimeOptions {
    target: TargetId::midnight(),
    ..TargetRuntimeOptions::default()
  })
  .with_target_factory(factory);

  let mut repl = Repl::new(config, Capture::default());

  let script = r#"
(expect "initial target is midnight" "midnight" (env-target))
(env-target "kadena-zk")
(expect "target switched" "kadena-zk" (env-target))
(env-target "midnight")

(env-zk-mode "prove")
(env-zk-verify true)
(env-privacy-audit "report")
(env-caller "0xdeadbeef")
(env-init {"seed": 7})
(env-chain-data {"block-height": 42, "sender": "alice"})
(env-data {"extra": 1})
(env-keys ["k1" "k2"])

(begin-tx "deploy")
(load "vault.pact")
(expect "deploy returns metadata"
  {"caller": "0xdeadbeef", "initial": 100, "module": "vault"}
  (deploy-contract "vault" [100]))
(expect "ledger initial balance" 100 (env-ledger-state "vault" "balance"))
(expect "ledger recorded block height" 42 (env-ledger-state "vault" "height"))
(expect "full ledger state object" {"balance": 100, "height": 42} (env-ledger-state "vault"))
(commit-tx)

(begin-tx "intercept-and-witness")
(env-witness {"bonus": 25})
(expect "intercepted deposit adds witness bonus" 175 (vault.deposit 50))
(expect "ledger updated to 175" 175 (env-ledger-state "vault" "balance"))
(env-witness {})
(expect "cleared witness bonus" 185 (vault.deposit 10))
(expect "unintercepted defun still runs in Pact VM" 15 (vault.local-helper 5))
(commit-tx)

(begin-tx "tx-rollback")
(expect "mutate inside uncommitted tx" 235 (vault.deposit 50))
(expect "balance visible before rollback" 235 (env-ledger-state "vault" "balance"))
(rollback-tx)
(expect "balance rolled back to 185" 185 (env-ledger-state "vault" "balance"))

(begin-tx "atomic-expect-failure-revert")
(expect-failure "constraint failure reverts target state" "constraint unsatisfied"
  (vault.fail-after-mutate 500))
(expect "balance unchanged after expect-failure" 185 (env-ledger-state "vault" "balance"))
(commit-tx)

(begin-tx "merkle-audit-stats-and-dsl")
(expect "merkle path default index"
  {"field": "notes", "index": 0, "leaf": "leaf-a", "module": "vault"}
  (zk-merkle-path "vault" "notes" "leaf-a"))
(expect "merkle path explicit index"
  {"field": "notes", "index": 3, "leaf": "leaf-b", "module": "vault"}
  (zk-merkle-path "vault" "notes" "leaf-b" 3))

(expect "zk-audit clean" true (at "clean" (zk-audit "vault")))
(expect "zk-audit leaky fn" false (at "clean" (zk-audit "vault" "leaky")))
(expect "zk-stats returns constraints" 1200 (at "constraints" (zk-stats "vault" "deposit")))

(expect-privacy-clean "vault")
(expect-taint-error "taint leak caught" (vault.leaky))
(expect-taint-error "taint leak matched" "secret leaked" (vault.leaky))
(expect "balance unchanged after expect-taint-error rollback" 185 (env-ledger-state "vault" "balance"))
(expect-zk-constraints "deposit within budget" "vault" "deposit" 2000)
(commit-tx)
"#;

  let res = repl.eval(script);
  assert!(res.is_ok(), "eval failed: {res:?}");
  assert!(repl.failures().is_empty(), "unexpected failures: {:?}", repl.failures());
  assert_eq!(repl.results().len(), 25);
  assert!(repl.results().iter().all(|r| r.outcome == TestOutcome::Passed));

  // Verify negative cases for the new expectation natives record Failed outcomes cleanly.
  let neg = repl.eval(
    r#"
(expect-privacy-clean "vault" "leaky")
(expect-taint-error "non-taint error fails expect-taint-error" (vault.fail-after-mutate 1))
(expect-zk-constraints "deposit exceeds tiny budget" "vault" "deposit" 100)
"#,
  );
  assert!(
    neg.is_ok(),
    "negative expectations should record failures, not abort: {neg:?}"
  );
  let failures = repl.failures();
  assert_eq!(failures.len(), 3, "expected 3 recorded failures, got: {failures:?}");
  assert_eq!(failures[0].native, "expect-privacy-clean");
  assert_eq!(failures[1].native, "expect-taint-error");
  assert_eq!(failures[2].native, "expect-zk-constraints");

  let recorded_log = log.lock().map(|g| g.clone()).unwrap_or_default();
  assert!(recorded_log.iter().any(|e| e == "create:midnight"));
  assert!(recorded_log.iter().any(|e| e == "create:kadena-zk"));
  assert!(recorded_log.iter().any(|e| e == "load:vault.pact"));
}

#[test]
fn on_load_pact_rewrite_source_evaluates_rewritten_code() {
  let factory = Arc::new(MockTargetFactory {
    load_mode: LoadMode::Rewrite,
    log: Arc::new(Mutex::new(Vec::new())),
  });
  let files = Arc::new(MemFiles(BTreeMap::from([(
    "m.pact".to_owned(),
    "(module m G (defcap G () true) (defun answer:integer () 41))".to_owned(),
  )])));
  let config = ReplConfig {
    files,
    ..ReplConfig::default()
  }
  .with_target_factory(factory);

  let mut repl = Repl::new(config, Discard);
  let res = repl.eval(
    r#"
(begin-tx)
(load "m.pact")
(expect "rewritten source returns 42" 42 (m.answer))
(commit-tx)
"#,
  );
  assert!(res.is_ok(), "{res:?}");
  assert!(repl.failures().is_empty(), "{:?}", repl.failures());
}

#[test]
fn extended_pact_syntax_requires_opt_in_and_default_stays_strict_pact_541() {
  const EXTENDED_MODULE: &str = r#"
(begin-tx "extended")
(module vote G
  (defcap G () true)
  (defenum phase open closed)
  (defledger tally:counter)
  (defledger current:phase)
  (definit (initial:u64)
    (ledger.inc tally initial)
    (ledger.set current phase.open))
  (defcircuit cast:u64 (choice:phase (witness weight:u64))
    (ledger.inc tally weight)
    (match choice
      (phase.open (ledger.read tally))
      (phase.closed 0))))
(commit-tx)
"#;

  // Default ReplConfig MUST remain strictly Pact 5.4.1 and reject extended syntax.
  let mut strict = Repl::new(ReplConfig::default(), Discard);
  let strict_res = strict.eval(EXTENDED_MODULE);
  assert!(
    strict_res.is_err(),
    "default ReplConfig must reject extended syntax (`defenum`/`defledger`/`definit`/`defcircuit`/`u64`)"
  );

  // With ParseOptions::extended() + LowerOptions::extended() and no target
  // runtime, the module runs on the VM, which is Kadena L1: a witness
  // parameter would be public there, so the module is refused.
  let ext_config = ReplConfig::default()
    .with_parse_options(ParseOptions::extended())
    .with_lower_options(LowerOptions::extended());
  let mut refused = Repl::new(ext_config.clone(), Discard);
  let Err(refusal) = refused.eval(EXTENDED_MODULE) else {
    panic!("a witness parameter loaded on the L1 VM");
  };
  assert!(
    refusal
      .to_string()
      .contains("`cast` has witness parameters `weight`, which target `kadena` would make public"),
    "{refusal}"
  );

  // Without the witness the REPL parses, lowers, installs, and stores the
  // module cleanly.
  let mut extended = Repl::new(ext_config, Discard);
  let ext_res = extended.eval(&EXTENDED_MODULE.replace("(witness weight:u64)", "weight:u64"));
  assert!(ext_res.is_ok(), "extended syntax should load cleanly: {ext_res:?}");

  let modules = extended.stored_modules();
  let Ok(modules) = modules else {
    panic!("stored_modules failed: {modules:?}");
  };
  let vote_mod = modules.iter().find(|(name, _)| name.name.as_ref() == "vote");
  assert!(vote_mod.is_some(), "expected `vote` module in DB: {modules:?}");
}

#[test]
fn the_l1_vm_refuses_proof_types_in_interfaces_and_top_level_forms() {
  let config = ReplConfig::default()
    .with_parse_options(ParseOptions::extended())
    .with_lower_options(LowerOptions::extended());
  for (form, refusal) in [
    (
      "(interface points (defun add:field (a:field)))",
      "parameter `a` of `add` has type `field`, which target `kadena` does not support",
    ),
    (
      "(let ((x:field 1)) x)",
      "`x` has type `field`, which target `kadena` does not support",
    ),
  ] {
    let mut repl = Repl::new(config.clone(), Discard);
    let Err(err) = repl.eval(form) else {
      panic!("the L1 VM ran {form}");
    };
    assert!(err.to_string().contains(refusal), "{form}: {err}");
  }
  let mut repl = Repl::new(config, Discard);
  let res = repl.eval("(interface amounts (defun add:u64 (a:u64)))\n(let ((x:u64 1)) x)");
  assert!(res.is_ok(), "{res:?}");
}

#[test]
fn test_discovery_and_runner_support_new_zk_assertion_unit_kinds() {
  let script = r#"
(begin-tx "zk-suite")
(expect-privacy-clean "vault")
(expect-taint-error "no leak" (vault.leaky))
(expect-zk-constraints "budget" "vault" "deposit" 2000)
(commit-tx)
"#;
  let units = list_tests("zk.repl", script);
  let summary: Vec<(Option<&str>, UnitKind)> = units.iter().map(|u| (u.path.as_deref(), u.kind)).collect();
  assert_eq!(
    summary,
    vec![
      (Some("zk-suite"), UnitKind::Transaction),
      (Some("zk-suite -> vault"), UnitKind::ExpectPrivacyClean),
      (Some("zk-suite -> no leak"), UnitKind::ExpectTaintError),
      (Some("zk-suite -> budget"), UnitKind::ExpectZkConstraints),
    ]
  );

  // Run through `test_runner::run_file` with a mock factory to verify end-to-end reporting.
  let factory = Arc::new(MockTargetFactory {
    load_mode: LoadMode::HandledProxy,
    log: Arc::new(Mutex::new(Vec::new())),
  });
  let files = Arc::new(MemFiles(BTreeMap::from([
    ("vault.pact".to_owned(), ";; proxy".to_owned()),
    (
      "zk.repl".to_owned(),
      format!("(begin-tx \"setup\")\n(load \"vault.pact\")\n(commit-tx)\n{script}"),
    ),
  ])));
  let config = ReplConfig {
    files,
    ..ReplConfig::default()
  }
  .with_target_factory(factory);

  let report = test_runner::run_file(Path::new("zk.repl"), config);
  assert!(report.passed(), "expected test_runner pass, got: {report:?}");
  assert_eq!(report.passed_count(), 3);
}

#[test]
fn static_privacy_audit_works_without_custom_target_factory() {
  let config = ReplConfig::default().with_zk_stdlib(true);
  let mut repl = Repl::new(config, Discard);
  let res = repl.eval(
    r#"
(begin-tx "mods")
(module clean-mod G
  @model [(target 'kadena-zk)]
  (defcap G () true)
  (defun reveal:integer ()
    @model [(zk)]
    (let ((s:integer (zk.witness "secret")))
      (zk.disclose (zk.commit s 1)))))
(module leaky-mod G
  @model [(target 'kadena-zk)]
  (defcap G () true)
  (defun leak:integer ()
    @model [(zk)]
    (let ((s:integer (zk.witness "secret")))
      (zk.commit s 1))))
(commit-tx)

(expect-privacy-clean "clean-mod")
(expect "leaky-mod audit reports not clean" false (at "clean" (zk-audit "leaky-mod")))
(expect-privacy-clean "leaky-mod")
"#,
  );
  assert!(res.is_ok(), "{res:?}");
  assert_eq!(repl.results().len(), 3);
  assert_eq!(repl.results()[0].outcome, TestOutcome::Passed);
  assert_eq!(repl.results()[1].outcome, TestOutcome::Passed);
  assert!(matches!(repl.results()[2].outcome, TestOutcome::Failed(_)));
}

//! Opt-in virtual `zk` standard library, opt-in `allow_recursion`,
//! `ZkStdlibHost`, and target-aware static analysis.

use std::sync::Arc;

use kda_pact_ir::{LowerOptions, ModuleData};
use kda_pact_repl::check::{
  CheckOptions, DiagnosticKind, Disk, Host, ZkStdlibHost, ZkStdlibMode, analyze, analyze_parsed_with_target,
  analyze_with_target, check,
};
use kda_pact_repl::{Capture, ChainsConfig, Channel, Discard, Repl, ReplConfig, TestOutcome};
use kda_pact_syntax::{Entry, parse};
use kda_pact_target::{DIAG_TARGET_INCOMPATIBLE, DIAG_ZK_TAINT_LEAK, TargetId};
use kda_pact_value::ModuleName;

#[test]
fn default_repl_lacks_zk_and_rejects_recursion() {
  let config = ReplConfig::default();
  assert!(!config.zk_stdlib);
  assert!(!config.allow_recursion);

  let mut repl = Repl::new(config, Discard);
  let stored = repl.stored_modules();
  assert!(matches!(stored, Ok(ref mods) if mods.is_empty()), "{stored:?}");

  let zk_err = repl.eval("(zk.commit 1 2)");
  assert!(zk_err.is_err(), "default REPL must not resolve virtual `zk` module");

  let rec_err = repl.eval(
    r"(begin-tx)
(module math G
  (defcap G () true)
  (defun fact:integer (n:integer)
    (if (<= n 1) 1 (* n (fact (- n 1))))))
(commit-tx)",
  );
  assert!(rec_err.is_err(), "default REPL must reject recursive defun");
}

#[test]
fn zk_stdlib_evaluates_commit_disclose_and_survives_transactions() {
  let capture = Capture::default();
  let config = ReplConfig {
    zk_stdlib: true,
    ..ReplConfig::default()
  };
  let mut repl = Repl::new(config, capture.clone());

  let res = repl.eval(
    r#"(expect "disclose returns value" 42 (zk.disclose 42))
(expect "commit matches hash-poseidon" (hash-poseidon 1 2) (zk.commit 1 2))
(expect "checkpoint is true" true (zk.checkpoint))
(begin-tx "rollback-check")
(zk.commit 1 2)
(rollback-tx)
(begin-tx "post-rollback")
(env-data {"secret": 99, "merkle-path": [{"sibling": 7, "is-right": false}]})
(expect "witness reads env-data" 99 (zk.witness "secret"))
(expect "merkle-member verifies path" true (zk.merkle-member (hash-poseidon 10 7) 10))
(expect "disclose after tx" 42 (zk.disclose 42))
(commit-tx)"#,
  );
  assert!(res.is_ok(), "zk_stdlib eval failed: {res:?}");
  assert!(repl.failures().is_empty(), "failures: {:?}", repl.failures());
  assert_eq!(repl.results().len(), 6);
  assert!(repl.results().iter().all(|r| r.outcome == TestOutcome::Passed));
}

#[test]
fn allow_recursion_evaluates_fact_across_transactions() {
  let capture = Capture::default();
  let config = ReplConfig {
    allow_recursion: true,
    ..ReplConfig::default()
  };
  let mut repl = Repl::new(config, capture.clone());

  let res = repl.eval(
    r#"(begin-tx "deploy-fact")
(module math G
  (defcap G () true)
  (defun fact:integer (n:integer)
    (if (<= n 1) 1 (* n (fact (- n 1))))))
(commit-tx)
(begin-tx "call-fact")
(expect "fact 6 is 720" 720 (math.fact 6))
(commit-tx)
(begin-tx "rollback-preserves-flag")
(rollback-tx)
(begin-tx "define-second-recursive-module")
(module math2 G
  (defcap G () true)
  (defun sum-to:integer (n:integer)
    (if (<= n 0) 0 (+ n (sum-to (- n 1))))))
(expect "sum-to 5 is 15" 15 (math2.sum-to 5))
(expect "fact 6 still 720" 720 (math.fact 6))
(commit-tx)"#,
  );
  assert!(res.is_ok(), "allow_recursion eval failed: {res:?}");
  assert!(repl.failures().is_empty(), "failures: {:?}", repl.failures());
  assert_eq!(repl.results().len(), 3);
  assert!(repl.results().iter().all(|r| r.outcome == TestOutcome::Passed));

  // Also verify direct expression evaluation traces 720.
  let direct = repl.eval("(math.fact 6)");
  assert!(direct.is_ok(), "{direct:?}");
  assert_eq!(capture.texts(Channel::Trace).last().map(String::as_str), Some("720"));
}

#[test]
fn zk_stdlib_host_checks_zk_primitives_and_delegates_others() {
  const LIB: &str = "(module helper G (defcap G () true) (defun inc:integer (x:integer) (+ x 1)))";
  const USER: &str = r#"(module zk-app G
  (defcap G () true)
  (defun prove:bool (root:integer nonce:integer)
    (let* ((secret:integer (zk.witness "secret"))
           (next:integer (helper.inc secret))
           (commitment:integer (zk.commit next nonce))
           (ok:bool (zk.merkle-member root commitment)))
      (zk.disclose ok))))"#;

  struct InnerHost {
    helper: ModuleData,
  }

  impl Host for InnerHost {
    fn module(&self, name: &ModuleName) -> Option<ModuleData> {
      (name == self.helper.name()).then(|| self.helper.clone())
    }

    fn read(&self, _: &str) -> Option<Arc<str>> {
      None
    }
  }

  let helper_analysis = analyze("helper.pact", LIB, &Disk);
  assert!(
    helper_analysis.diagnostics.is_empty(),
    "{:?}",
    helper_analysis.diagnostics
  );
  let helper = helper_analysis.modules[0].data.clone();

  // Plain Disk / InnerHost without ZkStdlibHost cannot resolve `zk`.
  let without_zk = analyze("zk-app.pact", USER, &InnerHost { helper: helper.clone() });
  assert!(
    without_zk
      .diagnostics
      .iter()
      .any(|d| matches!(d.kind, DiagnosticKind::NotChecked(_))),
    "expected NotChecked without ZkStdlibHost, got: {:?}",
    without_zk.diagnostics
  );

  // Wrapping with ZkStdlibHost resolves both `zk.*` and inner `helper.*`.
  let host = ZkStdlibHost::new(InnerHost { helper });
  let with_zk = analyze("zk-app.pact", USER, &host);
  assert!(
    with_zk.diagnostics.is_empty(),
    "expected zero diagnostics with ZkStdlibHost, got: {:?}",
    with_zk.diagnostics
  );
  assert_eq!(with_zk.modules.len(), 1);

  // Plain check() still does not resolve `zk` by default.
  let default_diags = check("zk-app.pact", USER);
  assert!(!default_diags.is_empty());
}

#[test]
fn target_aware_check_runs_meta_validation_and_taint_analysis() {
  const LEAKY: &str = r#"(module private-vote G
  @model [(targets ['kadena 'kadena-zk])]
  (defcap G () true)
  (defun leaky:integer ()
    @model [(zk)]
    (let ((secret:integer (zk.witness "secret")))
      (zk.commit secret 1))))"#;

  const CLEAN: &str = r#"(module private-vote G
  @model [(targets ['kadena 'kadena-zk])]
  (defcap G () true)
  (defun clean:integer ()
    @model [(zk)]
    (let ((secret:integer (zk.witness "secret")))
      (zk.disclose (zk.commit secret 1)))))"#;

  const POSEIDON: &str = r"(module m G
  @model [(target 'kadena-zk)]
  (defcap G () true)
  (defun h:integer (x:integer) (hash-poseidon x 1)))";

  let zk_opts = CheckOptions::for_target(TargetId::kadena_zk());

  let leaky = analyze_with_target("vote.pact", LEAKY, &Disk, None, &zk_opts);
  assert!(
    leaky.analysis.diagnostics.is_empty(),
    "{:?}",
    leaky.analysis.diagnostics
  );
  assert!(
    leaky.target_diagnostics.iter().any(|d| d.code == DIAG_ZK_TAINT_LEAK),
    "expected zk-taint-leak diagnostic, got: {:?}",
    leaky.target_diagnostics
  );

  let parsed = parse(CLEAN, Entry::Program);
  let clean = analyze_parsed_with_target("vote.pact", CLEAN, &parsed, &Disk, None, &zk_opts);
  assert!(
    clean.analysis.diagnostics.is_empty(),
    "{:?}",
    clean.analysis.diagnostics
  );
  assert!(
    clean.target_diagnostics.is_empty(),
    "expected no target diagnostics once disclosed, got: {:?}",
    clean.target_diagnostics
  );

  // Midnight rejects BN254 `hash-poseidon` and incompatible targets.
  let midnight_opts = CheckOptions::for_target(TargetId::midnight());
  let midnight = analyze_with_target("m.pact", POSEIDON, &Disk, None, &midnight_opts);
  assert!(
    midnight.analysis.diagnostics.is_empty(),
    "{:?}",
    midnight.analysis.diagnostics
  );
  assert!(
    midnight
      .target_diagnostics
      .iter()
      .filter(|d| d.code == DIAG_TARGET_INCOMPATIBLE)
      .count()
      >= 2,
    "expected target mismatch and hash-poseidon incompatibility, got: {:?}",
    midnight.target_diagnostics
  );
}

#[test]
fn target_aware_check_supports_allow_recursion_option() {
  const REC: &str = r"(module math G
  (defcap G () true)
  (defun fact:integer (n:integer)
    (if (<= n 1) 1 (* n (fact (- n 1))))))";

  let default_res = analyze_with_target("math.pact", REC, &Disk, None, &CheckOptions::default());
  assert!(
    !default_res.analysis.diagnostics.is_empty(),
    "default CheckOptions must reject recursion"
  );

  let rec_opts = CheckOptions {
    lower: LowerOptions {
      allow_recursion: true,
      ..LowerOptions::default()
    },
    ..CheckOptions::default()
  };
  let allowed = analyze_with_target("math.pact", REC, &Disk, None, &rec_opts);
  assert!(
    allowed.analysis.diagnostics.is_empty(),
    "allow_recursion=true should check recursive defun cleanly: {:?}",
    allowed.analysis.diagnostics
  );
  assert!(
    allowed.target_diagnostics.is_empty(),
    "{:?}",
    allowed.target_diagnostics
  );
}

#[test]
fn zk_merkle_member_supports_right_children_and_rejects_missing_path() {
  let config = ReplConfig {
    zk_stdlib: true,
    ..ReplConfig::default()
  };
  let mut repl = Repl::new(config, Discard);

  // Left child, right child, and 2-level mixed (right then left) Merkle proofs.
  let ok = repl.eval(
    r#"(begin-tx "merkle-left-right")
(env-data {"merkle-path": [{"sibling": 7, "is-right": true}]})
(expect "right-child proof verifies (hash sib leaf)" true (zk.merkle-member (hash-poseidon 7 10) 10))
(expect "right-child rejects swapped left-order root" false (zk.merkle-member (hash-poseidon 10 7) 10))
(env-data {"merkle-path": [{"sibling": 3, "is-right": true}, {"sibling": 9, "is-right": false}]})
(expect "2-level mixed right+left proof verifies" true
  (zk.merkle-member (hash-poseidon (hash-poseidon 3 10) 9) 10))
(commit-tx)"#,
  );
  assert!(ok.is_ok(), "merkle-member left/right eval failed: {ok:?}");
  assert!(repl.failures().is_empty(), "failures: {:?}", repl.failures());

  // Missing `merkle-path` MUST error (no silent `try []` fallback even when root == leaf!).
  let missing = repl.eval(
    r#"(begin-tx "merkle-missing")
(env-data {})
(zk.merkle-member 10 10)
(commit-tx)"#,
  );
  assert!(
    missing.is_err(),
    "zk.merkle-member must fail when `merkle-path` is missing from env-data"
  );
}

#[test]
fn multi_chain_repl_seeds_zk_stdlib_on_every_chain() {
  let config = ReplConfig {
    zk_stdlib: true,
    chains: Some(ChainsConfig::new(kda_pact_network::ChainGraph::pair())),
    ..ReplConfig::default()
  };
  let mut repl = Repl::new(config, Discard);

  let res = repl.eval(
    r#"(env-chain-data {"chain-id": "0"})
(begin-tx "chain-0-zk")
(expect "zk works on chain 0" (hash-poseidon 1 2) (zk.commit 1 2))
(commit-tx)
(env-chain-data {"chain-id": "1"})
(begin-tx "chain-1-zk")
(expect "zk works on chain 1" (hash-poseidon 3 4) (zk.commit 3 4))
(commit-tx)"#,
  );
  assert!(res.is_ok(), "multi-chain zk_stdlib failed: {res:?}");
  assert!(repl.failures().is_empty(), "failures: {:?}", repl.failures());
  assert_eq!(repl.results().len(), 2);
}

#[test]
fn check_options_honors_explicit_zk_stdlib_false_and_auto_mode() {
  const USER: &str = r#"(module zk-app G
  (defcap G () true)
  (defun reveal:integer ()
    (zk.disclose (zk.witness "secret"))))"#;

  // Explicit `zk_stdlib: false` must NOT inject `zk` even on a ZK target.
  let disabled = CheckOptions {
    zk_stdlib: false,
    ..CheckOptions::for_target(TargetId::kadena_zk())
  };
  let res_disabled = analyze_with_target("zk-app.pact", USER, &Disk, None, &disabled);
  assert!(
    res_disabled
      .analysis
      .diagnostics
      .iter()
      .any(|d| matches!(d.kind, DiagnosticKind::NotChecked(_))),
    "explicit zk_stdlib: false must not resolve virtual `zk`, got: {:?}",
    res_disabled.analysis.diagnostics
  );

  // `ZkStdlibMode::Auto` resolves `zk` automatically when source references `zk.*`.
  let auto = CheckOptions::default().with_zk_stdlib_mode(ZkStdlibMode::Auto);
  let res_auto = analyze_with_target("zk-app.pact", USER, &Disk, None, &auto);
  assert!(
    res_auto.analysis.diagnostics.is_empty(),
    "ZkStdlibMode::Auto should resolve virtual `zk`, got: {:?}",
    res_auto.analysis.diagnostics
  );
}

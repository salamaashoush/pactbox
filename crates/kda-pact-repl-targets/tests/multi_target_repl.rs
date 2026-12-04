//! End-to-end multi-target Pact REPL integration tests proving all three
//! native target runtimes live:
//! 1. Dual-target `shielded-vault.repl` running the exact same `.repl` script
//!    under both `--target kadena` (`emit_kadena` + real `kda-pact-vm`) and
//!    `--target midnight --verify-zkir` (real `SimWorld` `MoonVM` + live
//!    `midnight-zkir 3.2.1 IrSource::check`).
//! 2. Real Kadena BN254 Groth16 ZK `poseidon.repl` (`'check` R1CS + `'prove`
//!    real Groth16 prove/verify + `expect-failure` + `expect-zk-constraints` +
//!    `expect-taint-error`).
//! 3. Multi-contract `OwlID` (`trust-registry.pact` + `identity-registry.pact`)
//!    under `--target midnight --verify-zkir` with `ModRef` cross-contract
//!    calls, `env-chain-data` `block-time` warp + `expire-if-past-deadline`,
//!    forged guard secret revert with atomic rollback, `expect-privacy-clean`,
//!    and `env-ledger-state`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kda_pact_crypto::poseidon;
use kda_pact_ir::LowerOptions;
use kda_pact_num::Integer;
use kda_pact_repl::{AuditPolicy, Discard, Repl, ReplConfig, TargetRuntimeOptions};
use kda_pact_repl_targets::DefaultTargetFactory;
use kda_pact_syntax::ParseOptions;
use kda_pact_target::TargetId;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn scratch(tag: &str) -> PathBuf {
  let id = COUNTER.fetch_add(1, Ordering::Relaxed);
  let dir = std::env::temp_dir().join(format!("pact-repl-targets-{tag}-{}-{id}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  if let Err(err) = std::fs::create_dir_all(&dir) {
    panic!("failed to create scratch dir {}: {err}", dir.display());
  }
  dir
}

fn write_file(dir: &Path, name: &str, content: &str) -> PathBuf {
  let path = dir.join(name);
  if let Some(parent) = path.parent()
    && let Err(err) = std::fs::create_dir_all(parent)
  {
    panic!("failed to create dir {}: {err}", parent.display());
  }
  if let Err(err) = std::fs::write(&path, content) {
    panic!("failed to write {}: {err}", path.display());
  }
  path
}

fn config_for(target: TargetId, zk_prove: bool, verify_zkir: bool, privacy_audit: AuditPolicy) -> ReplConfig {
  let non_default = target.as_str() != TargetId::KADENA;
  ReplConfig::default()
    .with_zk_stdlib(non_default)
    .with_target_options(TargetRuntimeOptions {
      target,
      zk_prove,
      verify_zkir,
      privacy_audit,
      setup_seed: Some("multi-target-repl-test-seed".to_owned()),
      ..TargetRuntimeOptions::default()
    })
    .with_target_factory(Arc::new(DefaultTargetFactory::new()))
    .with_parse_options(ParseOptions::extended())
    .with_lower_options(LowerOptions::extended())
}

fn assert_repl_passes(label: &str, cfg: ReplConfig, repl_path: &Path) -> Vec<kda_pact_repl::TestResult> {
  let mut repl = Repl::new(cfg, Discard);
  let path_str = repl_path.to_string_lossy().into_owned();
  if let Err(err) = repl.run_file(&path_str) {
    panic!("{label}: REPL script failed with uncaught error:\n{err}");
  }
  let failures = repl.failures();
  assert!(
    failures.is_empty(),
    "{label}: expected all assertions to pass, got failures:\n{}",
    failures.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")
  );
  let results = repl.results();
  assert!(!results.is_empty(), "{label}: expected recorded test assertions");
  results
}

const SHIELDED_VAULT_PACT: &str = r#"
(module shielded-vault GOV
  (defcap GOV () true)

  (defenum vault-mode open paused)

  (defledger owner-guard:(cell guard))
  (defledger mode:(cell vault-mode))
  (defledger total:counter)

  (definit ()
    (ledger.set owner-guard (read-keyset 'initial-owner))
    (ledger.set mode vault-mode.open))

  (defcircuit deposit:u64 (amount:u64)
    (enforce-guard (ledger.read owner-guard))
    (enforce (= (ledger.read mode) vault-mode.open) "Vault is paused")
    (enforce (> amount 0) "Amount must be positive")
    (ledger.inc total amount)
    (ledger.read total))

  (defcircuit get-total:u64 ()
    (ledger.read total))

  (defcircuit set-mode:unit (next:vault-mode)
    (enforce-guard (ledger.read owner-guard))
    (ledger.set mode next))

  (defcircuit get-mode:vault-mode ()
    (ledger.read mode))
)
"#;

const SHIELDED_VAULT_REPL: &str = r#"
(begin-tx "deploy-vault")
(env-keys ["owner-pk"])
(env-data {
  "upgrade": false,
  "initial-owner": {
    "keys": ["owner-pk"],
    "pred": "keys-all"
  }
})
(env-init {
  "initial-owner": {
    "secret": "4242424242424242424242424242424242424242424242424242424242424242"
  }
})
(env-witness {
  "wit_guard_sk": "4242424242424242424242424242424242424242424242424242424242424242"
})
(load "shielded-vault.pact")
(expect "initial total is 0" 0 (shielded-vault.get-total))
(expect "initial mode is open" "open" (shielded-vault.get-mode))
(commit-tx)

(begin-tx "valid-deposits")
(env-keys ["owner-pk"])
(env-witness {
  "wit_guard_sk": "4242424242424242424242424242424242424242424242424242424242424242"
})
(expect "first deposit adds 10" 10 (shielded-vault.deposit 10))
(expect "second deposit brings total to 35" 35 (shielded-vault.deposit 25))
(expect "get-total matches 35" 35 (shielded-vault.get-total))
(expect-privacy-clean 'shielded-vault)
(if (= (env-target) "midnight")
  (expect "midnight ledger total is 35" 35 (env-ledger-state 'shielded-vault "total"))
  true)
(commit-tx)

(begin-tx "forged-caller-reverts-atomically")
(env-keys ["attacker-pk"])
(env-witness {
  "wit_guard_sk": "9999999999999999999999999999999999999999999999999999999999999999"
})
(expect-failure "forged caller cannot deposit"
  (shielded-vault.deposit 100))
(expect-failure "forged caller cannot pause"
  (shielded-vault.set-mode "paused"))
(expect "total untouched after forged revert" 35 (shielded-vault.get-total))
(expect "mode still open after forged revert" "open" (shielded-vault.get-mode))
(commit-tx)

(begin-tx "pause-and-reject-deposit")
(env-keys ["owner-pk"])
(env-witness {
  "wit_guard_sk": "4242424242424242424242424242424242424242424242424242424242424242"
})
(shielded-vault.set-mode "paused")
(expect "mode is now paused" "paused" (shielded-vault.get-mode))
(expect-failure "deposit rejected while paused"
  (shielded-vault.deposit 5))
(expect "total remains 35" 35 (shielded-vault.get-total))
(commit-tx)
"#;

#[test]
fn dual_target_shielded_vault_runs_identical_repl_on_kadena_and_midnight_with_zkir() {
  let dir = scratch("dual-vault");
  let _ = write_file(&dir, "shielded-vault.pact", SHIELDED_VAULT_PACT);
  let repl_path = write_file(&dir, "shielded-vault.repl", SHIELDED_VAULT_REPL);

  // 1. Run under `--target kadena` (real `emit_kadena` Pact 5.4.1 in `kda-pact-vm`).
  let kadena_results = assert_repl_passes(
    "kadena shielded-vault",
    config_for(TargetId::kadena(), false, false, AuditPolicy::Off),
    &repl_path,
  );
  assert!(kadena_results.len() >= 12, "expected >=12 assertions on kadena");

  // 2. Run the EXACT SAME `.repl` under `--target midnight --verify-zkir`
  //    (real `SimWorld` MoonVM + live `midnight-zkir 3.2.1 IrSource::check`!).
  let midnight_results = assert_repl_passes(
    "midnight shielded-vault (--verify-zkir)",
    config_for(TargetId::midnight(), false, true, AuditPolicy::Fail),
    &repl_path,
  );
  assert!(
    midnight_results.len() >= 13,
    "expected >=13 assertions on midnight (including env-ledger-state)"
  );
}

#[test]
fn kadena_zk_poseidon_check_prove_constraints_and_taint_error() {
  let dir = scratch("kadena-zk-poseidon");

  let poseidon_pact = r#"
(module poseidon-preimage GOV
  @model [(target "kadena-zk") (zk-system "groth16-bn254")]

  (defcap GOV () true)

  (defun prove-preimage:bool (commitment:integer)
    @model [(zk)]
    (let ((secret:integer (zk.witness "secret"))
          (amount:integer (zk.witness "amount")))
      (enforce (= (hash-poseidon secret amount) commitment) "commitment mismatch")
      true))

  (defun helper-add:integer (a:integer b:integer)
    (+ a b))
)
"#;

  let leaky_pact = r#"
(module leaky-zk GOV
  @model [(target "kadena-zk") (zk-system "groth16-bn254")]

  (defcap GOV () true)

  (defun leak-secret:integer (pub:integer)
    @model [(zk)]
    (let ((secret:integer (zk.witness "secret")))
      (+ secret pub)))
)
"#;

  let secret = Integer::from(123_456_789_i64);
  let amount = Integer::from(42_i64);
  let commitment = match poseidon(&[secret.to_big(), amount.to_big()]) {
    Ok(h) => Integer::from(h),
    Err(err) => panic!("poseidon failed: {err}"),
  };

  let repl_src = format!(
    r#"
(begin-tx "load-and-check-r1cs")
(load "poseidon.pact")
(expect "non-ZK defun still runs in Pact VM" 7 (poseidon-preimage.helper-add 3 4))
(expect-zk-constraints "poseidon stays under 1000 constraints" 'poseidon-preimage "prove-preimage" 1000)

(env-witness {{ "secret": 123456789, "amount": 42 }})
(env-zk-mode "check")
(expect "valid preimage satisfies R1CS" true (poseidon-preimage.prove-preimage {commitment}))
(expect-failure "wrong commitment fails R1CS"
  (poseidon-preimage.prove-preimage 999999))

(env-witness {{ "secret": 111, "amount": 42 }})
(expect-failure "wrong secret fails R1CS"
  (poseidon-preimage.prove-preimage {commitment}))
(commit-tx)

(begin-tx "real-bn254-groth16-prove-and-verify")
(env-zk-mode "prove")
(env-witness {{ "secret": 123456789, "amount": 42 }})
(expect "real Groth16 BN254 prove + verify succeeds" true
  (poseidon-preimage.prove-preimage {commitment}))
(expect-failure "bad preimage fails under Groth16 prove mode"
  (poseidon-preimage.prove-preimage 12345))
(commit-tx)

(begin-tx "taint-leak-rejected")
(expect-taint-error "undisclosed witness return rejected"
  (load "leaky.pact"))
(commit-tx)
"#
  );

  let _ = write_file(&dir, "poseidon.pact", poseidon_pact);
  let _ = write_file(&dir, "leaky.pact", leaky_pact);
  let repl_path = write_file(&dir, "poseidon.repl", &repl_src);

  let results = assert_repl_passes(
    "kadena-zk poseidon",
    config_for(TargetId::kadena_zk(), false, false, AuditPolicy::Off),
    &repl_path,
  );
  assert_eq!(results.len(), 8);
}

#[test]
fn owlid_multi_contract_repl_under_midnight_with_live_zkir_check() {
  let dir = scratch("owlid-midnight-repl");
  let owlid_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../kda-pact-target-midnight/tests/owlid");
  let trust_src = std::fs::read_to_string(owlid_dir.join("trust-registry.pact"))
    .unwrap_or_else(|e| panic!("failed reading trust-registry.pact: {e}"));
  let identity_src = std::fs::read_to_string(owlid_dir.join("identity-registry.pact"))
    .unwrap_or_else(|e| panic!("failed reading identity-registry.pact: {e}"));

  let _ = write_file(&dir, "trust-registry.pact", &trust_src);
  let _ = write_file(&dir, "identity-registry.pact", &identity_src);

  let repl_src = r#"
(begin-tx "deploy-owlid-contracts")
(env-chain-data { "block-time": (time "1970-01-01T00:16:40Z") })
(env-data {
  "initial-owner": {
    "secret": "2424242424242424242424242424242424242424242424242424242424242424"
  }
})
(env-witness {
  "wit_guard_sk": "2424242424242424242424242424242424242424242424242424242424242424",
  "owner-sk": "7777777777777777777777777777777777777777777777777777777777777777"
})

;; `trust-registry` auto-deploys from `env-data`'s `initial-owner`.
(load "trust-registry.pact")

;; `identity-registry` waits for explicit ModRef wiring to `trust-registry`.
(load "identity-registry.pact")
(deploy-contract 'identity-registry [trust-registry])

(expect-privacy-clean 'trust-registry)
(expect-privacy-clean 'identity-registry)
(commit-tx)

(begin-tx "register-issuer-and-cross-contract-identity")
(env-witness {
  "wit_guard_sk": "2424242424242424242424242424242424242424242424242424242424242424",
  "owner-sk": "7777777777777777777777777777777777777777777777777777777777777777"
})
(trust-registry.register-issuer
  "1111111111111111111111111111111111111111111111111111111111111111"
  "5555555555555555555555555555555555555555555555555555555555555555")
(expect "issuer-count is 1" 1 (env-ledger-state 'trust-registry "issuer_count"))

(let ((issuer-hash (at 0 (env-ledger-state 'trust-registry "registered_issuers"))))
  (identity-registry.register-identity
    "3333333333333333333333333333333333333333333333333333333333333333"
    "4444444444444444444444444444444444444444444444444444444444444444"
    issuer-hash))
(expect "identity-count is 1" 1 (env-ledger-state 'identity-registry "identity_count"))
(expect "commitment status is active" "active"
  (identity-registry.get-commitment-status
    "3333333333333333333333333333333333333333333333333333333333333333"))
(commit-tx)

(begin-tx "time-warp-and-permissionless-expiry")
(env-witness {
  "wit_guard_sk": "2424242424242424242424242424242424242424242424242424242424242424"
})
(identity-registry.set-commitment-expiry
  "3333333333333333333333333333333333333333333333333333333333333333"
  (time "1970-01-01T01:23:20Z"))

;; Current block-time is 1000s < 5000s -> premature expiry must revert!
(expect-failure "premature expiry reverts"
  (identity-registry.expire-if-past-deadline
    "3333333333333333333333333333333333333333333333333333333333333333"))

;; Warp block-time to 5001s -> permissionless expiry succeeds!
(env-chain-data { "block-time": (time "1970-01-01T01:23:21Z") })
(identity-registry.expire-if-past-deadline
  "3333333333333333333333333333333333333333333333333333333333333333")
(expect "commitment status is now expired" "expired"
  (identity-registry.get-commitment-status
    "3333333333333333333333333333333333333333333333333333333333333333"))
(commit-tx)

(begin-tx "forged-guard-secret-reverts-atomically")
(env-witness {
  "wit_guard_sk": "9999999999999999999999999999999999999999999999999999999999999999"
})
(expect-failure "forged guard secret cannot pause trust-registry"
  (trust-registry.pause))
(expect "trust-registry remains unpaused" false (env-ledger-state 'trust-registry "paused"))
(expect "issuer-count still 1" 1 (env-ledger-state 'trust-registry "issuer_count"))
(commit-tx)
"#;

  let repl_path = write_file(&dir, "owlid.repl", repl_src);
  let results = assert_repl_passes(
    "owlid multi-contract midnight (--verify-zkir)",
    config_for(TargetId::midnight(), false, true, AuditPolicy::Fail),
    &repl_path,
  );
  assert_eq!(results.len(), 10);
}

#[test]
fn kadena_runtime_leaves_a_session_without_extensions_as_pact_5() {
  let dir = scratch("kadena-default");
  write_file(
    &dir,
    "sugar.pact",
    "(module sugar g (defcap g () true) (defun f:integer (x:integer) (when (> x 0) 1) 2))",
  );
  let repl_path = write_file(&dir, "sugar.repl", "(begin-tx)\n(load \"sugar.pact\")\n(commit-tx)\n");
  let cfg = ReplConfig::default().with_target_factory(Arc::new(DefaultTargetFactory::new()));
  let mut repl = Repl::new(cfg, Discard);
  let Err(err) = repl.run_file(&repl_path.to_string_lossy()) else {
    panic!("a Pact 5 session desugared `when`, which Pact 5 does not define");
  };
  assert!(err.to_string().contains("Cannot find module:  when"), "{err}");
}

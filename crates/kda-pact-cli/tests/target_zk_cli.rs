//! Integration tests for multi-target `pact check --target`, `pact build`,
//! `pact zk <compile|setup|prove|verify|audit>`, and `pact devnet midnight`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use kda_pact_crypto::poseidon;
use kda_pact_num::Integer;
use serde_json::{Value, json};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn scratch(tag: &str) -> PathBuf {
  let id = COUNTER.fetch_add(1, Ordering::Relaxed);
  let dir = std::env::temp_dir().join(format!("pact-target-zk-cli-{tag}-{}-{id}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  if let Err(e) = std::fs::create_dir_all(&dir) {
    panic!("failed to create scratch dir {}: {e}", dir.display());
  }
  dir
}

fn write_src(dir: &Path, name: &str, content: &str) -> PathBuf {
  let path = dir.join(name);
  if let Some(parent) = path.parent()
    && let Err(e) = std::fs::create_dir_all(parent)
  {
    panic!("failed to create parent dir {}: {e}", parent.display());
  }
  if let Err(e) = std::fs::write(&path, content) {
    panic!("failed to write {}: {e}", path.display());
  }
  path
}

fn pact(args: &[&str], dir: &Path) -> Output {
  match Command::new(env!("CARGO_BIN_EXE_pact"))
    .args(args)
    .current_dir(dir)
    .env("NO_COLOR", "1")
    .env("PACT_HOME", dir.join("pact-home"))
    .stdin(Stdio::null())
    .output()
  {
    Ok(o) => o,
    Err(e) => panic!("failed to run pact {args:?}: {e}"),
  }
}

fn collect_files(root: &Path, out: &mut Vec<PathBuf>) {
  let Ok(entries) = std::fs::read_dir(root) else {
    return;
  };
  for entry in entries.flatten() {
    let path = entry.path();
    if path.is_dir() {
      collect_files(&path, out);
    } else {
      out.push(path);
    }
  }
}

const POSEIDON_PREIMAGE_PACT: &str = r#"
(module poseidon-preimage GOVERNANCE
  @model [(target "kadena-zk") (zk-system "groth16-bn254")]

  (defcap GOVERNANCE () true)

  (defun prove-preimage:bool (commitment:integer)
    @model [(zk)]
    (let ((secret:integer (zk.witness "secret"))
          (amount:integer (zk.witness "amount")))
      (enforce (= (hash-poseidon secret amount) commitment) "commitment mismatch")
      true))
)
"#;

const MIDNIGHT_PRIVATE_VOTE_PACT: &str = r#"
(module private-vote GOVERNANCE
  @model [
    (target 'midnight)
    (zk-system 'midnight-plonk)
    (private-table ballots { 'adt: 'historic-merkle-tree, 'depth: 4 })
    (nullifier-table spent-nullifiers { 'adt: 'set })
    (ledger-table tally { 'adt: 'counter })
  ]

  (defcap GOVERNANCE () true)

  (defcap VOTE_CAST (nullifier:string)
    @event
    true)

  (defschema ballot
    @model [
      (private secret choice)
      (field-bits { 'secret: 64, 'choice: 8 })
    ]
    secret:integer
    choice:integer)

  (defschema nullifier-row
    spent:bool)

  (defschema tally-row
    count:integer)

  (deftable ballots:{ballot})
  (deftable spent-nullifiers:{nullifier-row})
  (deftable tally:{tally-row})

  (defun cast-vote:bool (root:integer choice:integer)
    @model [
      (zk)
      (public root)
      (witness choice)
      (field-bits { 'choice: 8 })
      (circuit-bound { 'max-constraints: 32768 })
    ]
    (let ((secret:integer (zk.witness "voter_secret"))
          (nonce:integer (zk.witness "voter_nonce")))
      (enforce (or (= choice 0) (= choice 1)) "choice must be binary")
      (let ((commitment:integer (zk.commit secret nonce))
            (nullifier:string (hash [secret nonce])))
        (enforce (zk.merkle-member root commitment) "voter not eligible")
        (zk.checkpoint)
        (let ((pub-null:string (zk.disclose nullifier)))
          (insert spent-nullifiers pub-null { "spent": true })
          (write tally "count" { "count": 1 })
          (emit-event (VOTE_CAST pub-null))
          true))))
)
"#;

#[test]
fn build_midnight_emits_zero_js_bundle_and_rejects_hash_poseidon() {
  let dir = scratch("build-midnight");
  let vote_file = write_src(&dir, "private_vote.pact", MIDNIGHT_PRIVATE_VOTE_PACT);
  let out_dir = dir.join("out");

  let build = pact(
    &[
      "build",
      &vote_file.to_string_lossy(),
      "--target",
      "midnight",
      "--out",
      &out_dir.to_string_lossy(),
      "--json",
    ],
    &dir,
  );
  let stdout = String::from_utf8_lossy(&build.stdout);
  let stderr = String::from_utf8_lossy(&build.stderr);
  assert!(
    build.status.success(),
    "midnight build failed:\nstdout: {stdout}\nstderr: {stderr}"
  );

  let report: Value = match serde_json::from_slice(&build.stdout) {
    Ok(v) => v,
    Err(e) => panic!("invalid build JSON: {e}\nstdout: {stdout}"),
  };
  assert_eq!(report["ok"], true);
  assert_eq!(report["target"], "midnight");

  let compiler_dir = out_dir.join("managed/private_vote/compiler");
  let cbor = compiler_dir.join("contract.mpir");
  let info = compiler_dir.join("contract-info.json");
  let manifest = compiler_dir.join("contract-manifest.json");
  assert!(cbor.is_file(), "missing {}", cbor.display());
  assert!(info.is_file(), "missing {}", info.display());
  assert!(manifest.is_file(), "missing {}", manifest.display());

  // Zero `.compact` and zero `.js` files may be emitted.
  let mut emitted = Vec::new();
  collect_files(&out_dir, &mut emitted);
  assert_eq!(emitted.len(), 3, "expected exactly 3 files, got: {emitted:?}");
  for file in &emitted {
    let ext = file.extension().and_then(std::ffi::OsStr::to_str).unwrap_or_default();
    assert!(
      !ext.eq_ignore_ascii_case("compact") && !ext.eq_ignore_ascii_case("js"),
      "unexpected emitted artifact: {}",
      file.display()
    );
  }

  // Reject `hash-poseidon` on the `midnight` (BLS12-381) target.
  let bad_midnight = r"
(module bad-midnight GOVERNANCE
  @model [(target 'midnight)]
  (defcap GOVERNANCE () true)
  (defun bad-hash:integer (x:integer)
    @model [(zk)]
    (hash-poseidon x 1))
)
";
  let bad_file = write_src(&dir, "bad_midnight.pact", bad_midnight);
  let bad_out = dir.join("bad-out");
  let rejected = pact(
    &[
      "build",
      &bad_file.to_string_lossy(),
      "--target",
      "midnight",
      "--out",
      &bad_out.to_string_lossy(),
    ],
    &dir,
  );
  assert!(
    !rejected.status.success(),
    "expected midnight build to reject hash-poseidon"
  );
  let bad_stderr = String::from_utf8_lossy(&rejected.stderr);
  assert!(
    bad_stderr.contains("hash-poseidon"),
    "expected hash-poseidon diagnostic, got:\n{bad_stderr}"
  );
  assert!(!bad_out.exists(), "failed build must not write output directory");
}

#[test]
fn build_kadena_zk_and_zk_circuit_emit_expected_artifacts() {
  let dir = scratch("build-kadena-zk");
  let src_file = write_src(&dir, "preimage.pact", POSEIDON_PREIMAGE_PACT);

  // 1. `pact build --target kadena-zk`
  let zk_out = dir.join("zk-out");
  let out = pact(
    &[
      "build",
      &src_file.to_string_lossy(),
      "--target",
      "kadena-zk",
      "--out",
      &zk_out.to_string_lossy(),
    ],
    &dir,
  );
  let stdout = String::from_utf8_lossy(&out.stdout);
  let stderr = String::from_utf8_lossy(&out.stderr);
  assert!(
    out.status.success(),
    "kadena-zk build failed:\nstdout: {stdout}\nstderr: {stderr}"
  );

  for rel in [
    "artifacts/prove-preimage-verifier.pact",
    "artifacts/prove-preimage.vk.bin",
    "artifacts/prove-preimage.pk.bin",
    "artifacts/prove-preimage.circuit.json",
    "artifacts/prove-preimage.acir.json",
  ] {
    let p = zk_out.join(rel);
    assert!(p.is_file(), "missing kadena-zk artifact: {}", p.display());
  }

  let verifier_src = match std::fs::read_to_string(zk_out.join("artifacts/prove-preimage-verifier.pact")) {
    Ok(s) => s,
    Err(e) => panic!("failed reading verifier: {e}"),
  };
  assert!(verifier_src.contains("verify-proof"), "verifier missing verify-proof");
  assert!(verifier_src.contains("pairing-check"), "verifier missing pairing-check");

  // 2. `pact build --target zk-circuit`
  let stateless = r#"
(module square-circuit GOVERNANCE
  @model [(target "zk-circuit")]
  (defcap GOVERNANCE () true)
  (defun square:integer (x:integer)
    @model [(zk)]
    (* x x))
)
"#;
  let sq_file = write_src(&dir, "square.pact", stateless);
  let circ_out = dir.join("circ-out");
  let circ = pact(
    &[
      "build",
      &sq_file.to_string_lossy(),
      "--target",
      "zk-circuit",
      "--out",
      &circ_out.to_string_lossy(),
    ],
    &dir,
  );
  assert!(
    circ.status.success(),
    "zk-circuit build failed:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&circ.stdout),
    String::from_utf8_lossy(&circ.stderr)
  );
  for rel in [
    "artifacts/square.circuit.json",
    "artifacts/square.r1cs.json",
    "artifacts/square.acir.json",
  ] {
    assert!(circ_out.join(rel).is_file(), "missing zk-circuit artifact {rel}");
  }

  // 3. `pact build --target kadena`
  let plain = write_src(
    &dir,
    "plain.pact",
    "(module plain GOVERNANCE (defcap GOVERNANCE () true) (defun inc:integer (x:integer) (+ x 1)))\n",
  );
  let kadena = pact(&["build", &plain.to_string_lossy(), "--target", "kadena"], &dir);
  assert!(
    kadena.status.success(),
    "kadena build failed:\nstderr: {}",
    String::from_utf8_lossy(&kadena.stderr)
  );
}

fn assert_tampered_proof_rejected(dir: &Path, vk_path: &Path, proof_doc: &Value, commitment: &Integer) {
  let mut tampered = proof_doc.clone();
  let bad_commitment = (commitment + &Integer::ONE).to_string();
  tampered["public_inputs"] = json!([bad_commitment, "1"]);
  let tampered_path = write_src(dir, "tampered_proof.json", &tampered.to_string());
  let verify_bad = pact(
    &[
      "zk",
      "verify",
      "--vk",
      &vk_path.to_string_lossy(),
      "--proof",
      &tampered_path.to_string_lossy(),
    ],
    dir,
  );
  assert!(!verify_bad.status.success(), "tampered proof must fail verification");
  assert!(
    String::from_utf8_lossy(&verify_bad.stdout).contains("INVALID"),
    "{}",
    String::from_utf8_lossy(&verify_bad.stdout)
  );
}

#[test]
fn zk_compile_poseidon_preimage_emits_stats_and_artifacts() {
  let dir = scratch("zk-compile");
  let src_file = write_src(&dir, "preimage.pact", POSEIDON_PREIMAGE_PACT);
  let compile_dir = dir.join("compiled");
  let compile = pact(
    &[
      "zk",
      "compile",
      &src_file.to_string_lossy(),
      "--fn",
      "prove-preimage",
      "--out",
      &compile_dir.to_string_lossy(),
    ],
    &dir,
  );
  let compile_stdout = String::from_utf8_lossy(&compile.stdout);
  assert!(
    compile.status.success(),
    "zk compile failed:\nstdout: {compile_stdout}\nstderr: {}",
    String::from_utf8_lossy(&compile.stderr)
  );
  assert!(compile_stdout.contains("r1cs:"), "{compile_stdout}");
  assert!(compile_stdout.contains("acir:"), "{compile_stdout}");
  assert!(compile_dir.join("prove-preimage.circuit.json").is_file());
  assert!(compile_dir.join("prove-preimage.r1cs.json").is_file());
  assert!(compile_dir.join("prove-preimage.acir.json").is_file());
}

#[test]
fn zk_setup_prove_verify_poseidon_preimage_end_to_end() {
  let dir = scratch("zk-e2e");
  let src_file = write_src(&dir, "preimage.pact", POSEIDON_PREIMAGE_PACT);

  // 1. `pact zk setup`
  let keys_dir = dir.join("keys");
  let setup_out = pact(
    &[
      "zk",
      "setup",
      &src_file.to_string_lossy(),
      "--fn",
      "prove-preimage",
      "--out",
      &keys_dir.to_string_lossy(),
    ],
    &dir,
  );
  let setup_stdout = String::from_utf8_lossy(&setup_out.stdout);
  assert!(
    setup_out.status.success(),
    "zk setup failed:\nstdout: {setup_stdout}\nstderr: {}",
    String::from_utf8_lossy(&setup_out.stderr)
  );
  assert!(setup_stdout.contains("vk-hash:"), "{setup_stdout}");
  let pk_path = keys_dir.join("prove-preimage.pk.bin");
  let vk_path = keys_dir.join("prove-preimage.vk.bin");
  assert!(pk_path.is_file());
  assert!(vk_path.is_file());
  assert!(keys_dir.join("prove-preimage.vk-hash").is_file());
  assert!(keys_dir.join("prove-preimage-verifier.pact").is_file());

  // 2. Compute a real BN254 Poseidon commitment and run `pact zk prove`
  let secret = Integer::from(123_456_789_i64);
  let amount = Integer::from(42_000_i64);
  let commitment_big = match poseidon(&[secret.to_big(), amount.to_big()]) {
    Ok(h) => h,
    Err(e) => panic!("poseidon hash failed: {e}"),
  };
  let commitment = Integer::from_big(commitment_big);
  let pub_json = json!({ "commitment": commitment.to_string() }).to_string();
  let wit_json = json!({ "secret": secret.to_string(), "amount": amount.to_string() }).to_string();
  let proof_path = dir.join("proof.json");

  let prove_out = pact(
    &[
      "zk",
      "prove",
      &src_file.to_string_lossy(),
      "--fn",
      "prove-preimage",
      "--pk",
      &pk_path.to_string_lossy(),
      "--public",
      &pub_json,
      "--witness",
      &wit_json,
      "--out",
      &proof_path.to_string_lossy(),
    ],
    &dir,
  );
  assert!(
    prove_out.status.success(),
    "zk prove failed:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&prove_out.stdout),
    String::from_utf8_lossy(&prove_out.stderr)
  );

  let proof_doc: Value =
    match std::fs::read_to_string(&proof_path).and_then(|s| serde_json::from_str(&s).map_err(std::io::Error::other)) {
      Ok(v) => v,
      Err(e) => panic!("failed to read proof JSON: {e}"),
    };
  assert!(proof_doc["proof_bytes"].as_str().is_some_and(|s| !s.is_empty()));
  assert!(
    proof_doc["pact_literal"]
      .as_str()
      .is_some_and(|s| s.contains("'a:") && s.contains("'b:") && s.contains("'c:"))
  );
  assert_eq!(proof_doc["public_inputs"], json!([commitment.to_string(), "1"]));

  // 3. `pact zk verify` succeeds on the valid proof
  let verify_ok = pact(
    &[
      "zk",
      "verify",
      "--vk",
      &vk_path.to_string_lossy(),
      "--proof",
      &proof_path.to_string_lossy(),
    ],
    &dir,
  );
  let verify_stdout = String::from_utf8_lossy(&verify_ok.stdout);
  assert!(
    verify_ok.status.success(),
    "zk verify failed:\nstdout: {verify_stdout}\nstderr: {}",
    String::from_utf8_lossy(&verify_ok.stderr)
  );
  assert!(verify_stdout.contains("VALID"), "{verify_stdout}");

  // 4. Tampering with a public input MUST fail verification
  assert_tampered_proof_rejected(&dir, &vk_path, &proof_doc, &commitment);
}

#[test]
fn zk_audit_emits_smtlib_and_proves_deterministic_circuit_unique() {
  let dir = scratch("zk-audit");
  let deterministic_src = r"
(module audit-demo GOVERNANCE
  (defcap GOVERNANCE () true)

  (defun deterministic-hash:integer (x:integer)
    @model [(zk)]
    (+ (* x x) (hash-poseidon x 7)))
)
";
  let src_file = write_src(&dir, "audit_demo.pact", deterministic_src);

  // 1. `--smtlib` prints valid SMT-LIB2 without invoking a solver
  let smtlib = pact(&["zk", "audit", &src_file.to_string_lossy(), "--smtlib"], &dir);
  let smt_stdout = String::from_utf8_lossy(&smtlib.stdout);
  assert!(
    smtlib.status.success(),
    "zk audit --smtlib failed:\nstderr: {}",
    String::from_utf8_lossy(&smtlib.stderr)
  );
  assert!(smt_stdout.contains("(set-logic "), "{smt_stdout}");
  assert!(smt_stdout.contains("(check-sat)"), "{smt_stdout}");
  assert!(smt_stdout.contains("poseidon_2"), "{smt_stdout}");

  // 2. Full SMT uniqueness audit proves deterministic circuit `UNIQUE`
  let audit = pact(&["zk", "audit", &src_file.to_string_lossy(), "--solver", "z3"], &dir);
  let audit_stdout = String::from_utf8_lossy(&audit.stdout);
  let audit_stderr = String::from_utf8_lossy(&audit.stderr);
  assert!(
    audit.status.success(),
    "zk audit failed:\nstdout: {audit_stdout}\nstderr: {audit_stderr}"
  );
  assert!(audit_stdout.contains("UNIQUE"), "{audit_stdout}");

  // 3. Underconstrained witness circuit is flagged `UNDERCONSTRAINED` with counterexample
  let underconstrained_src = r#"
(module underconstrained-demo GOVERNANCE
  (defcap GOVERNANCE () true)

  (defun leaky-sum:integer (x:integer)
    @model [(zk)]
    (let ((w:integer (zk.witness "w")))
      (zk.disclose (+ x w))))
)
"#;
  let bad_file = write_src(&dir, "underconstrained.pact", underconstrained_src);
  let bad_audit = pact(&["zk", "audit", &bad_file.to_string_lossy(), "--solver", "z3"], &dir);
  let bad_stdout = String::from_utf8_lossy(&bad_audit.stdout);
  assert!(
    !bad_audit.status.success(),
    "expected underconstrained circuit audit to fail:\n{bad_stdout}"
  );
  assert!(bad_stdout.contains("UNDERCONSTRAINED"), "{bad_stdout}");
  assert!(bad_stdout.contains("witness_a:"), "{bad_stdout}");
  assert!(bad_stdout.contains("witness_b:"), "{bad_stdout}");
}

#[test]
fn check_target_midnight_catches_undisclosed_witness_leak() {
  let dir = scratch("check-midnight-leak");
  let leaky_src = r#"
(module leaky-vote GOVERNANCE
  @model [(target 'midnight)]
  (defcap GOVERNANCE () true)

  (defschema ledger-row
    value:integer)
  (deftable public-state:{ledger-row})

  (defun leak:bool ()
    @model [(zk)]
    (let ((secret:integer (zk.witness "secret")))
      (write public-state "k" { "value": secret })
      true))
)
"#;
  let leaky_file = write_src(&dir, "leaky.pact", leaky_src);

  let out = pact(&["check", "--target", "midnight", &leaky_file.to_string_lossy()], &dir);
  let stdout = String::from_utf8_lossy(&out.stdout);
  let stderr = String::from_utf8_lossy(&out.stderr);
  assert!(
    !out.status.success(),
    "expected pact check --target midnight to fail on undisclosed witness leak:\nstdout: {stdout}\nstderr: {stderr}"
  );
  assert!(stdout.contains("zk-taint-leak"), "{stdout}");
  assert!(stdout.contains("hint:"), "{stdout}");

  // JSON format also reports the target diagnostic code and error count.
  let out_json = pact(
    &[
      "check",
      "--target",
      "midnight",
      "--format",
      "json",
      &leaky_file.to_string_lossy(),
    ],
    &dir,
  );
  assert!(!out_json.status.success());
  let parsed: Value = match serde_json::from_slice(&out_json.stdout) {
    Ok(v) => v,
    Err(e) => panic!("invalid check JSON: {e}"),
  };
  assert!(parsed["summary"]["errors"].as_u64().unwrap_or(0) >= 1, "{parsed}");
  let diags = parsed["files"][0]["diagnostics"].as_array();
  assert!(
    diags.is_some_and(|arr| arr.iter().any(|d| d["code"] == "zk-taint-leak")),
    "{parsed}"
  );
}

#[test]
fn devnet_midnight_help_lists_all_five_actions_and_status_is_safe() {
  let dir = scratch("devnet-midnight-help");
  let help = pact(&["devnet", "midnight", "--help"], &dir);
  let stdout = String::from_utf8_lossy(&help.stdout);
  let stderr = String::from_utf8_lossy(&help.stderr);
  assert!(
    help.status.success(),
    "devnet midnight --help failed:\nstdout: {stdout}\nstderr: {stderr}"
  );
  for action in ["start", "stop", "status", "logs", "reset"] {
    assert!(
      stdout.contains(action),
      "devnet midnight --help missing `{action}`:\n{stdout}"
    );
  }

  // `status --json` on an uninitialized instance returns cleanly without requiring Docker.
  let status = pact(&["devnet", "midnight", "status", "--json"], &dir);
  let status_stdout = String::from_utf8_lossy(&status.stdout);
  assert!(
    status.status.success(),
    "devnet midnight status failed:\nstdout: {status_stdout}\nstderr: {}",
    String::from_utf8_lossy(&status.stderr)
  );
  let v: Value = match serde_json::from_slice(&status.stdout) {
    Ok(v) => v,
    Err(e) => panic!("invalid status JSON: {e}\nstdout: {status_stdout}"),
  };
  assert_eq!(v["configured"], false);
  assert_eq!(v["running"], false);
  assert_eq!(v["endpoints"]["node_ws"], "ws://127.0.0.1:9944");
  assert_eq!(v["endpoints"]["proof_server"], "http://127.0.0.1:6300");
}

const SUGARED_VAULT_PACT: &str = r#"
(module sugared-vault GOVERNANCE
  (defcap GOVERNANCE () true)

  (defenum VaultState Open Paused Closed)

  (defledger state:VaultState)
  (defledger deposit-count:counter)
  (defledger balances:(map bytes32 u64))
  (defledger used-nullifiers:(nullifier bytes32))

  (definit (initial-count:u64 owner:bytes32)
    (ledger.set state VaultState.Open)
    (ledger.inc deposit-count initial-count)
    (ledger.put balances owner 100))

  (defcircuit deposit:integer (acct:bytes32 amount:u64 bonus:u64)
    (let ((st (ledger.read state)))
      (match st
        (VaultState.Open
          (when (> amount 0)
            (ledger.inc deposit-count 1))
          (let* ((total (->> amount (+ bonus) (* 2)))
                 (prev (ledger.get balances acct))
                 (next (+ prev total))
                 (summary { 'acct, 'next }))
            (ledger.put balances (at "acct" summary) (at "next" summary))
            (at "next" summary)))
        (VaultState.Paused 0)
        (_ 0))))

  (defun get-count:integer ()
    (ledger.read deposit-count))

  (defun get-balance:integer (acct:bytes32)
    (ledger.get balances acct))

  (defun get-state:string ()
    (ledger.read state))

  (defun spend-nullifier:bool (nul:bytes32)
    (ledger.spend! used-nullifiers nul)
    (ledger.has? used-nullifiers nul))

  (defun unwrap-opt:integer (v:integer)
    (let ((m (if (> v 0) (some v) none)))
      (match m
        ((some x) x)
        (none -1))))
)
"#;

fn run_vault_vm_harness(dir: &Path, emitted_path: &Path, emitted: &str) {
  let owner = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
  let nul = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
  let emitted_str = emitted_path.to_string_lossy().replace('\\', "/");
  let repl_script = format!(
    r#"
(begin-tx "initial-deploy")
(env-data {{ "upgrade": false, "initial-count": 5, "owner": "{owner}" }})
(load "{emitted_str}")
(expect "init incremented counter to 5" 5 (sugared-vault.get-count))
(expect "init set enum state to Open" "Open" (sugared-vault.get-state))
(expect "init set owner balance to 100" 100 (sugared-vault.get-balance "{owner}"))
(commit-tx)

(begin-tx "reject-second-init")
(expect-failure "second init must fail with RowFound" "Value already found while in Insert mode"
  (sugared-vault.init 1 "{owner}"))
(rollback-tx)

(begin-tx "upgrade-skips-reinit")
(env-data {{ "upgrade": true }})
(load "{emitted_str}")
(expect "counter preserved across upgrade" 5 (sugared-vault.get-count))
(expect "balance preserved across upgrade" 100 (sugared-vault.get-balance "{owner}"))
(commit-tx)

(begin-tx "runtime-behavior-and-bounds")
(expect "deposit updates balance via match/when/->>/punned-object" 130
  (sugared-vault.deposit "{owner}" 10 5))
(expect "ledger.inc actually incremented 5 -> 6" 6 (sugared-vault.get-count))
(expect "nullifier spend! + has?" true (sugared-vault.spend-nullifier "{nul}"))
(expect-failure "double spend nullifier rejected"
  (sugared-vault.spend-nullifier "{nul}"))
(expect "match (some x)" 42 (sugared-vault.unwrap-opt 42))
(expect "match none" -1 (sugared-vault.unwrap-opt 0))
(expect-failure "negative u64 rejected at runtime" "out of u64 range"
  (sugared-vault.deposit "{owner}" -1 0))
(expect-failure "overflow u64 rejected at runtime" "out of u64 range"
  (sugared-vault.deposit "{owner}" 18446744073709551616 0))
(expect-failure "short bytes32 rejected at runtime" "must be 32 bytes"
  (sugared-vault.deposit "deadbeef" 1 0))
(commit-tx)
"#
  );
  let repl_file = write_src(dir, "verify_emitted.repl", &repl_script);
  let run = pact(&["run", &repl_file.to_string_lossy()], dir);
  let run_stdout = String::from_utf8_lossy(&run.stdout);
  let run_stderr = String::from_utf8_lossy(&run.stderr);
  assert!(
    run.status.success(),
    "executing emitted Pact 5.4.1 in VM/REPL failed:\nstdout: {run_stdout}\nstderr: {run_stderr}\n--- emitted ---\n{emitted}"
  );
}

#[test]
fn build_target_kadena_desugars_strict_pact_541_and_executes_in_vm() {
  let dir = scratch("build-kadena-desugar");
  let src_file = write_src(&dir, "sugared_vault.pact", SUGARED_VAULT_PACT);

  // 1. Without an opt-in `pact check` checks Pact 5, which has none of this
  //    syntax; `--target` or `[language]` in `pact.toml` opts in.
  let plain = pact(&["check", &src_file.to_string_lossy()], &dir);
  assert!(
    !plain.status.success(),
    "pact check without an opt-in accepted extended syntax:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&plain.stdout),
    String::from_utf8_lossy(&plain.stderr)
  );
  let targeted = pact(&["check", "--target", "kadena", &src_file.to_string_lossy()], &dir);
  assert!(
    targeted.status.success(),
    "pact check --target kadena failed on sugared contract:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&targeted.stdout),
    String::from_utf8_lossy(&targeted.stderr)
  );
  let project = scratch("check-language-opt-in");
  let _ = write_src(
    &project,
    "pact.toml",
    "[project]\nname = \"vault\"\nnamespace = \"free\"\ncontracts = [\"sugared_vault.pact\"]\n\n[language]\nextended-types = true\nsyntax-sugars = true\n",
  );
  let project_src = write_src(&project, "sugared_vault.pact", SUGARED_VAULT_PACT);
  let language = pact(&["check", &project_src.to_string_lossy()], &project);
  assert!(
    language.status.success(),
    "pact check under [language] failed on sugared contract:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&language.stdout),
    String::from_utf8_lossy(&language.stderr)
  );

  // 2. `pact build --target kadena` emits strict Pact 5.4.1 to `dist/kadena/sugared-vault.pact`.
  let out_dir = dir.join("out");
  let build = pact(
    &[
      "build",
      &src_file.to_string_lossy(),
      "--target",
      "kadena",
      "--out",
      &out_dir.to_string_lossy(),
      "--json",
    ],
    &dir,
  );
  let build_stdout = String::from_utf8_lossy(&build.stdout);
  let build_stderr = String::from_utf8_lossy(&build.stderr);
  assert!(
    build.status.success(),
    "pact build --target kadena failed:\nstdout: {build_stdout}\nstderr: {build_stderr}"
  );
  let report: Value = match serde_json::from_slice(&build.stdout) {
    Ok(v) => v,
    Err(e) => panic!("invalid build JSON: {e}\nstdout: {build_stdout}"),
  };
  assert_eq!(report["ok"], true);
  assert_eq!(report["target"], "kadena");

  let emitted_path = out_dir.join("dist/kadena/sugared-vault.pact");
  assert!(
    emitted_path.is_file(),
    "missing emitted file {}",
    emitted_path.display()
  );
  let emitted = match std::fs::read_to_string(&emitted_path) {
    Ok(s) => s,
    Err(e) => panic!("failed to read emitted .pact: {e}"),
  };

  // 3. Emitted Pact parses with ZERO errors under strict `ParseOptions::default()`.
  let strict_parse = kda_pact_syntax::parse(&emitted, kda_pact_syntax::Entry::Program);
  assert!(
    strict_parse.errors.is_empty(),
    "emitted Pact failed strict Pact 5.4.1 parsing: {:?}\n--- emitted ---\n{emitted}",
    strict_parse.errors
  );
  assert!(emitted.contains("(defschema __pact_init_schema"), "{emitted}");
  assert!(
    emitted.contains("(deftable __pact_init:{__pact_init_schema})"),
    "{emitted}"
  );
  assert!(emitted.contains("(insert __pact_init \"init\""), "{emitted}");
  assert!(emitted.contains("(with-capability (GOVERNANCE)"), "{emitted}");
  assert!(emitted.contains("(read-msg \"upgrade\")"), "{emitted}");
  assert!(
    emitted.contains("(defconst VaultState_Open:string \"Open\")"),
    "{emitted}"
  );

  // 4. Execute the emitted strict Pact 5.4.1 contract in `kda-pact-vm` / REPL.
  run_vault_vm_harness(&dir, &emitted_path, &emitted);
}

#[test]
fn build_takes_the_language_opt_in_like_check() {
  let dir = scratch("build-no-opt-in");
  let src_file = write_src(&dir, "sugared_vault.pact", SUGARED_VAULT_PACT);
  let out_dir = dir.join("out");
  let plain = pact(
    &[
      "build",
      &src_file.to_string_lossy(),
      "--out",
      &out_dir.to_string_lossy(),
    ],
    &dir,
  );
  assert!(
    !plain.status.success(),
    "pact build without an opt-in accepted extended syntax:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&plain.stdout),
    String::from_utf8_lossy(&plain.stderr)
  );
  assert!(!out_dir.join("dist/kadena/sugared-vault.pact").exists());

  let project = scratch("build-language-opt-in");
  let _ = write_src(
    &project,
    "pact.toml",
    "[project]\nname = \"vault\"\nnamespace = \"free\"\ncontracts = [\"sugared_vault.pact\"]\n\n[language]\nextended-types = true\nsyntax-sugars = true\n",
  );
  let project_src = write_src(&project, "sugared_vault.pact", SUGARED_VAULT_PACT);
  let project_out = project.join("out");
  let language = pact(
    &[
      "build",
      &project_src.to_string_lossy(),
      "--out",
      &project_out.to_string_lossy(),
    ],
    &project,
  );
  assert!(
    language.status.success(),
    "pact build under [language] failed on sugared contract:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&language.stdout),
    String::from_utf8_lossy(&language.stderr)
  );
  assert!(project_out.join("dist/kadena/sugared-vault.pact").is_file());
}

#[test]
fn build_target_kadena_refuses_witness_parameters() {
  let dir = scratch("build-kadena-witness");
  let src = SUGARED_VAULT_PACT.replace("bonus:u64)", "(witness bonus:u64))");
  let src_file = write_src(&dir, "witness_vault.pact", &src);
  let out_dir = dir.join("out");
  let build = pact(
    &[
      "build",
      &src_file.to_string_lossy(),
      "--target",
      "kadena",
      "--out",
      &out_dir.to_string_lossy(),
    ],
    &dir,
  );
  let stdout = String::from_utf8_lossy(&build.stdout);
  let stderr = String::from_utf8_lossy(&build.stderr);
  assert!(
    !build.status.success(),
    "pact build --target kadena emitted a witness parameter:\nstdout: {stdout}\nstderr: {stderr}"
  );
  assert!(
    format!("{stdout}{stderr}")
      .contains("`deposit` has witness parameters `bonus`, which target `kadena` would make public"),
    "stdout: {stdout}\nstderr: {stderr}"
  );
  assert!(!out_dir.join("dist/kadena/sugared-vault.pact").exists());
}

#[test]
fn build_target_kadena_refuses_field_in_an_interface() {
  let dir = scratch("build-kadena-interface-field");
  let src_file = write_src(
    &dir,
    "points.pact",
    "(interface points (defun add:field (a:field b:field)))\n(module adder g (defcap g () true) (defun add:integer (a:integer b:integer) (+ a b)))\n",
  );
  let out_dir = dir.join("out");
  let build = pact(
    &[
      "build",
      &src_file.to_string_lossy(),
      "--target",
      "kadena",
      "--out",
      &out_dir.to_string_lossy(),
    ],
    &dir,
  );
  let output = format!(
    "{}{}",
    String::from_utf8_lossy(&build.stdout),
    String::from_utf8_lossy(&build.stderr)
  );
  assert!(
    !build.status.success(),
    "pact build --target kadena emitted a field signature:\n{output}"
  );
  assert!(
    output.contains("parameter `a` of `add` has type `field`, which target `kadena` does not support"),
    "{output}"
  );
  assert!(!out_dir.join("dist/kadena/adder.pact").exists());
}

#[test]
fn build_target_kadena_skips_gov_cap_when_table_read_and_dedups_create_table() {
  let dir = scratch("build-kadena-table-gov");
  let gov_reads_table_src = r#"
(module table-gov GOV
  (defcap GOV ()
    (let ((row (read cfg "k")))
      (at "ok" row)))
  (defschema cfg-row ok:bool)
  (deftable cfg:{cfg-row})
  (defledger counter:counter)
  (definit (n:u64)
    (write cfg "k" { "ok": true })
    (ledger.inc counter n))
)
(if (read-msg "upgrade") "ok" (create-table cfg))
"#;
  let gov_file = write_src(&dir, "table_gov.pact", gov_reads_table_src);
  let gov_out = dir.join("gov-out");
  let gov_build = pact(
    &[
      "build",
      &gov_file.to_string_lossy(),
      "--target",
      "kadena",
      "--out",
      &gov_out.to_string_lossy(),
    ],
    &dir,
  );
  assert!(
    gov_build.status.success(),
    "table-gov build failed:\nstderr: {}",
    String::from_utf8_lossy(&gov_build.stderr)
  );
  let gov_emitted = match std::fs::read_to_string(gov_out.join("dist/kadena/table-gov.pact")) {
    Ok(s) => s,
    Err(e) => panic!("failed reading table-gov emitted pact: {e}"),
  };
  assert!(
    !gov_emitted.contains("(with-capability (GOV)"),
    "governance cap reading module table must not wrap init body:\n{gov_emitted}"
  );
  assert_eq!(
    gov_emitted.matches("(create-table cfg)").count(),
    1,
    "existing top-level create-table must not be duplicated:\n{gov_emitted}"
  );
  assert_eq!(
    gov_emitted.matches("(create-table counter)").count(),
    1,
    "counter table must be created once in footer:\n{gov_emitted}"
  );
}

#[test]
fn build_midnight_compiles_all_three_owlid_contracts_via_cli() {
  let dir = scratch("owlid-midnight-cli");
  let out_dir = dir.join("out");
  let owlid_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../kda-pact-target-midnight/tests/owlid");

  for (pact_file, mod_dir) in [
    ("trust-registry.pact", "trust_registry"),
    ("identity-registry.pact", "identity_registry"),
    ("predicate-registry.pact", "predicate_registry"),
  ] {
    let src_path = owlid_dir.join(pact_file);
    let res = pact(
      &[
        "build",
        &src_path.to_string_lossy(),
        "--target",
        "midnight",
        "--out",
        &out_dir.to_string_lossy(),
      ],
      &dir,
    );
    assert!(
      res.status.success(),
      "pact build --target midnight failed for {pact_file}:\nstdout: {}\nstderr: {}",
      String::from_utf8_lossy(&res.stdout),
      String::from_utf8_lossy(&res.stderr)
    );
    let compiler_dir = out_dir.join("managed").join(mod_dir).join("compiler");
    assert!(
      compiler_dir.join("contract.mpir").is_file(),
      "missing contract.mpir for {pact_file}"
    );
    assert!(
      compiler_dir.join("contract-info.json").is_file(),
      "missing contract-info.json for {pact_file}"
    );
    assert!(
      compiler_dir.join("contract-manifest.json").is_file(),
      "missing contract-manifest.json for {pact_file}"
    );
  }
}

#[test]
fn build_target_kadena_desugars_ledger_dec_and_ledger_lookup_and_executes_in_vm() {
  let dir = scratch("kadena-dec-lookup");
  let src = r#"
(module dec-lookup-demo GOV
  (defcap GOV () true)

  (defledger stock:counter)
  (defledger prices:(map string u64))

  (definit ()
    (ledger.inc stock 10)
    (ledger.put prices "apple" 42))

  (defcircuit remove-stock:integer (n:u64)
    (ledger.dec stock n)
    (ledger.read stock))

  (defcircuit lookup-price:integer (item:string)
    (match (ledger.lookup prices item)
      ((some p) p)
      (none -1)))
)
"#;
  let src_file = write_src(&dir, "dec_lookup.pact", src);
  let out_dir = dir.join("out");
  let build = pact(
    &[
      "build",
      &src_file.to_string_lossy(),
      "--target",
      "kadena",
      "--out",
      &out_dir.to_string_lossy(),
    ],
    &dir,
  );
  assert!(
    build.status.success(),
    "kadena build failed:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&build.stdout),
    String::from_utf8_lossy(&build.stderr)
  );
  let emitted_path = out_dir.join("dist/kadena/dec-lookup-demo.pact");
  let emitted = match std::fs::read_to_string(&emitted_path) {
    Ok(s) => s,
    Err(e) => panic!("failed reading emitted pact: {e}"),
  };
  assert!(emitted.contains("with-default-read stock \"count\""));
  assert!(emitted.contains("with-default-read prices"));

  let repl_script = format!(
    r#"(begin-tx)
(env-data {{ "upgrade": false }})
(load "{}")
(commit-tx)
(begin-tx)
(expect "dec reduces counter from 10 to 7" 7 (dec-lookup-demo.remove-stock 3))
(expect "lookup finds existing key" 42 (dec-lookup-demo.lookup-price "apple"))
(expect "lookup returns none for missing key" -1 (dec-lookup-demo.lookup-price "pear"))
(commit-tx)
"#,
    emitted_path.to_string_lossy()
  );
  let repl_file = write_src(&dir, "verify.repl", &repl_script);
  let run = pact(&["run", &repl_file.to_string_lossy()], &dir);
  assert!(
    run.status.success(),
    "emitted Kadena L1 dec/lookup failed in Pact VM:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&run.stdout),
    String::from_utf8_lossy(&run.stderr)
  );
}

#[test]
fn pact_test_multi_target_cli_runs_kadena_midnight_zkir_and_kadena_zk_prove() {
  let dir = scratch("multi-target-cli");

  let vault_pact = r#"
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
    (ledger.inc total amount)
    (ledger.read total))

  (defcircuit get-total:u64 ()
    (ledger.read total))
)
"#;

  let vault_repl = r#"
(begin-tx "deploy")
(env-keys ["owner-pk"])
(env-data {
  "upgrade": false,
  "initial-owner": { "keys": ["owner-pk"], "pred": "keys-all" }
})
(env-init {
  "initial-owner": { "secret": "4242424242424242424242424242424242424242424242424242424242424242" }
})
(env-witness {
  "wit_guard_sk": "4242424242424242424242424242424242424242424242424242424242424242"
})
(load "shielded-vault.pact")
(expect "deposit 15" 15 (shielded-vault.deposit 15))
(expect "total is 15" 15 (shielded-vault.get-total))
(expect-privacy-clean 'shielded-vault)
(commit-tx)
"#;

  let _ = write_src(&dir, "shielded-vault.pact", vault_pact);
  let vault_repl_path = write_src(&dir, "shielded-vault.repl", vault_repl);

  // 1. `pact test --target kadena`
  let kadena = pact(
    &["test", &vault_repl_path.to_string_lossy(), "--target", "kadena"],
    &dir,
  );
  assert!(
    kadena.status.success(),
    "pact test --target kadena failed:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&kadena.stdout),
    String::from_utf8_lossy(&kadena.stderr)
  );

  // 2. `pact test --target midnight --verify-zkir --privacy-audit fail`
  let midnight = pact(
    &[
      "test",
      &vault_repl_path.to_string_lossy(),
      "--target",
      "midnight",
      "--verify-zkir",
      "--privacy-audit",
      "fail",
    ],
    &dir,
  );
  assert!(
    midnight.status.success(),
    "pact test --target midnight --verify-zkir failed:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&midnight.stdout),
    String::from_utf8_lossy(&midnight.stderr)
  );

  // 3. `pact.toml` `[project].target = "midnight"` auto-selects midnight without `--target`.
  let proj_dir = scratch("midnight-toml-default");
  let _ = write_src(
    &proj_dir,
    "pact.toml",
    "[project]\nname = \"vault-demo\"\ncontracts = [\"shielded-vault.pact\"]\ntarget = \"midnight\"\n",
  );
  let _ = write_src(&proj_dir, "shielded-vault.pact", vault_pact);
  let proj_repl = write_src(&proj_dir, "shielded-vault.repl", vault_repl);
  let auto_midnight = pact(&["test", &proj_repl.to_string_lossy(), "--verify-zkir"], &proj_dir);
  assert!(
    auto_midnight.status.success(),
    "pact test with pact.toml target=midnight failed:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&auto_midnight.stdout),
    String::from_utf8_lossy(&auto_midnight.stderr)
  );
}

#[test]
fn pact_test_kadena_zk_prove_cli_runs_real_groth16() {
  let dir = scratch("kadena-zk-prove-cli");
  let secret = Integer::from(98_765_i64);
  let amount = Integer::from(7_i64);
  let commitment = match poseidon(&[secret.to_big(), amount.to_big()]) {
    Ok(h) => Integer::from(h),
    Err(err) => panic!("poseidon failed: {err}"),
  };
  let _ = write_src(&dir, "poseidon.pact", POSEIDON_PREIMAGE_PACT);
  let poseidon_repl = format!(
    r#"
(begin-tx "groth16-cli")
(load "poseidon.pact")
(env-witness {{ "secret": 98765, "amount": 7 }})
(expect "BN254 Groth16 prove+verify via CLI --prove" true (poseidon-preimage.prove-preimage {commitment}))
(expect-zk-constraints "poseidon R1CS bound" 'poseidon-preimage "prove-preimage" 1000)
(commit-tx)
"#
  );
  let poseidon_repl_path = write_src(&dir, "poseidon.repl", &poseidon_repl);
  let zk_out = pact(
    &[
      "test",
      &poseidon_repl_path.to_string_lossy(),
      "--target",
      "kadena-zk",
      "--prove",
    ],
    &dir,
  );
  assert!(
    zk_out.status.success(),
    "pact test --target kadena-zk --prove failed:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&zk_out.stdout),
    String::from_utf8_lossy(&zk_out.stderr)
  );
}

#[test]
fn pact_run_without_a_target_loads_sugar_as_pact_5_does() {
  let dir = scratch("default-pact-5");
  let _ = write_src(
    &dir,
    "sugar.pact",
    "(module sugar g (defcap g () true) (defun f:integer (x:integer) (when (> x 0) 1) 2))",
  );
  let repl = write_src(&dir, "sugar.repl", "(begin-tx)\n(load \"sugar.pact\")\n(commit-tx)\n");
  let out = pact(&["run", &repl.to_string_lossy()], &dir);
  let output = format!(
    "{}{}",
    String::from_utf8_lossy(&out.stdout),
    String::from_utf8_lossy(&out.stderr)
  );
  assert!(
    !out.status.success(),
    "Pact 5 has no `when`, yet the load succeeded:\n{output}"
  );
  assert!(output.contains("Cannot find module:  when"), "{output}");
}

//! End-to-end integration tests proving real BN254 Groth16 circuits generated
//! from Pact `@model [(zk)]` functions, verifying emitted pure-Pact 5.4.1
//! verifiers directly inside `kda-pact-vm` / `kda-pact-repl` with table gas
//! metering, testing the standard shielded pool module, testing compositional
//! Picus SMT auditing, and testing `KadenaZkBackend`.

use std::collections::BTreeMap;
use std::sync::Arc;

use ark_bn254::{Fq, Fr};
use ark_ff::PrimeField;
use kda_pact_crypto::poseidon;
use kda_pact_crypto::zk_verify::ZkVerifyError;
use kda_pact_ir::{DefKind, LowerEnv, LowerError, Module, ModuleData, SourceName, SourceText, Span, TopLevel, lower};
use kda_pact_num::Integer;
use kda_pact_repl::{Capture, Repl, ReplConfig};
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{Entry, LineIndex, parse};
use kda_pact_target::{
  ArtifactContent, CompileContext, TargetBackend, ZK_MODULE_SOURCE, ZK_VIRTUAL_URI, parse_module_meta,
};
use kda_pact_typecheck::{ModuleSource, check_module};
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};
use kda_pact_verify::ff_audit::{AuditError, AuditOutcome};
use kda_pact_zk_ir::{CircuitIr, FieldKind, Gate, WireId, lower_function, synthesize_r1cs_witness};
use kda_pact_zk_kadena::{
  ACTION_TRANSACT, ACTION_UNSHIELD, BN254_FQ_DEC, BN254_FR_DEC, DeterministicTestRng, G1Coords, G2Coords,
  Getrandom03Rng, KadenaZkBackend, ZkKadenaError, audit_circuit, audit_witness_uniqueness, emit_circuit_audit_smtlib,
  emit_pact_groth16_verifier, emit_shielded_pool_module, prove, setup, verify_native,
};
use num_bigint::{BigInt, BigUint};

#[derive(Default)]
struct TestLoader {
  modules: BTreeMap<ModuleName, ModuleData>,
  top: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
}

impl TestLoader {
  fn with_zk() -> Self {
    let mut loader = Self::default();
    let _ = loader.load_module(ZK_VIRTUAL_URI, ZK_MODULE_SOURCE);
    loader
  }

  fn load_module(&mut self, file: &str, text: &str) -> Arc<Module> {
    let parsed = parse(text, Entry::Program);
    if let Some(err) = parsed.consensus_error() {
      panic!("syntax error in {file}: {}", err.message(text, &parsed.tokens));
    }
    let lines = LineIndex::new(text);
    let source_name = SourceName::new(file);
    let source = SourceText {
      name: &source_name,
      text,
      lines: &lines,
    };
    let mut last_module: Option<Arc<Module>> = None;
    for item in SourceFile::new(text, &parsed).items() {
      match item {
        Item::Module(_) | Item::Interface(_) | Item::Use(_) => {
          let lowered = match lower(item, source, self) {
            Ok(l) => l,
            Err(err) => panic!("lowering error in {file}: {err}"),
          };
          if let TopLevel::Module(m) = lowered.top_level {
            let m = Arc::new(m);
            for def in &m.defs {
              self.top.insert(
                Text::from(def.name()),
                (
                  FullyQualifiedName {
                    module: m.name.clone(),
                    name: Text::from(def.name()),
                    hash: m.hash.clone(),
                  },
                  def.kind(),
                ),
              );
            }
            self.modules.insert(m.name.clone(), ModuleData::Module(m.clone()));
            last_module = Some(m);
          }
        },
        Item::Expr(_) | Item::Defun(_) | Item::Defconst(_) => {},
      }
    }
    match last_module {
      Some(m) => m,
      None => panic!("no module found in {file}"),
    }
  }
}

impl LowerEnv for TestLoader {
  type Error = LowerError;

  fn namespace(&self) -> Option<NamespaceName> {
    None
  }

  fn tx_hash(&self) -> Hash {
    Hash(Arc::from(&[0_u8; 32][..]))
  }

  fn lookup_module_data(&mut self, name: &ModuleName, _span: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.modules.get(name).cloned())
  }

  fn lookup_module(&mut self, name: &ModuleName, _span: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.modules.get(name).cloned())
  }

  fn top_level(&self, name: &str) -> Option<(FullyQualifiedName, DefKind)> {
    self.top.get(name).cloned()
  }

  fn bind_top_level(&mut self, name: Text, fqn: FullyQualifiedName, kind: DefKind) {
    self.top.insert(name, (fqn, kind));
  }
}

impl ModuleSource for TestLoader {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.modules.get(name).cloned()
  }
}

fn poseidon_int(inputs: &[Integer]) -> Integer {
  let bigs: Vec<BigInt> = inputs.iter().map(Integer::to_big).collect();
  match poseidon(&bigs) {
    Ok(h) => Integer::from_big(h),
    Err(err) => panic!("poseidon failed: {err}"),
  }
}

#[test]
fn bn254_field_modulus_constants_match_arkworks() {
  let fq: BigUint = Fq::MODULUS.into();
  let fr: BigUint = Fr::MODULUS.into();
  assert_eq!(BN254_FQ_DEC, fq.to_string());
  assert_eq!(BN254_FR_DEC, fr.to_string());
}

fn assert_verifier_adversarial_cases(
  repl: &mut Repl,
  proof_coords: &kda_pact_zk_kadena::ProofCoords,
  commitment: &Integer,
  tampered_commitment: &Integer,
  aliased_commitment: &Integer,
) {
  let proof_lit = proof_coords.to_pact_literal();
  let Some(base_field_mod) = Integer::parse(BN254_FQ_DEC) else {
    panic!("invalid BN254_FQ_DEC");
  };
  let Some(ax) = Integer::parse(&proof_coords.a.x) else {
    panic!("invalid proof.a.x");
  };
  let non_canonical_ax = &ax + &base_field_mod;
  let non_canonical_proof_lit = format!(
    "{{ 'a: {{ 'x: {non_canonical_ax}, 'y: {} }}, 'b: {}, 'c: {} }}",
    proof_coords.a.y,
    proof_coords.b.to_pact_literal(),
    proof_coords.c.to_pact_literal()
  );
  let bad_g2_arity_proof_lit = format!(
    "{{ 'a: {}, 'b: {{ 'x: [{} {} 0], 'y: [{} {}] }}, 'c: {} }}",
    proof_coords.a.to_pact_literal(),
    proof_coords.b.x[0],
    proof_coords.b.x[1],
    proof_coords.b.y[0],
    proof_coords.b.y[1],
    proof_coords.c.to_pact_literal()
  );

  let adversarial_script = format!(
    "(begin-tx \"adversarial\")\n\
     (expect \"enforce-proof succeeds on valid proof\" true (preimage-verifier.enforce-proof {proof_lit} [{commitment} 1]))\n\
     (expect \"tampered public input returns false\" false (preimage-verifier.verify-proof {proof_lit} [{tampered_commitment} 1]))\n\
     (expect-failure \"enforce-proof rejects tampered input\" \"Groth16 proof verification failed\" (preimage-verifier.enforce-proof {proof_lit} [{tampered_commitment} 1]))\n\
     (expect \"tampered output wire returns false\" false (preimage-verifier.verify-proof {proof_lit} [{commitment} 0]))\n\
     (expect \"input + BN254_FR aliasing attack rejected\" false (preimage-verifier.verify-proof {proof_lit} [{aliased_commitment} 1]))\n\
     (expect-failure \"enforce-proof rejects input + BN254_FR aliasing\" \"Groth16 proof verification failed\" (preimage-verifier.enforce-proof {proof_lit} [{aliased_commitment} 1]))\n\
     (expect \"negative public input rejected\" false (preimage-verifier.verify-proof {proof_lit} [-1 1]))\n\
     (expect \"wrong public input count rejected\" false (preimage-verifier.verify-proof {proof_lit} [{commitment}]))\n\
     (expect \"non-canonical G1 coordinate rejected\" false (preimage-verifier.verify-proof {non_canonical_proof_lit} [{commitment} 1]))\n\
     (expect \"G2 unreduced polynomial arity != 2 rejected\" false (preimage-verifier.verify-proof {bad_g2_arity_proof_lit} [{commitment} 1]))\n\
     (commit-tx)\n"
  );
  if let Err(err) = repl.eval(&adversarial_script) {
    panic!("adversarial verifier checks failed in kda-pact-repl:\n{err}");
  }
}

fn run_verifier_in_repl_with_gas_check(
  verifier_src: &str,
  bundle: &kda_pact_zk_kadena::Groth16ProofBundle,
  commitment: &Integer,
  tampered_commitment: &Integer,
  aliased_commitment: &Integer,
) {
  let proof_lit = bundle.proof_coords.to_pact_literal();
  let mut repl = Repl::new(ReplConfig::default().with_gas_report(), Capture::default());
  let load_script = format!("(begin-tx \"deploy\")\n{verifier_src}\n(commit-tx)\n");
  if let Err(err) = repl.eval(&load_script) {
    panic!("loading emitted verifier in kda-pact-repl failed:\n{err}");
  }

  let gas_before = repl.milligas();
  let verify_valid_script = format!(
    "(begin-tx \"verify-valid\")\n\
     (expect \"valid Groth16 proof verifies in Pact VM\" true (preimage-verifier.verify-proof {proof_lit} [{commitment} 1]))\n\
     (commit-tx)\n"
  );
  if let Err(err) = repl.eval(&verify_valid_script) {
    panic!("valid proof execution failed in kda-pact-repl:\n{err}");
  }
  let gas_after = repl.milligas();
  let verify_gas = kda_pact_vm::gas::to_gas(gas_after.saturating_sub(gas_before));
  println!("pure-Pact 5.4.1 Groth16 verify-proof table gas: {verify_gas}");
  assert!(
    verify_gas > 0 && verify_gas < 5_000,
    "expected pure-Pact Groth16 verify-proof gas to be in (0, 5000), got {verify_gas} gas"
  );

  assert_verifier_adversarial_cases(
    &mut repl,
    &bundle.proof_coords,
    commitment,
    tampered_commitment,
    aliased_commitment,
  );

  let failures = repl.failures();
  assert!(failures.is_empty(), "REPL expectation failures: {failures:?}");
}

#[test]
fn e2e_groth16_poseidon_preimage_verified_in_pact_vm_and_native() {
  // 1. Real Pact 5.4.1 `@model [(zk)]` function proving knowledge of a BN254
  //    Poseidon preimage `(secret, amount)` matching public `commitment`.
  let pact_circuit_src = r#"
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

  let mut loader = TestLoader::with_zk();
  let module = loader.load_module("poseidon-preimage.pact", pact_circuit_src);
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "meta diagnostics: {meta_diags:?}");

  let circuit = match lower_function(&module, &meta, "prove-preimage", FieldKind::Bn254Fr) {
    Ok(c) => c,
    Err(diags) => panic!("lowering failed: {diags:?}"),
  };

  let secret = Integer::from(9_876_543_210_i64);
  let amount = Integer::from(42_000_i64);
  let commitment = poseidon_int(&[secret.clone(), amount.clone()]);

  let mut pub_vals = BTreeMap::new();
  pub_vals.insert("commitment".to_owned(), commitment.clone());
  let mut priv_vals = BTreeMap::new();
  priv_vals.insert("secret".to_owned(), secret);
  priv_vals.insert("amount".to_owned(), amount);

  let (r1cs, witness) = match synthesize_r1cs_witness(&circuit, &pub_vals, &priv_vals) {
    Ok(pair) => pair,
    Err(err) => panic!("R1CS witness synthesis failed: {err}"),
  };

  // 2. Real BN254 Groth16 setup + proof generation.
  let mut setup_rng = DeterministicTestRng::from_label(b"e2e-poseidon-preimage-setup");
  let keys = match setup(&r1cs, &mut setup_rng) {
    Ok(k) => k,
    Err(err) => panic!("Groth16 setup failed: {err}"),
  };
  // Public wires: [commitment, aliased output wire (= 1)].
  assert_eq!(keys.public_input_count, 2);

  let mut prove_rng = DeterministicTestRng::from_label(b"e2e-poseidon-preimage-prove");
  let bundle = match prove(&r1cs, &witness, &keys.pk, &mut prove_rng) {
    Ok(b) => b,
    Err(err) => panic!("Groth16 prove failed: {err}"),
  };

  // 3. Native verification through `kda_pact_crypto::zk_verify` (Chainweb Tier 2).
  let valid_inputs = [commitment.clone(), Integer::ONE];
  assert_eq!(verify_native(&keys.vk, &bundle.proof, &valid_inputs), Ok(true));
  let tampered_commitment = &commitment + &Integer::ONE;
  assert_eq!(
    verify_native(&keys.vk, &bundle.proof, &[tampered_commitment.clone(), Integer::ONE]),
    Ok(false)
  );
  // Forging the return value (0 instead of 1) MUST also fail Groth16 verification!
  assert_eq!(
    verify_native(&keys.vk, &bundle.proof, &[commitment.clone(), Integer::ZERO]),
    Ok(false)
  );
  let scalar_field_mod = FieldKind::Bn254Fr.modulus();
  let aliased_commitment = &commitment + &scalar_field_mod;
  assert_eq!(
    verify_native(&keys.vk, &bundle.proof, &[aliased_commitment.clone(), Integer::ONE]),
    Err(ZkKadenaError::Verify(ZkVerifyError::NonCanonicalPublicInput {
      index: 0
    }))
  );

  // 4. Emit hardened pure-Pact 5.4.1 verifier module and typecheck it.
  let verifier_src = match emit_pact_groth16_verifier(
    "preimage-verifier",
    "GOVERNANCE",
    &keys.vk_coords,
    keys.public_input_count,
  ) {
    Ok(src) => src,
    Err(err) => panic!("emit_pact_groth16_verifier failed: {err}"),
  };
  assert!(
    verifier_src.contains("Verifier module is immutable"),
    "emitted verifier must default to immutable governance"
  );
  let mut tc_loader = TestLoader::default();
  let verifier_mod = tc_loader.load_module("preimage-verifier.pact", &verifier_src);
  let tc_report = check_module(&verifier_mod, &tc_loader);
  assert!(
    tc_report.is_ok(),
    "emitted verifier failed typecheck: {:?}",
    tc_report.diagnostics
  );

  // 5. Execute the emitted pure-Pact verifier directly inside `kda-pact-vm` / `kda-pact-repl`.
  run_verifier_in_repl_with_gas_check(
    &verifier_src,
    &bundle,
    &commitment,
    &tampered_commitment,
    &aliased_commitment,
  );
}

#[test]
fn getrandom03_rng_works_with_groth16_setup_and_prove() {
  let mut circuit = CircuitIr::new("square", FieldKind::Bn254Fr);
  let y = circuit.add_public_input("y", None);
  let x = circuit.add_witness("x", None);
  let sq = circuit.alloc_wire();
  circuit.push_gate(Gate::Mul { out: sq, a: x, b: x });
  circuit.push_gate(Gate::AssertEq { a: sq, b: y });
  circuit.outputs.push(sq);

  let mut pub_vals = BTreeMap::new();
  pub_vals.insert("y".to_owned(), Integer::from(49));
  let mut priv_vals = BTreeMap::new();
  priv_vals.insert("x".to_owned(), Integer::from(7));

  let (r1cs, witness) = match synthesize_r1cs_witness(&circuit, &pub_vals, &priv_vals) {
    Ok(pair) => pair,
    Err(err) => panic!("R1CS synthesis failed: {err}"),
  };

  let mut os_rng = Getrandom03Rng::new();
  let keys = match setup(&r1cs, &mut os_rng) {
    Ok(k) => k,
    Err(err) => panic!("setup with Getrandom03Rng failed: {err}"),
  };
  let bundle = match prove(&r1cs, &witness, &keys.pk, &mut os_rng) {
    Ok(b) => b,
    Err(err) => panic!("prove with Getrandom03Rng failed: {err}"),
  };
  // Public wires: [y (=49), output sq (=49)].
  assert_eq!(
    verify_native(&keys.vk, &bundle.proof, &[Integer::from(49), Integer::from(49)]),
    Ok(true)
  );
  // Forging output sq != 49 MUST fail!
  assert_eq!(
    verify_native(&keys.vk, &bundle.proof, &[Integer::from(49), Integer::from(50)]),
    Ok(false)
  );
}

fn pact_hash_to_fr(s: &str) -> Integer {
  let digest = kda_pact_crypto::blake2b_256(s.as_bytes());
  let raw = BigUint::from_bytes_be(&digest);
  let fr = Integer::from_big(BigInt::from(raw));
  fr.mod_floor(&FieldKind::Bn254Fr.modulus()).unwrap_or(Integer::ZERO)
}

fn build_pool_test_circuit() -> (CircuitIr, kda_pact_zk_kadena::Groth16Keys) {
  let mut pool_circuit = CircuitIr::new("pool-tx", FieldKind::Bn254Fr);
  let act = pool_circuit.add_public_input("action", None);
  let r = pool_circuit.add_public_input("root", None);
  let nf = pool_circuit.add_public_input("nullifier", None);
  let p1 = pool_circuit.add_public_input("payload1", None);
  let p2 = pool_circuit.add_public_input("payload2", None);
  let sec = pool_circuit.add_witness("secret", None);
  let s1 = pool_circuit.alloc_wire();
  pool_circuit.push_gate(Gate::Add { out: s1, a: act, b: r });
  let s2 = pool_circuit.alloc_wire();
  pool_circuit.push_gate(Gate::Add { out: s2, a: nf, b: p1 });
  let s3 = pool_circuit.alloc_wire();
  pool_circuit.push_gate(Gate::Add { out: s3, a: p2, b: sec });
  let prod = pool_circuit.alloc_wire();
  pool_circuit.push_gate(Gate::Mul {
    out: prod,
    a: s1,
    b: s2,
  });
  let prod2 = pool_circuit.alloc_wire();
  pool_circuit.push_gate(Gate::Mul {
    out: prod2,
    a: prod,
    b: s3,
  });
  let _ = prod2;
  pool_circuit.outputs.push(act);

  let r1cs = match kda_pact_zk_ir::export_r1cs(&pool_circuit) {
    Ok(r) => r,
    Err(err) => panic!("export_r1cs failed: {err}"),
  };
  assert_eq!(r1cs.public_wires.len(), 5);
  let mut rng = DeterministicTestRng::from_label(b"shielded-pool-test-vk");
  let keys = match setup(&r1cs, &mut rng) {
    Ok(k) => k,
    Err(err) => panic!("setup failed: {err}"),
  };
  assert_eq!(keys.public_input_count, 5);
  (pool_circuit, keys)
}

fn prove_pool_action(
  pool_circuit: &CircuitIr,
  pk: &kda_pact_zk_kadena::ProvingKeyBytes,
  action: u64,
  root: &Integer,
  nf: &Integer,
  p1_v: &Integer,
  p2_v: &Integer,
) -> String {
  let mut pub_m = BTreeMap::new();
  pub_m.insert("action".to_owned(), Integer::from(i64::try_from(action).unwrap_or(0)));
  pub_m.insert("root".to_owned(), root.clone());
  pub_m.insert("nullifier".to_owned(), nf.clone());
  pub_m.insert("payload1".to_owned(), p1_v.clone());
  pub_m.insert("payload2".to_owned(), p2_v.clone());
  let mut priv_m = BTreeMap::new();
  priv_m.insert("secret".to_owned(), Integer::from(42_i64));
  let (r, w) = match synthesize_r1cs_witness(pool_circuit, &pub_m, &priv_m) {
    Ok(pair) => pair,
    Err(err) => panic!("pool witness synthesis failed: {err}"),
  };
  let mut prng = DeterministicTestRng::from_label(b"pool-prove");
  let b = match prove(&r, &w, pk, &mut prng) {
    Ok(b) => b,
    Err(err) => panic!("pool prove failed: {err}"),
  };
  b.proof_coords.to_pact_literal()
}

fn poseidon_root_depth4(leaf0: Integer, leaf1: Integer) -> Integer {
  let z0 = Integer::ZERO;
  let z1 = poseidon_int(&[z0.clone(), z0]);
  let z2 = poseidon_int(&[z1.clone(), z1.clone()]);
  let z3 = poseidon_int(&[z2.clone(), z2.clone()]);
  let h0 = poseidon_int(&[leaf0, leaf1]);
  let h1 = poseidon_int(&[h0, z1]);
  let h2 = poseidon_int(&[h1, z2]);
  poseidon_int(&[h2, z3])
}

#[test]
fn shielded_pool_module_parses_lowers_typechecks_and_runs_full_adversarial_lifecycle_in_pact_repl() {
  let (pool_circuit, keys) = build_pool_test_circuit();
  let verifier_src = match emit_pact_groth16_verifier("pool-verifier", "GOVERNANCE", &keys.vk_coords, 5) {
    Ok(s) => s,
    Err(err) => panic!("emit_pact_groth16_verifier failed: {err}"),
  };
  let pool_src = emit_shielded_pool_module("zk-shielded-pool", "pool-verifier", 4);

  // 1. Parse, lower, and typecheck both modules cleanly.
  let mut loader = TestLoader::default();
  let verifier_mod = loader.load_module("pool-verifier.pact", &verifier_src);
  let verifier_tc = check_module(&verifier_mod, &loader);
  assert!(
    verifier_tc.is_ok(),
    "verifier typecheck failed: {:?}",
    verifier_tc.diagnostics
  );
  let pool_mod = loader.load_module("zk-shielded-pool.pact", &pool_src);
  let pool_tc = check_module(&pool_mod, &loader);
  assert!(
    pool_tc.is_ok(),
    "shielded pool typecheck failed: {:?}",
    pool_tc.diagnostics
  );

  // 2. Compute expected Poseidon Merkle roots and real Groth16 proofs.
  let note_commitment = Integer::from(123_456_789_i64);
  let shield_amount = Integer::from(100_i64);
  let bound_leaf = poseidon_int(&[note_commitment.clone(), shield_amount.clone()]);
  let root1 = poseidon_root_depth4(bound_leaf.clone(), Integer::ZERO);

  let nullifier1 = Integer::from(777_001_i64);
  let out_cm = Integer::from(999_001_i64);
  let transact_proof_lit = prove_pool_action(
    &pool_circuit,
    &keys.pk,
    ACTION_TRANSACT,
    &root1,
    &nullifier1,
    &out_cm,
    &Integer::ZERO,
  );
  let root2 = poseidon_root_depth4(bound_leaf, out_cm.clone());

  let nullifier2 = Integer::from(777_002_i64);
  let unshield_amount = Integer::from(40_i64);
  let alice_hash = pact_hash_to_fr("alice");
  let unshield_proof_lit = prove_pool_action(
    &pool_circuit,
    &keys.pk,
    ACTION_UNSHIELD,
    &root2,
    &nullifier2,
    &unshield_amount,
    &alice_hash,
  );

  let mut repl = Repl::new(ReplConfig::default().with_gas_report(), Capture::default());
  let script = format!(
    "(begin-tx \"deploy-pool\")\n\
     {verifier_src}\n\
     {pool_src}\n\
     (create-table zk-shielded-pool.pool-state)\n\
     (create-table zk-shielded-pool.root-slots)\n\
     (create-table zk-shielded-pool.known-roots)\n\
     (create-table zk-shielded-pool.nullifiers)\n\
     (create-table zk-shielded-pool.commitments)\n\
     (create-table zk-shielded-pool.unshielded-balances)\n\
     (commit-tx)\n\
     (begin-tx \"run-pool\")\n\
     (expect \"init pool\" \"Shielded pool initialized\" (zk-shielded-pool.init-pool))\n\
     (expect \"initial root is known\" true (zk-shielded-pool.is-known-root (zk-shielded-pool.get-current-root)))\n\
     (expect-failure \"unauthorized direct record-root rejected\" (zk-shielded-pool.record-root 1 12345))\n\
     (expect-failure \"unauthorized direct insert-leaf rejected\" (zk-shielded-pool.insert-leaf 12345))\n\
     (expect-failure \"unauthorized direct spend-nullifier rejected\" (zk-shielded-pool.spend-nullifier 12345))\n\
     (expect \"shield leaf binds amount and updates Poseidon Merkle root\" {root1} (zk-shielded-pool.shield {note_commitment} {shield_amount}))\n\
     (expect \"total shielded is 100\" 100 (zk-shielded-pool.get-total-shielded))\n\
     (expect \"new root is known\" true (zk-shielded-pool.is-known-root {root1}))\n\
     (expect \"unknown root rejected\" false (zk-shielded-pool.is-known-root 999999))\n\
     (expect \"hash-to-fr matches Rust\" {alice_hash} (zk-shielded-pool.hash-to-fr \"alice\"))\n\
     (expect \"transact with real Groth16 proof updates root\" {root2} (zk-shielded-pool.transact {transact_proof_lit} {root1} {nullifier1} {out_cm}))\n\
     (expect \"nullifier1 is marked spent\" true (zk-shielded-pool.is-nullifier-spent {nullifier1}))\n\
     (expect-failure \"double-spend nullifier1 rejected\" (zk-shielded-pool.transact {transact_proof_lit} {root1} {nullifier1} {out_cm}))\n\
     (expect-failure \"cross-action replay (transact proof in unshield) rejected\" \"Groth16 proof verification failed\" (zk-shielded-pool.unshield {transact_proof_lit} {root1} {nullifier1} 10 \"alice\"))\n\
     (expect-failure \"unshield front-running to wrong recipient rejected\" \"Groth16 proof verification failed\" (zk-shielded-pool.unshield {unshield_proof_lit} {root2} {nullifier2} {unshield_amount} \"mallory\"))\n\
     (expect \"unshield with real Groth16 proof succeeds\" true (zk-shielded-pool.unshield {unshield_proof_lit} {root2} {nullifier2} {unshield_amount} \"alice\"))\n\
     (expect \"total shielded decremented to 60\" 60 (zk-shielded-pool.get-total-shielded))\n\
     (expect \"alice unshielded balance credited 40\" 40 (zk-shielded-pool.get-unshielded-balance \"alice\"))\n\
     (expect-failure \"double-spend nullifier2 in unshield rejected\" (zk-shielded-pool.unshield {unshield_proof_lit} {root2} {nullifier2} {unshield_amount} \"alice\"))\n\
     (commit-tx)\n"
  );
  if let Err(err) = repl.eval(&script) {
    panic!("shielded pool execution failed in kda-pact-repl:\n{err}");
  }
  let failures = repl.failures();
  assert!(failures.is_empty(), "shielded pool REPL failures: {failures:?}");
}

#[test]
fn h2_codegen_rejects_ic_mismatch_infinity_vk_and_identifier_injection() {
  let mut c = CircuitIr::new("tiny", FieldKind::Bn254Fr);
  let x = c.add_public_input("x", None);
  c.outputs.push(x);
  let r1cs = match kda_pact_zk_ir::export_r1cs(&c) {
    Ok(r) => r,
    Err(err) => panic!("export_r1cs failed: {err}"),
  };
  let mut rng = DeterministicTestRng::from_label(b"h2-test-vk");
  let keys = match setup(&r1cs, &mut rng) {
    Ok(k) => k,
    Err(err) => panic!("setup failed: {err}"),
  };

  // 1. IC length mismatch rejected!
  assert!(matches!(
    emit_pact_groth16_verifier("ok-mod", "GOVERNANCE", &keys.vk_coords, keys.public_input_count + 1),
    Err(ZkKadenaError::InvalidVerifierConfig(_))
  ));

  // 2. Infinity alpha1 rejected!
  let mut bad_alpha = keys.vk_coords.clone();
  bad_alpha.alpha1 = G1Coords {
    x: "0".to_owned(),
    y: "0".to_owned(),
  };
  assert!(matches!(
    emit_pact_groth16_verifier("ok-mod", "GOVERNANCE", &bad_alpha, keys.public_input_count),
    Err(ZkKadenaError::InvalidVerifierConfig(_))
  ));

  // 3. Infinity delta2 rejected!
  let mut bad_delta = keys.vk_coords.clone();
  bad_delta.delta2 = G2Coords {
    x: ["0".to_owned(), "0".to_owned()],
    y: ["0".to_owned(), "0".to_owned()],
  };
  assert!(matches!(
    emit_pact_groth16_verifier("ok-mod", "GOVERNANCE", &bad_delta, keys.public_input_count),
    Err(ZkKadenaError::InvalidVerifierConfig(_))
  ));

  // 4. Pact code injection in module_name or governance rejected!
  assert!(matches!(
    emit_pact_groth16_verifier(
      "evil (defcap X () true)",
      "GOVERNANCE",
      &keys.vk_coords,
      keys.public_input_count
    ),
    Err(ZkKadenaError::InvalidVerifierConfig(_))
  ));
  assert!(matches!(
    emit_pact_groth16_verifier(
      "ok-mod",
      "GOV) (defun steal () 1",
      &keys.vk_coords,
      keys.public_input_count
    ),
    Err(ZkKadenaError::InvalidVerifierConfig(_))
  ));
}

#[test]
fn compositional_picus_audit_proves_unique_and_catches_underconstrained() {
  // 1. Deterministic circuit with compositional `poseidon_2` UF:
  //    out = poseidon_2(pub_x, pub_x + 1)
  let mut deterministic = CircuitIr::new("deterministic-poseidon", FieldKind::Bn254Fr);
  let pub_x = deterministic.add_public_input("x", None);
  let one = deterministic.alloc_wire();
  deterministic.push_gate(Gate::Const {
    out: one,
    value: "1".to_owned(),
  });
  let x_plus_1 = deterministic.alloc_wire();
  deterministic.push_gate(Gate::Add {
    out: x_plus_1,
    a: pub_x,
    b: one,
  });
  let digest = deterministic.alloc_wire();
  deterministic.push_gate(Gate::PoseidonHash {
    out: digest,
    inputs: vec![pub_x, x_plus_1],
  });
  deterministic.outputs.push(digest);

  // Pure SMT-LIB2 emission check (verifies compositional UF naming).
  let Ok(smt) = emit_circuit_audit_smtlib(&deterministic, true) else {
    panic!("emit_circuit_audit_smtlib failed");
  };
  assert!(
    smt.contains("poseidon_2"),
    "expected poseidon_2 UF in SMT output:\n{smt}"
  );

  match audit_circuit(&deterministic, None) {
    Ok(AuditOutcome::Unique) => {},
    other => panic!("expected AuditOutcome::Unique for deterministic circuit, got {other:?}"),
  }

  // 2. Underconstrained circuit:
  //    `out = poseidon_2(x, secret)` where `secret` is an unconstrained witness.
  let mut underconstrained = CircuitIr::new("underconstrained-poseidon", FieldKind::Bn254Fr);
  let pub_x2 = underconstrained.add_public_input("x", None);
  let wit_secret = underconstrained.add_witness("secret", None);
  let digest2 = underconstrained.alloc_wire();
  underconstrained.push_gate(Gate::PoseidonHash {
    out: digest2,
    inputs: vec![pub_x2, wit_secret],
  });
  underconstrained.outputs.push(digest2);

  match audit_circuit(&underconstrained, None) {
    Ok(AuditOutcome::Underconstrained {
      witness_a,
      witness_b,
      output_a,
      output_b,
      ..
    }) => {
      assert_ne!(witness_a.get("secret"), witness_b.get("secret"));
      assert_ne!(
        output_a, output_b,
        "counterexample must exhibit distinct outputs for identical public inputs"
      );
    },
    other => panic!("expected AuditOutcome::Underconstrained for unconstrained Poseidon circuit, got {other:?}"),
  }

  // 3. Compositional MerkleVerify abstraction check (`merkle_verify_2`).
  let mut merkle_circuit = CircuitIr::new("merkle-check", FieldKind::Bn254Fr);
  let m_root = merkle_circuit.add_public_input("root", None);
  let m_leaf = merkle_circuit.add_public_input("leaf", None);
  let s0 = merkle_circuit.add_witness("sib0", None);
  let s1 = merkle_circuit.add_witness("sib1", None);
  let i0 = merkle_circuit.add_witness("idx0", Some(1));
  let i1 = merkle_circuit.add_witness("idx1", Some(1));
  let m_out = merkle_circuit.alloc_wire();
  merkle_circuit.push_gate(Gate::MerkleVerify {
    out: m_out,
    root: m_root,
    leaf: m_leaf,
    depth: 2,
    path_siblings: vec![s0, s1],
    path_indices: vec![i0, i1],
  });
  let m_one = merkle_circuit.alloc_wire();
  merkle_circuit.push_gate(Gate::Const {
    out: m_one,
    value: "1".to_owned(),
  });
  merkle_circuit.push_gate(Gate::AssertEq { a: m_out, b: m_one });
  merkle_circuit.outputs.push(m_out);

  let Ok(merkle_smt) = emit_circuit_audit_smtlib(&merkle_circuit, true) else {
    panic!("emit_circuit_audit_smtlib failed for merkle_circuit");
  };
  assert!(
    merkle_smt.contains("merkle_verify_2"),
    "expected merkle_verify_2 UF in SMT output:\n{merkle_smt}"
  );
  assert_eq!(audit_circuit(&merkle_circuit, None), Ok(AuditOutcome::Unique));
}

#[test]
fn picus_audit_handles_64bit_range_less_than_mod_and_constant_outputs() {
  // 1. C-6: 64-bit RangeCheck + LessThan + Mod are accurately translated (NEVER dropped!)
  //    and proven Unique by Z3 QF_NIA!
  let mut wide_circuit = CircuitIr::new("wide-64-ops", FieldKind::Bn254Fr);
  let a64 = wide_circuit.add_public_input("a", Some(64));
  let b64 = wide_circuit.add_public_input("b", Some(64));
  wide_circuit.push_gate(Gate::RangeCheck { x: a64, bits: 64 });
  wide_circuit.push_gate(Gate::RangeCheck { x: b64, bits: 64 });
  let lt_out = wide_circuit.alloc_wire();
  wide_circuit.push_gate(Gate::LessThan {
    out: lt_out,
    a: a64,
    b: b64,
    bits: 64,
  });
  let mod_out = wide_circuit.alloc_wire();
  wide_circuit.push_gate(Gate::Mod {
    out: mod_out,
    a: a64,
    b: b64,
    bits: 64,
  });
  let combined = wide_circuit.alloc_wire();
  wide_circuit.push_gate(Gate::Add {
    out: combined,
    a: lt_out,
    b: mod_out,
  });
  wide_circuit.outputs.push(combined);

  let Ok(wide_smt) = emit_circuit_audit_smtlib(&wide_circuit, true) else {
    panic!("emit_circuit_audit_smtlib failed for 64-bit circuit");
  };
  assert!(
    wide_smt.contains("18446744073709551616"),
    "64-bit range check must NOT be dropped:\n{wide_smt}"
  );
  assert!(
    wide_smt.contains("ite"),
    "64-bit LessThan must use exact ite comparison:\n{wide_smt}"
  );
  assert_eq!(audit_circuit(&wide_circuit, None), Ok(AuditOutcome::Unique));

  // 5. C-6: Assertion-style circuit returning WireId::ONE MUST be rejected with
  //    TrivialConstantOutputs (no false-positive Unique!), while
  //    `audit_witness_uniqueness` catches the unconstrained witness!
  let mut assertion_circuit = CircuitIr::new("assertion-only", FieldKind::Bn254Fr);
  let _pub_c = assertion_circuit.add_public_input("c", None);
  let _wit_u = assertion_circuit.add_witness("u", None);
  assertion_circuit.outputs.push(WireId::ONE);
  assert_eq!(
    audit_circuit(&assertion_circuit, None),
    Err(AuditError::TrivialConstantOutputs)
  );
  assert!(matches!(
    audit_witness_uniqueness(&assertion_circuit, None),
    Ok(AuditOutcome::Underconstrained { .. })
  ));
}

#[test]
fn kadena_zk_backend_compiles_zk_functions_into_all_artifacts() {
  let src = r#"
(module zk-demo GOVERNANCE
  @model [(target "kadena-zk") (zk-system "groth16-bn254")]

  (defcap GOVERNANCE () true)

  (defun verify-commit:bool (commitment:integer)
    @model [(zk)]
    (let ((secret:integer (zk.witness "secret")))
      (enforce (= (hash-poseidon secret) commitment) "bad commitment")
      true))
)
"#;

  let mut loader = TestLoader::with_zk();
  let module = loader.load_module("zk-demo.pact", src);
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "meta diagnostics: {meta_diags:?}");

  let backend = KadenaZkBackend::new();
  let mut ctx = CompileContext::default();
  ctx
    .options
    .insert("setup-seed".to_owned(), "deterministic-backend-test".to_owned());

  let artifacts = match backend.compile(&module, &meta, &ctx) {
    Ok(a) => a,
    Err(diags) => panic!("KadenaZkBackend::compile failed: {diags:?}"),
  };

  let paths: Vec<&str> = artifacts.iter().map(|a| a.path.as_str()).collect();
  assert_eq!(
    paths,
    vec![
      "artifacts/verify-commit.circuit.json",
      "artifacts/verify-commit.acir.json",
      "artifacts/verify-commit-verifier.pact",
      "artifacts/verify-commit.vk.bin",
      "artifacts/verify-commit.pk.bin",
    ]
  );

  // Confirm emitted verifier Pact artifact includes development setup warning
  // and parses & typechecks cleanly.
  let verifier_text = match &artifacts[2].content {
    ArtifactContent::Text(t) => t,
    ArtifactContent::Binary(_) => panic!("expected text artifact for verifier.pact"),
  };
  assert!(
    verifier_text.contains("WARNING: DEVELOPMENT / TESTING ONLY"),
    "expected development setup warning header in verifier.pact"
  );
  assert!(
    verifier_text.contains("Verifier module is immutable"),
    "expected immutable governance in verifier.pact"
  );
  let mut v_loader = TestLoader::default();
  let v_mod = v_loader.load_module("verify-commit-verifier.pact", verifier_text);
  let report = check_module(&v_mod, &v_loader);
  assert!(
    report.is_ok(),
    "backend verifier failed typecheck: {:?}",
    report.diagnostics
  );
}

//! Comprehensive unit tests for `kda-pact-zk-ir`.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_ir::{DefKind, LowerEnv, LowerError, Module, ModuleData, SourceName, SourceText, Span, TopLevel, lower};
use kda_pact_num::Integer;
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{Entry, LineIndex, parse};
use kda_pact_target::{DIAG_ZK_UNBOUNDED, ZK_MODULE_SOURCE, ZK_VIRTUAL_URI, parse_module_meta};
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};

use crate::acir::export_acir_json;
use crate::ir::{CircuitIr, FieldKind, Gate, SigKind, ZkIrError, bls12_381_fr_modulus, bn254_fr_modulus};
use crate::lower::{lower_function, lower_zk_module, merkle_index_witness_name, merkle_sibling_witness_name};
use crate::r1cs::{check_r1cs_satisfied, export_r1cs, synthesize_r1cs_witness};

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

fn compile_fn(src: &str, fn_name: &str, field: FieldKind) -> CircuitIr {
  let mut loader = TestLoader::with_zk();
  let module = loader.load_module("test.pact", src);
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "unexpected meta diagnostics: {meta_diags:?}");
  match lower_function(&module, &meta, fn_name, field) {
    Ok(c) => c,
    Err(errs) => panic!("lowering `{fn_name}` failed: {errs:?}"),
  }
}

fn ints(pairs: &[(&str, i64)]) -> BTreeMap<String, Integer> {
  pairs.iter().map(|&(k, v)| (k.to_owned(), Integer::from(v))).collect()
}

fn poseidon_ref(inputs: &[Integer]) -> Integer {
  let bigs: Vec<_> = inputs.iter().map(Integer::to_big).collect();
  match kda_pact_crypto::poseidon(&bigs) {
    Ok(h) => Integer::from_big(h),
    Err(err) => panic!("poseidon reference failed: {err}"),
  }
}

#[test]
fn field_moduli_match_canonical_primes() {
  assert_eq!(
    bn254_fr_modulus().to_string(),
    "21888242871839275222246405745257275088548364400416034343698204186575808495617"
  );
  assert_eq!(
    bls12_381_fr_modulus().to_string(),
    "52435875175126190479447740508185965837690552500527637822603658699938581184513"
  );
  assert_eq!(FieldKind::Bn254Fr.bits(), 254);
  assert_eq!(FieldKind::Bls12_381Fr.bits(), 255);
}

#[test]
fn deterministic_lowering_and_bit_identical_circuit_hash() {
  let src = r#"
    (module det GOV
      (defcap GOV () true)
      (defun check-sum:integer (pub_target:integer)
        @model [
          (zk)
          (field-bits pub_target 64)
          (field-bits a 64)
          (field-bits b 64)
        ]
        (let* ((a:integer (zk.witness 'a))
               (b:integer (zk.witness 'b))
               (s (+ a b)))
          (enforce (= s pub_target) "sum mismatch")
          (zk.disclose s)))
    )
  "#;

  let mut loader1 = TestLoader::with_zk();
  let mod1 = loader1.load_module("det.pact", src);
  let (meta1, _) = parse_module_meta(&mod1);
  let Ok(map1) = lower_zk_module(&mod1, &meta1, FieldKind::Bn254Fr) else {
    panic!("first lower_zk_module failed");
  };

  let mut loader2 = TestLoader::with_zk();
  let mod2 = loader2.load_module("det.pact", src);
  let (meta2, _) = parse_module_meta(&mod2);
  let Ok(map2) = lower_zk_module(&mod2, &meta2, FieldKind::Bn254Fr) else {
    panic!("second lower_zk_module failed");
  };

  assert_eq!(map1, map2);
  let (Some(c1), Some(c2)) = (map1.get("check-sum"), map2.get("check-sum")) else {
    panic!("missing check-sum circuit");
  };
  assert_eq!(c1.circuit_hash(), c2.circuit_hash());
  assert_ne!(c1.circuit_hash(), [0_u8; 32]);
}

#[test]
fn guarded_division_in_untaken_if_branch_succeeds() {
  let src = r"
    (module div-guard GOV
      (defcap GOV () true)
      (defun static-untaken:integer ()
        @model [(zk)]
        (if false (/ 1 0) 42))

      (defun dynamic-guard:integer (flag:bool x:integer y:integer)
        @model [(zk)]
        (if flag (/ x y) 42))
    )
  ";

  let c_static = compile_fn(src, "static-untaken", FieldKind::Bn254Fr);
  let empty = BTreeMap::new();
  let Ok(out) = c_static.evaluate_witness(&empty, &empty) else {
    panic!("static untaken (/ 1 0) should evaluate cleanly");
  };
  assert_eq!(out, vec![Integer::from(42)]);

  let Ok((r1cs, wit)) = synthesize_r1cs_witness(&c_static, &empty, &empty) else {
    panic!("R1CS synthesis failed for static untaken branch");
  };
  assert!(check_r1cs_satisfied(&r1cs, &wit).is_ok());

  let c_dyn = compile_fn(src, "dynamic-guard", FieldKind::Bn254Fr);
  // Untaken branch with y = 0 succeeds cleanly.
  let pub_untaken = ints(&[("flag", 0), ("x", 10), ("y", 0)]);
  let Ok(out_untaken) = c_dyn.evaluate_witness(&pub_untaken, &empty) else {
    panic!("dynamic untaken branch with y=0 should succeed");
  };
  assert_eq!(out_untaken, vec![Integer::from(42)]);
  let Ok((r1cs_d, wit_d)) = synthesize_r1cs_witness(&c_dyn, &pub_untaken, &empty) else {
    panic!("R1CS synthesis failed for dynamic untaken branch");
  };
  assert!(check_r1cs_satisfied(&r1cs_d, &wit_d).is_ok());

  // Taken branch with non-zero y = 2 computes 10 / 2 = 5.
  let pub_taken = ints(&[("flag", 1), ("x", 10), ("y", 2)]);
  let Ok(out_taken) = c_dyn.evaluate_witness(&pub_taken, &empty) else {
    panic!("dynamic taken branch with y=2 should succeed");
  };
  assert_eq!(out_taken, vec![Integer::from(5)]);
  let Ok((r1cs_t, wit_t)) = synthesize_r1cs_witness(&c_dyn, &pub_taken, &empty) else {
    panic!("R1CS synthesis failed for dynamic taken branch");
  };
  assert!(check_r1cs_satisfied(&r1cs_t, &wit_t).is_ok());

  // Taken branch with y = 0 MUST fail with DivisionByZero.
  let pub_zero = ints(&[("flag", 1), ("x", 10), ("y", 0)]);
  let err = c_dyn.evaluate_witness(&pub_zero, &empty);
  assert!(matches!(err, Err(ZkIrError::DivisionByZero { .. })), "got {err:?}");
}

#[test]
fn guarded_enforce_inside_if_branch() {
  let src = r#"
    (module enf-guard GOV
      (defcap GOV () true)
      (defun check-cond:bool (flag:bool x:integer)
        @model [(zk) (field-bits x 16)]
        (if flag
          (enforce (> x 10) "x must exceed 10")
          true))
    )
  "#;
  let circuit = compile_fn(src, "check-cond", FieldKind::Bn254Fr);
  let empty = BTreeMap::new();

  // flag=0, x=0: untaken branch, enforce must not fail.
  let Ok((r1cs_0, wit_0)) = synthesize_r1cs_witness(&circuit, &ints(&[("flag", 0), ("x", 0)]), &empty) else {
    panic!("untaken enforce should succeed");
  };
  assert!(check_r1cs_satisfied(&r1cs_0, &wit_0).is_ok());

  // flag=1, x=11: taken branch, 11 > 10 passes.
  let Ok((r1cs_1, wit_1)) = synthesize_r1cs_witness(&circuit, &ints(&[("flag", 1), ("x", 11)]), &empty) else {
    panic!("satisfied taken enforce should succeed");
  };
  assert!(check_r1cs_satisfied(&r1cs_1, &wit_1).is_ok());

  // flag=1, x=5: taken branch, 5 > 10 fails.
  let failed = circuit.evaluate_witness(&ints(&[("flag", 1), ("x", 5)]), &empty);
  assert!(matches!(failed, Err(ZkIrError::AssertionFailed { .. })));
}

#[test]
fn range_check_required_for_comparisons_and_enforced_in_r1cs() {
  let unbounded_src = r"
    (module cmp-unbounded GOV
      (defcap GOV () true)
      (defun bad-lt:bool (a:integer b:integer)
        @model [(zk)]
        (< a b))
    )
  ";
  let mut loader = TestLoader::with_zk();
  let module = loader.load_module("cmp_unbounded.pact", unbounded_src);
  let (meta, _) = parse_module_meta(&module);
  let res = lower_function(&module, &meta, "bad-lt", FieldKind::Bn254Fr);
  let Err(diags) = res else {
    panic!("expected DIAG_ZK_UNBOUNDED for `<` without field-bits");
  };
  assert!(
    diags.iter().any(|d| d.code == DIAG_ZK_UNBOUNDED),
    "expected {DIAG_ZK_UNBOUNDED}, got {diags:?}"
  );

  let bounded_src = r"
    (module cmp-bounded GOV
      (defcap GOV () true)
      (defun good-lt:bool (a:integer b:integer)
        @model [(zk) (field-bits a 8) (field-bits b 8)]
        (< a b))

      (defun safe-sub:integer (balance:integer amount:integer)
        @model [(zk) (field-bits balance 16) (field-bits amount 16)]
        (- balance amount))
    )
  ";
  let c_lt = compile_fn(bounded_src, "good-lt", FieldKind::Bn254Fr);
  let empty = BTreeMap::new();

  // 42 < 200 -> 1
  let Ok(out_true) = c_lt.evaluate_witness(&ints(&[("a", 42), ("b", 200)]), &empty) else {
    panic!("42 < 200 should evaluate");
  };
  assert_eq!(out_true, vec![Integer::ONE]);
  let Ok((r1cs_t, wit_t)) = synthesize_r1cs_witness(&c_lt, &ints(&[("a", 42), ("b", 200)]), &empty) else {
    panic!("R1CS synthesis for 42 < 200 failed");
  };
  assert!(check_r1cs_satisfied(&r1cs_t, &wit_t).is_ok());

  // 200 < 42 -> 0
  let Ok(out_false) = c_lt.evaluate_witness(&ints(&[("a", 200), ("b", 42)]), &empty) else {
    panic!("200 < 42 should evaluate");
  };
  assert_eq!(out_false, vec![Integer::ZERO]);
  let Ok((r1cs_f, wit_f)) = synthesize_r1cs_witness(&c_lt, &ints(&[("a", 200), ("b", 42)]), &empty) else {
    panic!("R1CS synthesis for 200 < 42 failed");
  };
  assert!(check_r1cs_satisfied(&r1cs_f, &wit_f).is_ok());

  // Out-of-range value 256 (>= 2^8) MUST fail range check!
  let overflow = c_lt.evaluate_witness(&ints(&[("a", 256), ("b", 10)]), &empty);
  assert!(matches!(overflow, Err(ZkIrError::RangeCheckFailed { bits: 8, .. })));

  // Checked subtraction: 100 - 40 = 60 passes; 40 - 100 underflows and fails range check!
  let c_sub = compile_fn(bounded_src, "safe-sub", FieldKind::Bn254Fr);
  let Ok((r1cs_sub, wit_sub)) = synthesize_r1cs_witness(&c_sub, &ints(&[("balance", 100), ("amount", 40)]), &empty)
  else {
    panic!("valid checked subtraction failed");
  };
  assert!(check_r1cs_satisfied(&r1cs_sub, &wit_sub).is_ok());
  assert_eq!(wit_sub[c_sub.outputs[0].index()], Integer::from(60));

  let underflow = c_sub.evaluate_witness(&ints(&[("balance", 40), ("amount", 100)]), &empty);
  assert!(matches!(underflow, Err(ZkIrError::RangeCheckFailed { bits: 16, .. })));
}

#[test]
fn poseidon_r1cs_matches_kda_pact_crypto_bit_for_bit() {
  let src = r"
    (module pos-test GOV
      (defcap GOV () true)
      (defun h1:integer (a:integer)
        @model [(zk)]
        (hash-poseidon a))
      (defun h2:integer (a:integer b:integer)
        @model [(zk)]
        (hash-poseidon a b))
      (defun h3:integer (a:integer b:integer c:integer)
        @model [(zk)]
        (hash-poseidon a b c))
      (defun h8:integer (a:integer b:integer c:integer d:integer e:integer f:integer g:integer h:integer)
        @model [(zk)]
        (hash-poseidon a b c d e f g h))
    )
  ";
  let empty = BTreeMap::new();

  // Arity 1: hash-poseidon(0)
  let c1 = compile_fn(src, "h1", FieldKind::Bn254Fr);
  let p1 = ints(&[("a", 0)]);
  let Ok((r1, w1)) = synthesize_r1cs_witness(&c1, &p1, &empty) else {
    panic!("h1 R1CS failed");
  };
  assert!(check_r1cs_satisfied(&r1, &w1).is_ok());
  let expected_1 = poseidon_ref(&[Integer::ZERO]);
  assert_eq!(w1[c1.outputs[0].index()], expected_1);
  assert_eq!(
    expected_1.to_string(),
    "19014214495641488759237505126948346942972912379615652741039992445865937985820"
  );

  // Arity 2: hash-poseidon(1, 2)
  let c2 = compile_fn(src, "h2", FieldKind::Bn254Fr);
  let p2 = ints(&[("a", 1), ("b", 2)]);
  let Ok((r2, w2)) = synthesize_r1cs_witness(&c2, &p2, &empty) else {
    panic!("h2 R1CS failed");
  };
  assert!(check_r1cs_satisfied(&r2, &w2).is_ok());
  let expected_2 = poseidon_ref(&[Integer::from(1), Integer::from(2)]);
  assert_eq!(w2[c2.outputs[0].index()], expected_2);
  assert_eq!(
    expected_2.to_string(),
    "7853200120776062878684798364095072458815029376092732009249414926327459813530"
  );

  // Tampering the output wire of h2 MUST fail R1CS satisfaction.
  let mut bad_w2 = w2.clone();
  let out_idx = c2.outputs[0].index();
  bad_w2[out_idx] = &bad_w2[out_idx] + &Integer::ONE;
  assert!(matches!(
    check_r1cs_satisfied(&r2, &bad_w2),
    Err(ZkIrError::R1csConstraintUnsatisfied { .. })
  ));

  // Arity 3: hash-poseidon(10, 20, 30)
  let c3 = compile_fn(src, "h3", FieldKind::Bn254Fr);
  let p3 = ints(&[("a", 10), ("b", 20), ("c", 30)]);
  let Ok((r3, w3)) = synthesize_r1cs_witness(&c3, &p3, &empty) else {
    panic!("h3 R1CS failed");
  };
  assert!(check_r1cs_satisfied(&r3, &w3).is_ok());
  assert_eq!(
    w3[c3.outputs[0].index()],
    poseidon_ref(&[Integer::from(10), Integer::from(20), Integer::from(30)])
  );

  // Arity 8: hash-poseidon(1..=8)
  let c8 = compile_fn(src, "h8", FieldKind::Bn254Fr);
  let p8 = ints(&[
    ("a", 1),
    ("b", 2),
    ("c", 3),
    ("d", 4),
    ("e", 5),
    ("f", 6),
    ("g", 7),
    ("h", 8),
  ]);
  let Ok((r8, w8)) = synthesize_r1cs_witness(&c8, &p8, &empty) else {
    panic!("h8 R1CS failed");
  };
  assert!(check_r1cs_satisfied(&r8, &w8).is_ok());
  let expected_8 = poseidon_ref(&[
    Integer::from(1),
    Integer::from(2),
    Integer::from(3),
    Integer::from(4),
    Integer::from(5),
    Integer::from(6),
    Integer::from(7),
    Integer::from(8),
  ]);
  assert_eq!(w8[c8.outputs[0].index()], expected_8);
  assert_eq!(
    expected_8.to_string(),
    "18604317144381847857886385684060986177838410221561136253933256952257712543953"
  );
}

#[test]
fn merkle_member_r1cs_satisfied_on_valid_path_and_rejected_on_tamper() {
  let src = r#"
    (module merkle-test GOV
      @model [(ledger-table notes { 'adt: 'historic-merkle-tree, 'depth: 4 })]
      (defcap GOV () true)
      (defschema note val:integer)
      (deftable notes:{note})

      (defun prove-membership:bool (root:integer)
        @model [(zk)]
        (let ((leaf:integer (zk.witness 'leaf)))
          (enforce (zk.merkle-member root leaf) "not in tree")
          true))
    )
  "#;

  let circuit = compile_fn(src, "prove-membership", FieldKind::Bn254Fr);

  // Construct a real 4-level Poseidon Merkle path: indices = [0, 1, 0, 1].
  let leaf = Integer::from(12345);
  let siblings = [
    Integer::from(111),
    Integer::from(222),
    Integer::from(333),
    Integer::from(444),
  ];
  let indices = [0_i64, 1, 0, 1];

  let mut cur = leaf.clone();
  for lvl in 0..4 {
    cur = if indices[lvl] == 0 {
      poseidon_ref(&[cur, siblings[lvl].clone()])
    } else {
      poseidon_ref(&[siblings[lvl].clone(), cur])
    };
  }
  let valid_root = cur;

  let mut pub_vals = BTreeMap::new();
  pub_vals.insert("root".to_owned(), valid_root.clone());

  let mut priv_vals = BTreeMap::new();
  priv_vals.insert("leaf".to_owned(), leaf.clone());
  for lvl in 0..4_u8 {
    priv_vals.insert(merkle_sibling_witness_name(0, lvl), siblings[usize::from(lvl)].clone());
    priv_vals.insert(
      merkle_index_witness_name(0, lvl),
      Integer::from(indices[usize::from(lvl)]),
    );
  }

  // Valid Merkle proof: evaluates cleanly and satisfies every R1CS constraint.
  let Ok((r1cs, witness)) = synthesize_r1cs_witness(&circuit, &pub_vals, &priv_vals) else {
    panic!("valid Merkle membership R1CS synthesis failed");
  };
  assert!(check_r1cs_satisfied(&r1cs, &witness).is_ok());

  // Tampered leaf: fails circuit evaluation.
  let mut bad_leaf_priv = priv_vals.clone();
  bad_leaf_priv.insert("leaf".to_owned(), &leaf + &Integer::ONE);
  assert!(matches!(
    circuit.evaluate_witness(&pub_vals, &bad_leaf_priv),
    Err(ZkIrError::AssertionFailed { .. })
  ));

  // Tampered root in public input: fails circuit evaluation AND tampering root
  // directly in the R1CS witness vector fails `check_r1cs_satisfied`.
  let mut bad_root_pub = BTreeMap::new();
  bad_root_pub.insert("root".to_owned(), &valid_root + &Integer::ONE);
  assert!(matches!(
    circuit.evaluate_witness(&bad_root_pub, &priv_vals),
    Err(ZkIrError::AssertionFailed { .. })
  ));

  let mut tampered_r1cs_wit = witness.clone();
  let root_wire = circuit.public_inputs[0].wire;
  tampered_r1cs_wit[root_wire.index()] = &valid_root + &Integer::ONE;
  assert!(matches!(
    check_r1cs_satisfied(&r1cs, &tampered_r1cs_wit),
    Err(ZkIrError::R1csConstraintUnsatisfied { .. })
  ));
}

#[test]
fn zk_intrinsics_and_bounded_list_ops_match_pact_semantics() {
  let src = r"
    (module list-and-zk GOV
      (defcap GOV () true)
      (defun run-all:integer (x:integer y:integer z:integer)
        @model [(zk) (field-bits x 16) (field-bits y 16) (field-bits z 16)]
        (zk.checkpoint)
        (let* ((xs [x y z])
               (doubled (map (lambda (v:integer) (* v 2)) xs))
               (filtered (filter (lambda (v:integer) (> v 5)) doubled))
               (sum (fold (lambda (acc:integer v:integer) (+ acc v)) 0 filtered))
               (c (zk.commit sum (zk.witness 'nonce)))
               (ph (zk.persistent-hash [x y]))
               (th (zk.transient-hash [x y])))
          (zk.disclose (+ (+ c ph) th))))
    )
  ";
  let circuit = compile_fn(src, "run-all", FieldKind::Bn254Fr);
  let pub_vals = ints(&[("x", 2), ("y", 4), ("z", 6)]);
  let priv_vals = ints(&[("nonce", 99)]);

  // doubled = [4, 8, 12], filtered (> 5) = [8, 12], sum = 20
  let expected_commit = poseidon_ref(&[Integer::from(20), Integer::from(99)]);
  let expected_persistent = poseidon_ref(&[poseidon_ref(&[Integer::ZERO, Integer::from(2)]), Integer::from(4)]);
  let expected_transient = poseidon_ref(&[poseidon_ref(&[Integer::ONE, Integer::from(2)]), Integer::from(4)]);
  let p = bn254_fr_modulus();
  let expected_total = (&(&expected_commit + &expected_persistent) + &expected_transient)
    .mod_floor(&p)
    .unwrap_or(Integer::ZERO);

  let Ok((r1cs, witness)) = synthesize_r1cs_witness(&circuit, &pub_vals, &priv_vals) else {
    panic!("list-and-zk R1CS synthesis failed");
  };
  assert!(check_r1cs_satisfied(&r1cs, &witness).is_ok());
  assert_eq!(witness[circuit.outputs[0].index()], expected_total);
}

#[test]
fn abstract_sig_verify_rejected_in_r1cs_but_exported_in_acir() {
  let mut circuit = CircuitIr::new("sig-check", FieldKind::Bn254Fr);
  let msg = circuit.add_public_input("msg", None);
  let pk = circuit.add_public_input("pk", None);
  let sig = circuit.add_witness("sig", None);
  let out = circuit.alloc_wire();
  circuit.push_gate(Gate::AbstractSigVerify {
    kind: SigKind::Ed25519,
    msg: vec![msg],
    sig: vec![sig],
    pk: vec![pk],
    out,
  });
  circuit.outputs.push(out);

  let r1cs_res = export_r1cs(&circuit);
  assert!(matches!(
    r1cs_res,
    Err(ZkIrError::UnsupportedInR1cs {
      op: "abstract_sig_verify",
      ..
    })
  ));

  let Ok(acir) = export_acir_json(&circuit) else {
    panic!("ACIR export should support AbstractSigVerify as a native blackbox call");
  };
  let text = serde_json::to_string(&acir).unwrap_or_default();
  assert!(
    text.contains("Ed25519Verify"),
    "ACIR output missing Ed25519Verify: {text}"
  );
}

#[test]
fn acir_json_export_is_valid_and_deterministic() {
  let src = r#"
    (module acir-demo GOV
      (defcap GOV () true)
      (defun prove:integer (a:integer b:integer)
        @model [(zk) (field-bits a 32) (field-bits b 32)]
        (let ((ok (< a b))
              (q (if (< a b) (/ b (+ a 1)) 0)))
          (enforce ok "a must be < b")
          (hash-poseidon a q)))
    )
  "#;
  let circuit = compile_fn(src, "prove", FieldKind::Bn254Fr);

  let Ok(json1) = export_acir_json(&circuit) else {
    panic!("first export_acir_json failed");
  };
  let Ok(json2) = export_acir_json(&circuit) else {
    panic!("second export_acir_json failed");
  };

  assert_eq!(json1, json2);
  let s1 = serde_json::to_string(&json1).unwrap_or_default();
  let s2 = serde_json::to_string(&json2).unwrap_or_default();
  assert_eq!(s1, s2);

  assert_eq!(json1.get("format").and_then(serde_json::Value::as_str), Some("acir-v1"));
  assert_eq!(json1.get("field").and_then(serde_json::Value::as_str), Some("bn254-fr"));
  assert!(s1.contains("AssertZero"), "missing AssertZero opcode");
  assert!(s1.contains("Range"), "missing BlackBoxFuncCall::Range opcode");
  assert!(
    s1.contains("Poseidon2Permutation"),
    "missing BlackBoxFuncCall::Poseidon2Permutation opcode"
  );
  assert!(s1.contains("Brillig"), "missing Brillig hint opcode");
}

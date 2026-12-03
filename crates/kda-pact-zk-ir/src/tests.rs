//! Comprehensive unit tests for `kda-pact-zk-ir`.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_ir::{
  DefKind, LowerEnv, LowerError, LowerOptions, Module, ModuleData, SourceName, SourceText, Span, TopLevel, lower_with,
};
use kda_pact_num::Integer;
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{Entry, LineIndex, ParseOptions, parse_with};
use kda_pact_target::{
  DIAG_TARGET_INCOMPATIBLE, DIAG_ZK_UNBOUNDED, DIAG_ZK_UNSUPPORTED_BUILTIN, ZK_MODULE_SOURCE, ZK_VIRTUAL_URI,
  parse_module_meta,
};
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
    self.load_module_with(file, text, ParseOptions::default(), LowerOptions::default())
  }

  fn load_module_extended(&mut self, file: &str, text: &str) -> Arc<Module> {
    self.load_module_with(file, text, ParseOptions::extended(), LowerOptions::extended())
  }

  fn load_module_with(
    &mut self,
    file: &str,
    text: &str,
    parse_opts: ParseOptions,
    lower_opts: LowerOptions,
  ) -> Arc<Module> {
    let parsed = parse_with(text, Entry::Program, parse_opts);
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
          let lowered = match lower_with(item, source, self, lower_opts) {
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
    s1.contains("CircomPoseidonBn254"),
    "missing BlackBoxFuncCall::CircomPoseidonBn254 opcode"
  );
  assert!(
    !s1.contains("Poseidon2Permutation"),
    "stale Poseidon2Permutation opcode must not be emitted"
  );
  assert!(s1.contains("Brillig"), "missing Brillig hint opcode");
  // Verify Brillig less_than_split places `bits` in `constants`, NOT in witness `inputs`.
  let hints = json1
    .get("brillig_hints")
    .and_then(serde_json::Value::as_array)
    .expect("brillig_hints array");
  let lt_hint = hints
    .iter()
    .find(|h| h.get("kind").and_then(serde_json::Value::as_str) == Some("less_than_split"))
    .expect("less_than_split hint");
  assert_eq!(
    lt_hint
      .get("inputs")
      .and_then(serde_json::Value::as_array)
      .map(Vec::len),
    Some(2)
  );
  assert_eq!(lt_hint.get("constants"), Some(&serde_json::json!([32])));
}

fn compile_err(src: &str, fn_name: &str, field: FieldKind) -> Vec<kda_pact_target::TargetDiagnostic> {
  let mut loader = TestLoader::with_zk();
  let module = loader.load_module("err.pact", src);
  let (meta, _) = parse_module_meta(&module);
  match lower_function(&module, &meta, fn_name, field) {
    Ok(c) => panic!("expected lowering `{fn_name}` to fail, got circuit: {c:?}"),
    Err(diags) => diags,
  }
}

#[test]
fn c3_max_range_bits_and_bn254_253bit_subtraction_rejected() {
  assert_eq!(FieldKind::Bn254Fr.max_range_bits(), 253);
  assert_eq!(FieldKind::Bls12_381Fr.max_range_bits(), 254);

  // Direct Gate::RangeCheck with 254 bits on BN254 MUST fail (2^254 > p).
  let mut bad_rc = CircuitIr::new("bad-rc", FieldKind::Bn254Fr);
  let x = bad_rc.add_public_input("x", Some(254));
  bad_rc.push_gate(Gate::RangeCheck { x, bits: 254 });
  bad_rc.outputs.push(x);
  assert_eq!(
    export_r1cs(&bad_rc),
    Err(ZkIrError::InvalidRangeBits {
      bits: 254,
      max_bits: 253
    })
  );

  // 253-bit checked subtraction on BN254 MUST be rejected with DIAG_ZK_UNBOUNDED
  // because p - (2^253 - 1) < 2^253 would silently wrap without tripping RangeCheck!
  let sub_253_src = r"
    (module sub253 GOV
      (defcap GOV () true)
      (defun bad-sub:integer (a:integer b:integer)
        @model [(zk) (field-bits a 253) (field-bits b 253)]
        (- a b))
    )
  ";
  let diags = compile_err(sub_253_src, "bad-sub", FieldKind::Bn254Fr);
  assert!(
    diags.iter().any(|d| d.code == DIAG_ZK_UNBOUNDED),
    "expected {DIAG_ZK_UNBOUNDED}, got {diags:?}"
  );
}

#[test]
fn c4_outputs_and_disclosed_wires_exported_as_r1cs_public_wires() {
  let src = r#"
    (module pub-out GOV
      (defcap GOV () true)
      (defun disclose-and-return:integer (x:integer)
        @model [(zk)]
        (let* ((s:integer (zk.witness 's))
               (mid (zk.disclose (+ x s))))
          (* mid 2)))

      (defun const-true:bool (x:integer)
        @model [(zk)]
        (enforce (= x x) "ok")
        true)
    )
  "#;
  let c1 = compile_fn(src, "disclose-and-return", FieldKind::Bn254Fr);
  let pub_vals = ints(&[("x", 10)]);
  let priv_vals = ints(&[("s", 5)]);
  let Ok((r1cs1, wit1)) = synthesize_r1cs_witness(&c1, &pub_vals, &priv_vals) else {
    panic!("synthesis failed");
  };
  assert!(check_r1cs_satisfied(&r1cs1, &wit1).is_ok());
  // Public wires: [x (=10), output (=30), disclosed mid (=15)]
  assert_eq!(r1cs1.public_wires.len(), 3);
  let pub_values: Vec<Integer> = r1cs1.public_wires.iter().map(|w| wit1[w.index()].clone()).collect();
  assert_eq!(
    pub_values,
    vec![Integer::from(10), Integer::from(30), Integer::from(15)]
  );

  // Constant-ONE output is aliased to an allocated public wire constrained == 1.
  let c2 = compile_fn(src, "const-true", FieldKind::Bn254Fr);
  let Ok((r1cs2, wit2)) = synthesize_r1cs_witness(&c2, &pub_vals, &BTreeMap::new()) else {
    panic!("const-true synthesis failed");
  };
  assert!(check_r1cs_satisfied(&r1cs2, &wit2).is_ok());
  assert_eq!(r1cs2.public_wires.len(), 2);
  assert_ne!(r1cs2.public_wires[1], crate::ir::WireId::ONE);
  assert_eq!(wit2[r1cs2.public_wires[1].index()], Integer::ONE);
}

#[test]
fn c5_with_capability_rejected_in_zk_circuits() {
  let src = r"
    (module cap-test GOV
      (defcap GOV () true)
      (defcap AUTH () true)
      (defun bad-cap:integer (x:integer)
        @model [(zk)]
        (with-capability (AUTH) x))
    )
  ";
  let diags = compile_err(src, "bad-cap", FieldKind::Bn254Fr);
  assert!(
    diags.iter().any(|d| d.code == DIAG_ZK_UNSUPPORTED_BUILTIN),
    "expected {DIAG_ZK_UNSUPPORTED_BUILTIN}, got {diags:?}"
  );
}

#[test]
fn h1_masked_bounded_lists_rejected_in_poseidon_and_at() {
  let src = r"
    (module masked-list GOV
      (defcap GOV () true)
      (defun hash-filtered:integer (a:integer b:integer)
        @model [(zk) (field-bits a 16) (field-bits b 16)]
        (let ((xs (filter (lambda (v:integer) (> v 5)) [a b])))
          (hash-poseidon xs)))

      (defun index-filtered:integer (a:integer b:integer)
        @model [(zk) (field-bits a 16) (field-bits b 16)]
        (let ((xs (filter (lambda (v:integer) (> v 5)) [a b])))
          (at 0 xs)))
    )
  ";
  let d1 = compile_err(src, "hash-filtered", FieldKind::Bn254Fr);
  assert!(d1.iter().any(|d| d.code == DIAG_TARGET_INCOMPATIBLE), "got {d1:?}");
  let d2 = compile_err(src, "index-filtered", FieldKind::Bn254Fr);
  assert!(d2.iter().any(|d| d.code == DIAG_TARGET_INCOMPATIBLE), "got {d2:?}");
}

#[test]
fn h3_acir_rejects_bls12_381_poseidon() {
  let mut c = CircuitIr::new("bls-pos", FieldKind::Bls12_381Fr);
  let a = c.add_public_input("a", None);
  let out = c.alloc_wire();
  c.push_gate(Gate::PoseidonHash { out, inputs: vec![a] });
  c.outputs.push(out);
  assert_eq!(
    export_acir_json(&c),
    Err(ZkIrError::UnsupportedFieldForPoseidon {
      field: FieldKind::Bls12_381Fr
    })
  );
}

#[test]
fn h4_witness_cache_dedup_and_public_collision_rejected() {
  let src = r"
    (module wit-cache GOV
      (defcap GOV () true)
      (defun dedup:integer (x:integer s:integer)
        @model [(zk) (witness s)]
        (+ x (+ s (zk.witness 's))))

      (defun collide:integer (x:integer)
        @model [(zk)]
        (+ x (zk.witness 'x)))
    )
  ";
  let c = compile_fn(src, "dedup", FieldKind::Bn254Fr);
  assert_eq!(
    c.witnesses.len(),
    1,
    "witness `s` must be deduplicated, got {:?}",
    c.witnesses
  );
  let out = c
    .evaluate_witness(&ints(&[("x", 10)]), &ints(&[("s", 7)]))
    .expect("eval");
  assert_eq!(out, vec![Integer::from(24)]);

  let diags = compile_err(src, "collide", FieldKind::Bn254Fr);
  assert!(
    diags.iter().any(|d| d.code == DIAG_TARGET_INCOMPATIBLE),
    "got {diags:?}"
  );
}

#[test]
fn h5_checked_sub_in_untaken_branch_returns_guarded_diff() {
  let src = r"
    (module h5-sub GOV
      (defcap GOV () true)
      (defun cond-sub-cmp:bool (flag:bool a:integer b:integer)
        @model [(zk) (field-bits a 16) (field-bits b 16)]
        (if flag
          (< (- a b) 100)
          true))
    )
  ";
  let c = compile_fn(src, "cond-sub-cmp", FieldKind::Bn254Fr);
  // flag = 0 (untaken branch) with a = 5, b = 100 (a - b would underflow!).
  // Because `lower_sub` returns `guarded_diff` (= 0 on dead path), the downstream
  // `<` range check sees 0 and succeeds cleanly!
  let Ok((r1cs, wit)) = synthesize_r1cs_witness(&c, &ints(&[("flag", 0), ("a", 5), ("b", 100)]), &BTreeMap::new())
  else {
    panic!("dead-branch checked sub + cmp should succeed");
  };
  assert!(check_r1cs_satisfied(&r1cs, &wit).is_ok());
}

#[test]
fn h6_and_m4_int_div_mod_without_witness_leak_and_mul_overflow_rejected() {
  let src = r"
    (module div-mod GOV
      (defcap GOV () true)
      (defun euclid-quot:integer (a:integer b:integer)
        @model [(zk) (field-bits a 32) (field-bits b 32)]
        (/ a b))

      (defun euclid-rem:integer (a:integer b:integer)
        @model [(zk) (field-bits a 32) (field-bits b 32)]
        (mod a b))

      (defun mul-overflow:integer (a:integer b:integer)
        @model [(zk) (field-bits a 150) (field-bits b 150)]
        (* a b))
    )
  ";
  let c_div = compile_fn(src, "euclid-quot", FieldKind::Bn254Fr);
  assert!(c_div.witnesses.is_empty(), "IntDiv must not leak internal witnesses");
  let Ok((r_div, w_div)) = synthesize_r1cs_witness(&c_div, &ints(&[("a", 7), ("b", 2)]), &BTreeMap::new()) else {
    panic!("IntDiv R1CS synthesis failed");
  };
  assert!(check_r1cs_satisfied(&r_div, &w_div).is_ok());
  assert_eq!(w_div[c_div.outputs[0].index()], Integer::from(3));

  let c_mod = compile_fn(src, "euclid-rem", FieldKind::Bn254Fr);
  assert!(
    c_mod.witnesses.is_empty(),
    "Mod must not leak mod_0_quot into circuit.witnesses"
  );
  let Ok((r_mod, w_mod)) = synthesize_r1cs_witness(&c_mod, &ints(&[("a", 17), ("b", 5)]), &BTreeMap::new()) else {
    panic!("Mod R1CS synthesis failed");
  };
  assert!(check_r1cs_satisfied(&r_mod, &w_mod).is_ok());
  assert_eq!(w_mod[c_mod.outputs[0].index()], Integer::from(2));

  // M-4: multiplying two 150-bit explicitly bounded values (300 > 252) emits DIAG_ZK_UNBOUNDED.
  let diags = compile_err(src, "mul-overflow", FieldKind::Bn254Fr);
  assert!(
    diags.iter().any(|d| d.code == DIAG_ZK_UNBOUNDED),
    "expected {DIAG_ZK_UNBOUNDED}, got {diags:?}"
  );
}

#[test]
fn m2_list_param_and_l3_ambiguous_merkle_depth_rejected() {
  let list_src = r"
    (module list-param GOV
      (defcap GOV () true)
      (defun bad-list:integer (xs:[integer])
        @model [(zk)]
        (length xs))
    )
  ";
  let d_list = compile_err(list_src, "bad-list", FieldKind::Bn254Fr);
  assert!(
    d_list.iter().any(|d| d.code == DIAG_TARGET_INCOMPATIBLE),
    "got {d_list:?}"
  );

  let multi_tree_src = r"
    (module multi-tree GOV
      @model [
        (ledger-table t1 { 'adt: 'historic-merkle-tree, 'depth: 4 })
        (ledger-table t2 { 'adt: 'historic-merkle-tree, 'depth: 16 })
      ]
      (defcap GOV () true)
      (defschema s val:integer)
      (deftable t1:{s})
      (deftable t2:{s})
      (defun ambig:bool (root:integer leaf:integer)
        @model [(zk)]
        (zk.merkle-member root leaf))
    )
  ";
  let d_tree = compile_err(multi_tree_src, "ambig", FieldKind::Bn254Fr);
  assert!(
    d_tree.iter().any(|d| d.code == DIAG_TARGET_INCOMPATIBLE),
    "got {d_tree:?}"
  );
}

#[test]
fn extended_defcircuit_u64_and_vec_auto_range_checks_without_model_field_bits() {
  let src = r#"
    (module ext-circuit GOV
      (defcap GOV () true)

      (defcircuit check-budget:u64 (limit:u64 (witness items:(vec 4 u32)))
        (let ((total (fold (lambda (acc x) (+ acc x)) 0 items)))
          (enforce (<= total limit) "budget exceeded")
          (enforce (= (length items) 4) "fixed length")
          (- limit total)))
    )
  "#;
  let mut loader = TestLoader::with_zk();
  let module = loader.load_module_extended("ext_circuit.pact", src);
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "unexpected meta diagnostics: {meta_diags:?}");

  let circuits = match lower_zk_module(&module, &meta, FieldKind::Bn254Fr) {
    Ok(c) => c,
    Err(diags) => panic!("extended defcircuit lowering failed: {diags:?}"),
  };
  let Some(circuit) = circuits.get("check-budget") else {
    panic!("missing lowered `check-budget` circuit");
  };

  // Public input `limit` has automatic 64-bit range check; 4 witness elements have automatic 32-bit range checks.
  assert_eq!(circuit.public_inputs.len(), 1);
  assert_eq!(circuit.public_inputs[0].name, "limit");
  assert_eq!(circuit.public_inputs[0].bits, Some(64));

  assert_eq!(circuit.witnesses.len(), 4);
  for (idx, wit) in circuit.witnesses.iter().enumerate() {
    assert_eq!(wit.name, format!("items[{idx}]"));
    assert_eq!(wit.bits, Some(32));
  }

  let limit_wire = circuit.public_inputs[0].wire;
  assert!(
    circuit
      .gates
      .iter()
      .any(|g| matches!(g, Gate::RangeCheck { x, bits: 64 } if *x == limit_wire)),
    "missing automatic 64-bit RangeCheck gate for u64 param `limit`"
  );
  for wit in &circuit.witnesses {
    assert!(
      circuit
        .gates
        .iter()
        .any(|g| matches!(g, Gate::RangeCheck { x, bits: 32 } if *x == wit.wire)),
      "missing automatic 32-bit RangeCheck gate for witness `{}`",
      wit.name
    );
  }

  // Valid inputs satisfy both witness evaluation and R1CS.
  let pub_ok = ints(&[("limit", 100)]);
  let wit_ok = ints(&[("items[0]", 10), ("items[1]", 20), ("items[2]", 30), ("items[3]", 15)]);
  let Ok((r1cs, witness)) = synthesize_r1cs_witness(circuit, &pub_ok, &wit_ok) else {
    panic!("R1CS synthesis failed for valid ext-circuit inputs");
  };
  assert!(check_r1cs_satisfied(&r1cs, &witness).is_ok());
  assert_eq!(witness[circuit.outputs[0].index()], Integer::from(25));

  // Out-of-range u32 element (2^32) MUST fail RangeCheck.
  let wit_overflow = ints(&[
    ("items[0]", 4_294_967_296),
    ("items[1]", 0),
    ("items[2]", 0),
    ("items[3]", 0),
  ]);
  let pub_big = ints(&[("limit", 5_000_000_000)]);
  let err = circuit.evaluate_witness(&pub_big, &wit_overflow);
  assert!(
    matches!(err, Err(ZkIrError::RangeCheckFailed { bits: 32, .. })),
    "expected 32-bit RangeCheckFailed, got {err:?}"
  );
}

#[test]
fn extended_schema_fields_auto_range_check_without_meta_or_model() {
  let src = r#"
    (module ext-schema GOV
      (defcap GOV () true)

      (defschema packet
        tag:u16
        lanes:(vec 2 u8))

      (defcircuit sum-packet:u64 (p:object{packet})
        (+ (at "tag" p) (+ (at 0 (at "lanes" p)) (at 1 (at "lanes" p)))))
    )
  "#;
  let mut loader = TestLoader::with_zk();
  let module = loader.load_module_extended("ext_schema.pact", src);
  // Even with empty ModuleMeta (no parse_module_meta), module.extended drives range checks directly.
  let circuit = match lower_function(
    &module,
    &kda_pact_target::ModuleMeta::default(),
    "sum-packet",
    FieldKind::Bn254Fr,
  ) {
    Ok(c) => c,
    Err(diags) => panic!("lowering extended schema circuit failed: {diags:?}"),
  };

  assert!(
    circuit
      .gates
      .iter()
      .any(|g| matches!(g, Gate::RangeCheck { bits: 16, .. })),
    "expected automatic 16-bit RangeCheck for u16 schema field"
  );
  let u8_checks = circuit
    .gates
    .iter()
    .filter(|g| matches!(g, Gate::RangeCheck { bits: 8, .. }))
    .count();
  assert_eq!(
    u8_checks, 2,
    "expected 2 automatic 8-bit RangeCheck gates for (vec 2 u8)"
  );

  let pub_vals = ints(&[("p.tag", 300), ("p.lanes[0]", 10), ("p.lanes[1]", 20)]);
  let Ok(outputs) = circuit.evaluate_witness(&pub_vals, &BTreeMap::new()) else {
    panic!("evaluation failed for valid schema inputs");
  };
  assert_eq!(outputs, vec![Integer::from(330)]);
}

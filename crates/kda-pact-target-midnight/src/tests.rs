//! Comprehensive unit tests for `kda-pact-target-midnight`.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_crypto::{encode_base16, sha256};
use kda_pact_ir::{
  DefKind, Interface, LowerEnv, LowerError, LowerOptions, Module, ModuleData, SourceName, SourceText, Span, TopLevel,
  lower_with,
};
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{Entry, LineIndex, ParseOptions, parse_with};
use kda_pact_target::{
  Artifact, ArtifactContent, CompileContext, DIAG_TARGET_INCOMPATIBLE, DIAG_ZK_TAINT_LEAK, DIAG_ZK_UNSUPPORTED_BUILTIN,
  TargetBackend, ZK_MODULE_SOURCE, ZK_VIRTUAL_URI, parse_module_meta,
};
use kda_pact_typecheck::{ModuleSource, check_module};
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};
use moonproof_runtime_ir::ir::{IntLit, StateValue, Storage};
use moonproof_runtime_ir::{
  AdtOpInvocation, CapabilityKind, Expression, FieldRole, FrontendLanguage, GovernanceSpec, MoonIr, PrivacyClass,
  RuntimeValue, Statement, TypeDescriptor, VmInstr, from_cbor_slice, to_cbor_vec,
};
use serde_json::Value as JsonValue;

use crate::backend::MidnightBackend;
use crate::lower::lower_to_moon_ir_with_interfaces;

#[derive(Default)]
struct TestLoader {
  modules: BTreeMap<ModuleName, ModuleData>,
  top: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
}

impl TestLoader {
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
          match lowered.top_level {
            TopLevel::Module(m) => {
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
            },
            TopLevel::Interface(i) => {
              let i = Arc::new(i);
              self.modules.insert(i.name.clone(), ModuleData::Interface(i));
            },
            _ => {},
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

  fn with_zk() -> Self {
    let mut loader = Self::default();
    let _ = loader.load_module(ZK_VIRTUAL_URI, ZK_MODULE_SOURCE);
    loader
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

fn find_artifact<'a>(artifacts: &'a [Artifact], path: &str) -> &'a Artifact {
  if let Some(a) = artifacts.iter().find(|a| a.path == path) {
    a
  } else {
    let paths: Vec<&str> = artifacts.iter().map(|a| a.path.as_str()).collect();
    panic!("artifact `{path}` not found; emitted artifacts: {paths:?}");
  }
}

fn artifact_bytes(artifact: &Artifact) -> &[u8] {
  match &artifact.content {
    ArtifactContent::Binary(b) => b.as_slice(),
    ArtifactContent::Text(s) => s.as_bytes(),
  }
}

fn artifact_text(artifact: &Artifact) -> &str {
  match &artifact.content {
    ArtifactContent::Text(s) => s.as_str(),
    ArtifactContent::Binary(_) => panic!("expected text artifact for `{}`", artifact.path),
  }
}

fn compile_ok(file: &str, src: &str, typecheck: bool) -> (Vec<Artifact>, MoonIr) {
  let mut loader = TestLoader::with_zk();
  let module = loader.load_module(file, src);
  if typecheck {
    let tc = check_module(&module, &loader);
    assert!(tc.is_ok(), "typecheck failed in {file}: {:?}", tc.diagnostics);
  }
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "meta parse diags in {file}: {meta_diags:?}");

  let backend = MidnightBackend::new();
  let artifacts = match backend.compile(&module, &meta, &CompileContext::default()) {
    Ok(a) => a,
    Err(errs) => panic!("compile failed for {file}: {errs:?}"),
  };

  // Single-source-of-truth check (C4): ONLY the 3 canonical `compiler/*` files are emitted.
  assert_eq!(
    artifacts.len(),
    3,
    "expected exactly 3 canonical compiler artifacts, got: {:?}",
    artifacts.iter().map(|a| a.path.as_str()).collect::<Vec<_>>()
  );
  for art in &artifacts {
    let ext = std::path::Path::new(&art.path)
      .extension()
      .and_then(std::ffi::OsStr::to_str)
      .unwrap_or_default();
    assert!(
      !ext.eq_ignore_ascii_case("compact")
        && !ext.eq_ignore_ascii_case("js")
        && !ext.eq_ignore_ascii_case("ts")
        && !ext.eq_ignore_ascii_case("zkir"),
      "must not emit .compact/.js/.ts/.zkir artifact: {}",
      art.path
    );
  }

  let cbor_art = artifacts
    .iter()
    .find(|a| a.path.ends_with("/compiler/contract.mpir"))
    .unwrap_or_else(|| panic!("missing contract.mpir in {file}"));
  let ir = match from_cbor_slice(artifact_bytes(cbor_art)) {
    Ok(ir) => ir,
    Err(e) => panic!("contract.mpir failed to decode for {file}: {e}"),
  };
  (artifacts, ir)
}

fn collect_exprs_stmt<'a>(stmt: &'a Statement, out: &mut Vec<&'a Expression>) {
  match stmt {
    Statement::Seq { items } => {
      for s in items {
        collect_exprs_stmt(s, out);
      }
    },
    Statement::If { cond, then, r#else } => {
      collect_exprs(cond, out);
      collect_exprs_stmt(then, out);
      if let Some(e) = r#else {
        collect_exprs_stmt(e, out);
      }
    },
    Statement::Const { value, .. } | Statement::Expr { value } => collect_exprs(value, out),
    Statement::ConstDestructure { .. } | Statement::Unimplemented | Statement::Noop => {},
  }
}

fn collect_exprs<'a>(expr: &'a Expression, out: &mut Vec<&'a Expression>) {
  out.push(expr);
  match expr {
    Expression::If { cond, then, r#else } => {
      collect_exprs(cond, out);
      collect_exprs(then, out);
      collect_exprs(r#else, out);
    },
    Expression::EltRef { value, .. }
    | Expression::TupleRef { value, .. }
    | Expression::TupleSlice { value, .. }
    | Expression::Not { value }
    | Expression::Assign { value, .. }
    | Expression::Cast { value, .. }
    | Expression::SafeCast { value, .. }
    | Expression::DowncastUnsigned { value, .. }
    | Expression::FieldToBytes { value, .. }
    | Expression::CastToField { value, .. }
    | Expression::CastFromField { value, .. }
    | Expression::CastFromBytes { value, .. }
    | Expression::VectorToBytes { value, .. }
    | Expression::BytesToVector { value, .. }
    | Expression::CastFromEnum { value, .. }
    | Expression::CastToEnum { value, .. } => collect_exprs(value, out),
    Expression::VectorRef { value, index, .. } | Expression::BytesRef { value, index, .. } => {
      collect_exprs(value, out);
      collect_exprs(index, out);
    },
    Expression::VectorSlice { value, start, .. } | Expression::BytesSlice { value, start, .. } => {
      collect_exprs(value, out);
      collect_exprs(start, out);
    },
    Expression::Binop { left, right, .. }
    | Expression::Eq { left, right, .. }
    | Expression::Neq { left, right, .. }
    | Expression::And { left, right }
    | Expression::Or { left, right } => {
      collect_exprs(left, out);
      collect_exprs(right, out);
    },
    Expression::Tuple { items } | Expression::Vector { items } => {
      for it in items {
        collect_exprs(&it.value, out);
      }
    },
    Expression::Call { arguments, .. } | Expression::New { arguments, .. } => {
      for a in arguments {
        collect_exprs(a, out);
      }
    },
    Expression::Seq { items } => {
      for it in items {
        collect_exprs(it, out);
      }
    },
    Expression::Assert { cond, .. } => collect_exprs(cond, out),
    Expression::Emit { payload, .. } => collect_exprs(payload, out),
    Expression::AdtOp(inv) => {
      for a in &inv.arguments {
        collect_exprs(a, out);
      }
    },
    Expression::ContractCall { address, arguments, .. } => {
      collect_exprs(address, out);
      for a in arguments {
        collect_exprs(a, out);
      }
    },
    Expression::Literal { .. }
    | Expression::Var { .. }
    | Expression::Default { .. }
    | Expression::EnumRef { .. }
    | Expression::Map { .. }
    | Expression::Fold { .. }
    | Expression::Unimplemented => {},
  }
}

fn assert_valid_vm_ops(vm_ops: &[VmInstr], context: &str) {
  for instr in vm_ops {
    let op = instr
      .op()
      .unwrap_or_else(|| panic!("{context}: VmInstr missing `op`: {instr:?}"));
    match op {
      "idx" => {
        let Some(RuntimeValue::Array(path)) = instr.0.get("path") else {
          panic!("{context}: idx missing path array: {instr:?}");
        };
        for elt in path {
          let Some(obj) = elt.as_object() else {
            panic!("{context}: idx path element must be a `vm` object (not raw int): {elt:?}");
          };
          let vm = obj.get("vm").and_then(RuntimeValue::as_str);
          assert!(
            matches!(vm, Some("align" | "ref" | "stack")),
            "{context}: unexpected idx path vm kind: {elt:?}"
          );
        }
      },
      "push" => {
        let Some(val) = instr.0.get("value").and_then(RuntimeValue::as_object) else {
          panic!("{context}: push value must be a `vm:state-value` object: {instr:?}");
        };
        assert_eq!(
          val.get("vm").and_then(RuntimeValue::as_str),
          Some("state-value"),
          "{context}: push value must have vm=state-value: {instr:?}"
        );
      },
      _ => {},
    }
  }
}

fn assert_manifest_digests(manifest_art: &Artifact, entries: &[(&str, &str, &[u8])]) {
  let manifest_val: JsonValue = match serde_json::from_str(artifact_text(manifest_art)) {
    Ok(v) => v,
    Err(e) => panic!("invalid manifest JSON: {e}"),
  };
  assert_eq!(manifest_val["manifest-version"], "1");
  assert!(
    manifest_val.get("zkir").is_none(),
    "manifest must not list duplicate zkir directory"
  );

  for &(dir, file, bytes) in entries {
    let entry = &manifest_val[dir][file];
    assert_eq!(entry["type"], "file");
    assert_eq!(entry["size"].as_u64(), u64::try_from(bytes.len()).ok());
    let expected_hash = encode_base16(&sha256(bytes));
    assert_eq!(entry["hash"].as_str(), Some(expected_hash.as_str()));
  }
}

fn assert_private_vote_constructor_and_meta(ir: &MoonIr) {
  assert_eq!(ir.schema_version, 3);
  let Some(frontend) = &ir.frontend else {
    panic!("missing FrontendMeta");
  };
  assert_eq!(frontend.language, FrontendLanguage::Pact5);
  assert_eq!(frontend.source_module.as_deref(), Some("private-vote"));
  assert_eq!(
    frontend.metadata.get("compiler").map(String::as_str),
    Some("kda-pact-target-midnight")
  );
  assert_eq!(
    frontend.metadata.get("target-profile").map(String::as_str),
    Some("midnight")
  );
  assert!(frontend.source_hash.as_ref().is_some_and(|h| h.len() == 64));

  // C2: Constructor initial_state is Array of Nulls, init_ops initializes every slot,
  // and register_operations lists every exported circuit.
  assert_eq!(ir.ledger.len(), 3);
  match &ir.constructor.initial_state {
    StateValue::Array { items } => {
      assert_eq!(items.len(), 3);
      assert!(
        items.iter().all(|s| matches!(s, StateValue::Null)),
        "constructor.initial_state must be all Null leaves: {items:?}"
      );
    },
    other => panic!("expected StateValue::Array of Nulls, got {other:?}"),
  }
  assert_eq!(ir.constructor.init_ops.len(), 3);
  for init_op in &ir.constructor.init_ops {
    let Expression::AdtOp(inv) = init_op else {
      panic!("expected AdtOp in constructor.init_ops, got {init_op:?}");
    };
    assert_eq!(inv.operation, "resetToDefault");
    assert_valid_vm_ops(&inv.vm_ops, "constructor.init_ops");
  }
  assert_eq!(ir.constructor.register_operations, vec!["cast_vote".to_owned()]);
}

fn assert_private_vote_witnesses_and_natives(ir: &MoonIr) {
  let choice_wit = ir
    .witnesses
    .iter()
    .find(|w| w.name == "cast_vote_choice")
    .unwrap_or_else(|| panic!("missing cast_vote_choice witness"));
  assert_eq!(
    choice_wit.result_type,
    TypeDescriptor::Uint {
      maxval: IntLit::from_u128(255),
      alignment_bytes: None,
    }
  );
  assert!(ir.witnesses.iter().any(|w| w.name == "voter_secret"));
  assert!(ir.witnesses.iter().any(|w| w.name == "voter_nonce"));
  assert!(ir.witnesses.iter().any(|w| w.name == "merkle_path_0"));
  assert!(
    !ir.witnesses.iter().any(|w| w.name == "read_ballots"),
    "unused bare read_ballots witness must not be emitted"
  );

  // C3: All natives have class == "circuit", explicit internal_uniq, and zero dangling calls.
  assert!(!ir.natives.is_empty());
  for n in &ir.natives {
    assert_eq!(n.class, "circuit", "native `{}` must have class=\"circuit\"", n.name);
    assert!(
      n.internal_uniq.is_some(),
      "native `{}` must carry monomorphized internal_uniq",
      n.name
    );
  }
  assert!(
    ir.natives.iter().any(|n| {
      n.name == "transientHash"
        && n.arguments.len() == 1
        && n.arguments[0].arg_type
          == TypeDescriptor::Vector {
            length: 2,
            elt_type: Box::new(TypeDescriptor::Field),
          }
    }),
    "missing monomorphized transientHash(Vector<2, Field>) native: {:?}",
    ir.natives
  );
  assert!(
    ir.natives.iter().any(|n| n.name == "degradeToTransient"),
    "expected explicit degradeToTransient native for Bytes<32> -> Field coercion"
  );
}

fn assert_private_vote_circuit_ops(ir: &MoonIr) {
  let cast_vote = ir
    .circuits
    .iter()
    .find(|c| c.name == "cast_vote" && c.exported && c.proof)
    .unwrap_or_else(|| panic!("missing cast_vote circuit"));

  let mut exprs = Vec::new();
  collect_exprs_stmt(&cast_vote.body, &mut exprs);

  let (mut saw_set_member, mut saw_set_insert, mut saw_check_root) = (false, false, false);
  let (mut saw_counter_inc, mut saw_emit, mut thash_calls) = (false, false, 0_usize);

  for expr in &exprs {
    match expr {
      Expression::AdtOp(inv) => {
        assert_valid_vm_ops(&inv.vm_ops, &format!("{}.{}", inv.adt, inv.operation));
        match (inv.adt.as_str(), inv.operation.as_str()) {
          ("Set", "member") => {
            saw_set_member = true;
            assert_eq!(inv.vm_ops[0].op(), Some("dup"));
          },
          ("Set", "insert") => {
            saw_set_insert = true;
            assert_eq!(inv.vm_ops.len(), 5);
          },
          ("HistoricMerkleTree", "checkRoot") => {
            saw_check_root = true;
            assert_eq!(inv.vm_ops[0].op(), Some("dup"));
            assert_eq!(
              inv.vm_ops[2]
                .0
                .get("path")
                .and_then(RuntimeValue::as_array)
                .and_then(|a| a.first())
                .and_then(|v| v.get("value"))
                .and_then(RuntimeValue::as_i128),
              Some(2)
            );
          },
          ("Counter", "increment") => {
            saw_counter_inc = true;
            assert_eq!(inv.vm_ops[1].op(), Some("addi"));
          },
          _ => {},
        }
      },
      Expression::Emit {
        payload,
        payload_length,
        vm_ops,
        ..
      } => {
        saw_emit = true;
        assert!(
          !matches!(payload.as_ref(), Expression::Tuple { .. }),
          "Emit payload must be scalar/bytes, never Tuple"
        );
        assert_eq!(*payload_length, 32);
        assert_eq!(vm_ops.len(), 2);
        assert_eq!(vm_ops[0].op(), Some("push"));
        assert_eq!(vm_ops[1].op(), Some("log"));
        assert_valid_vm_ops(vm_ops, "Emit");
      },
      Expression::Call {
        function,
        function_uniq,
        arguments,
      } => {
        if function == "transientHash" {
          thash_calls += 1;
          assert_eq!(arguments.len(), 1, "transientHash must take 1 Vector<2, Field> arg");
          assert!(function_uniq.is_some());
        }
        let known = ir.witnesses.iter().any(|w| w.name == *function)
          || ir
            .natives
            .iter()
            .any(|n| n.name == *function && (*function_uniq == n.internal_uniq || function_uniq.is_none()))
          || ir.circuits.iter().any(|c| c.name == *function);
        assert!(known, "dangling Call to unknown function `{function}`");
      },
      _ => {},
    }
  }

  assert!(saw_set_member, "insert on nullifier table must check Set.member first");
  assert!(saw_set_insert, "insert on nullifier table must emit Set.insert");
  assert!(
    saw_check_root,
    "zk.merkle-member must emit HistoricMerkleTree.checkRoot"
  );
  assert!(saw_counter_inc, "write on counter table must emit Counter.increment");
  assert!(saw_emit, "emit-event must emit Expression::Emit");
  assert_eq!(
    thash_calls, 4,
    "depth-4 merkle-member must unroll 4 transientHash calls"
  );
}

fn assert_private_vote_privacy_and_caps(ir: &MoonIr) {
  let Some(privacy) = &ir.privacy else {
    panic!("missing PrivacyMeta");
  };
  for key in privacy.field_classes.keys() {
    assert!(
      key.contains('.'),
      "PrivacyMeta::field_classes key `{key}` must be qualified (<circuit>.<arg> or <Schema>.<field>)"
    );
  }
  assert_eq!(privacy.field_classes.get("ballot.secret"), Some(&PrivacyClass::Private));
  assert_eq!(privacy.field_classes.get("cast_vote.root"), Some(&PrivacyClass::Public));
  assert_eq!(
    privacy.field_classes.get("cast_vote.choice"),
    Some(&PrivacyClass::Private)
  );
  assert_eq!(
    privacy.field_roles.get("ballots_commitments"),
    Some(&FieldRole::Commitment)
  );
  assert_eq!(privacy.field_roles.get("spent_nullifiers"), Some(&FieldRole::Nullifier));
  assert_eq!(
    privacy.circuit_bounds.get("cast_vote").and_then(|b| b.max_constraints),
    Some(32_768)
  );

  let Some(caps) = &ir.capabilities else {
    panic!("missing CapabilitiesMeta");
  };
  assert_eq!(
    caps.governance,
    Some(GovernanceSpec::Capability {
      name: "GOVERNANCE".to_owned(),
    })
  );
  assert!(
    caps
      .capabilities
      .iter()
      .any(|c| c.name == "VOTE_CAST" && c.kind == CapabilityKind::Event)
  );
}

#[test]
fn compiles_private_vote_contract_to_canonical_moonproof_ir_v3() {
  let src = r#"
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

  let (artifacts, ir) = compile_ok("private_vote.pact", src, true);
  assert_private_vote_constructor_and_meta(&ir);
  assert_private_vote_witnesses_and_natives(&ir);
  assert_private_vote_circuit_ops(&ir);
  assert_private_vote_privacy_and_caps(&ir);

  let cbor_art = find_artifact(&artifacts, "managed/private_vote/compiler/contract.mpir");
  let info_art = find_artifact(&artifacts, "managed/private_vote/compiler/contract-info.json");
  let manifest_art = find_artifact(&artifacts, "managed/private_vote/compiler/contract-manifest.json");
  assert_manifest_digests(
    manifest_art,
    &[
      ("compiler", "contract.mpir", artifact_bytes(cbor_art)),
      ("compiler", "contract-info.json", artifact_bytes(info_art)),
    ],
  );
}

fn circuit_exprs<'a>(ir: &'a MoonIr, name: &str) -> Vec<&'a Expression> {
  let circuit = ir
    .circuits
    .iter()
    .find(|c| c.name == name)
    .unwrap_or_else(|| panic!("missing circuit `{name}`"));
  let mut exprs = Vec::new();
  collect_exprs_stmt(&circuit.body, &mut exprs);
  exprs
}

#[test]
fn compiles_defpact_state_machine_with_pact_id_and_nullifier_guard() {
  let src = r#"
    (module escrow-pact GOV
      @model [(target 'midnight)]
      (defcap GOV () true)

      (defpact swap:bool (amount:integer)
        (step-with-rollback
          (let ((ok:bool (> amount 0)))
            (enforce ok "positive amount")
            (yield { "locked": amount })
            true)
          true)
        (step
          (enforce (> amount 0) "release")))

      (defpact shielded-swap:bool (root:integer)
        @model [(private)]
        (step
          (let ((s:integer (zk.witness "swap_secret")))
            (enforce (> root 0) "valid root")
            (enforce (> s 0) "positive secret")
            true))
        (step
          (enforce (> root 0) "finalize")))
    )
  "#;

  let (_artifacts, ir) = compile_ok("escrow_pact.pact", src, false);

  for name in [
    "swap__step_0",
    "swap__rollback_0",
    "swap__step_1",
    "shielded_swap__step_0",
    "shielded_swap__step_1",
  ] {
    assert!(
      ir.constructor.register_operations.iter().any(|r| r == name),
      "missing `{name}` in register_operations"
    );
    let circuit = ir
      .circuits
      .iter()
      .find(|c| c.name == name)
      .unwrap_or_else(|| panic!("missing circuit `{name}`"));
    assert_eq!(
      circuit.arguments.first().map(|a| (a.name.as_str(), &a.arg_type)),
      Some(("pact_id", &TypeDescriptor::Bytes { length: 32 })),
      "defpact circuit `{name}` must take `pact_id: Bytes<32>` as first argument"
    );
  }

  let exprs0 = circuit_exprs(&ir, "swap__step_0");
  assert!(
    exprs0
      .iter()
      .any(|e| matches!(e, Expression::AdtOp(AdtOpInvocation { adt, operation, .. }) if adt == "Map" && operation == "member")),
    "swap__step_0 must check Map.member(pact_id)"
  );

  let exprs1 = circuit_exprs(&ir, "swap__step_1");
  assert!(
    exprs1
      .iter()
      .any(|e| matches!(e, Expression::AdtOp(AdtOpInvocation { adt, operation, .. }) if adt == "Map" && operation == "lookup")),
    "swap__step_1 must lookup previous PactExecState"
  );
  assert!(
    exprs1.iter().any(|e| {
      matches!(
        e,
        Expression::New {
          of_type: TypeDescriptor::Struct { name, .. },
          arguments,
        } if name == "PactExecState"
          && matches!(arguments.get(1), Some(Expression::Literal { value: RuntimeValue::Bool(true) }))
      )
    }),
    "final step swap__step_1 must mark PactExecState.completed = true"
  );

  let priv_exprs = circuit_exprs(&ir, "shielded_swap__step_1");
  assert!(
    priv_exprs
      .iter()
      .any(|e| matches!(e, Expression::AdtOp(AdtOpInvocation { adt, operation, .. }) if adt == "Set" && operation == "member")),
    "private defpact step 1 must check Set.member before inserting nullifier"
  );
  assert!(
    priv_exprs.iter().any(|e| {
      matches!(
        e,
        Expression::AdtOp(AdtOpInvocation { adt, operation, vm_ops, .. })
          if adt == "HistoricMerkleTree" && operation == "insert" && vm_ops.len() == 17
      )
    }),
    "private defpact must emit canonical 17-op HistoricMerkleTree.insert"
  );
}

fn assert_ledger_ops_ir(ir: &MoonIr) {
  // 1. Decimal literal 1.25 scaled accurately to 1_250_000_000_000 in `create_account`,
  //    with real schema name `account` (fields sorted by BTreeMap: balance=0, owner=1)
  //    and `with-capability` assert.
  let create_exprs = circuit_exprs(ir, "create_account");
  assert!(
    create_exprs.iter().any(|e| matches!(
      e,
      Expression::New {
        of_type: TypeDescriptor::Struct { name, .. },
        arguments,
      } if name == "account"
        && matches!(
          arguments.first(),
          Some(Expression::Literal { value: RuntimeValue::Int(1_250_000_000_000) })
        )
    )),
    "expected Expression::New with schema `account` and scaled decimal 1_250_000_000_000"
  );
  assert!(
    create_exprs.iter().any(|e| matches!(
      e,
      Expression::Assert { cond, .. }
        if matches!(cond.as_ref(), Expression::Call { function, .. } if function == "__cap_OWNER")
    )),
    "with-capability must assert capability helper returns true"
  );

  // 2. Partial `update` checks `Map.member` and merges untouched field `owner` from `Map.lookup`.
  let credit_exprs = circuit_exprs(ir, "credit_account");
  assert!(
    credit_exprs
      .iter()
      .any(|e| matches!(e, Expression::AdtOp(AdtOpInvocation { adt, operation, .. }) if adt == "Map" && operation == "member"))
      && credit_exprs
        .iter()
        .any(|e| matches!(e, Expression::AdtOp(AdtOpInvocation { adt, operation, .. }) if adt == "Map" && operation == "lookup")),
    "partial update must guard with Map.member and merge via Map.lookup"
  );

  // 3. Branch isolation: `guarded_branch` MUST emit Statement::If (not hoist `enforce` out!).
  let guarded = ir
    .circuits
    .iter()
    .find(|c| c.name == "guarded_branch")
    .unwrap_or_else(|| panic!("missing guarded_branch"));
  let has_stmt_if = match &guarded.body {
    Statement::Seq { items } => items.iter().any(|s| matches!(s, Statement::If { .. })),
    Statement::If { .. } => true,
    _ => false,
  };
  assert!(
    has_stmt_if,
    "Form::If with enforce must emit Statement::If, got {:?}",
    guarded.body
  );

  // 4. `with-default-read` checks `Map.member` and accesses `owner` at REAL schema index 1.
  let own_exprs = circuit_exprs(ir, "read_owner");
  assert!(
    own_exprs.iter().any(|e| matches!(
      e,
      Expression::EltRef { field, index, .. } if field == "owner" && *index == IntLit::ONE
    )),
    "EltRef for second schema field `owner` must have index 1 (not hardcoded 0)"
  );

  // 5. `Counter.read` returns `Uint<0..u64::MAX>` (NOT a Struct!).
  let visits_exprs = circuit_exprs(ir, "read_visits");
  assert!(
    visits_exprs.iter().any(|e| matches!(
      e,
      Expression::AdtOp(AdtOpInvocation { adt, operation, result_type, .. })
        if adt == "Counter"
          && operation == "read"
          && matches!(result_type, TypeDescriptor::Uint { maxval, .. } if maxval.as_u64() == Some(u64::MAX))
    )),
    "Counter.read must return Uint<0..u64::MAX>"
  );
}

#[test]
fn isolates_conditional_branch_side_effects_and_handles_table_ops_and_decimals() {
  let src = r#"
    (module ledger-ops GOV
      @model [
        (target 'midnight)
        (ledger-table accounts { 'adt: 'map })
        (ledger-table visits { 'adt: 'counter })
      ]

      (defcap GOV () true)
      (defcap OWNER (user:string)
        (enforce (!= user "") "non-empty owner")
        true)

      (defschema account
        owner:string
        balance:decimal)

      (defschema visit-row
        count:integer)

      (deftable accounts:{account})
      (deftable visits:{visit-row})

      (defun create-account:bool (id:string owner:string)
        (with-capability (OWNER owner)
          (require-capability (OWNER owner))
          (insert accounts id { "owner": owner, "balance": 1.25 })
          true))

      (defun credit-account:bool (id:string new-bal:decimal)
        (update accounts id { "balance": new-bal })
        true)

      (defun guarded-branch:bool (flag:bool id:string)
        (if flag
          (enforce (contains id accounts) "account must exist")
          true))

      (defun read-owner:string (id:string)
        (with-default-read accounts id
          { "owner": "", "balance": 0.0 }
          { "owner" := own }
          own))

      (defun read-visits:integer ()
        (read visits "total"))
    )
  "#;

  let (_artifacts, ir) = compile_ok("ledger_ops.pact", src, false);
  assert_ledger_ops_ir(&ir);
}

#[test]
fn rejects_hash_poseidon_with_target_incompatible() {
  let mut loader = TestLoader::with_zk();
  let src = r"
    (module bad-poseidon GOV
      @model [(target 'midnight)]
      (defcap GOV () true)
      (defun bad-hash:integer (x:integer)
        @model [(zk)]
        (hash-poseidon x))
    )
  ";

  let module = loader.load_module("bad_poseidon.pact", src);
  let (meta, _) = parse_module_meta(&module);
  let backend = MidnightBackend::new();
  let Err(diags) = backend.compile(&module, &meta, &CompileContext::default()) else {
    panic!("expected hash-poseidon to be rejected on midnight target");
  };
  assert!(
    diags.iter().any(|d| d.code == DIAG_TARGET_INCOMPATIBLE),
    "expected `{DIAG_TARGET_INCOMPATIBLE}`, got {diags:?}"
  );
}

#[test]
fn rejects_undisclosed_witness_leak_with_zk_taint_leak() {
  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module leaky-vote GOV
      @model [(target 'midnight)]
      (defcap GOV () true)
      (defun leak:integer ()
        @model [(zk)]
        (zk.witness "secret_key"))
    )
  "#;

  let module = loader.load_module("leaky_vote.pact", src);
  let (meta, _) = parse_module_meta(&module);
  let backend = MidnightBackend::new();
  let Err(diags) = backend.compile(&module, &meta, &CompileContext::default()) else {
    panic!("expected undisclosed witness return to fail with zk-taint-leak");
  };
  assert!(
    diags.iter().any(|d| d.code == DIAG_ZK_TAINT_LEAK),
    "expected `{DIAG_ZK_TAINT_LEAK}`, got {diags:?}"
  );
}

#[test]
fn rejects_unsupported_builtins_try_ungranted_cap_private_read_and_high_prec_decimal() {
  let cases = [
    (
      "unsupported_builtin.pact",
      r"
        (module bad-builtin GOV
          @model [(target 'midnight)]
          (defcap GOV () true)
          (defun bad:string (x:integer)
            (int-to-str 16 x))
        )
      ",
      DIAG_ZK_UNSUPPORTED_BUILTIN,
    ),
    (
      "bad_try.pact",
      r#"
        (module bad-try GOV
          @model [(target 'midnight)]
          (defcap GOV () true)
          (defun bad:bool (x:integer)
            (try false (enforce (> x 0) "pos")))
        )
      "#,
      DIAG_TARGET_INCOMPATIBLE,
    ),
    (
      "bad_cap.pact",
      r"
        (module bad-cap GOV
          @model [(target 'midnight)]
          (defcap GOV () true)
          (defcap ADMIN () true)
          (defun bad:bool ()
            (require-capability (ADMIN)))
        )
      ",
      DIAG_TARGET_INCOMPATIBLE,
    ),
    (
      "bad_priv_read.pact",
      r"
        (module bad-priv-read GOV
          @model [
            (target 'midnight)
            (private-table notes { 'adt: 'historic-merkle-tree, 'depth: 8 })
          ]
          (defcap GOV () true)
          (defschema note val:integer)
          (deftable notes:{note})
          (defun bad:bool (k:string)
            (let ((r:object{note} (read notes k)))
              true))
        )
      ",
      DIAG_TARGET_INCOMPATIBLE,
    ),
    (
      "bad_user_guard.pact",
      r"
        (module bad-ug GOV
          @model [(target 'midnight)]
          (defcap GOV () true)
          (defun always-ok:bool () true)
          (defun bad:guard ()
            (create-user-guard (always-ok)))
        )
      ",
      DIAG_TARGET_INCOMPATIBLE,
    ),
    (
      "bad_decimal.pact",
      r"
        (module bad-dec GOV
          @model [(target 'midnight)]
          (defcap GOV () true)
          (defun bad:decimal ()
            1.0000000000001)
        )
      ",
      DIAG_TARGET_INCOMPATIBLE,
    ),
  ];

  let backend = MidnightBackend::new();
  for (file, src, expected_code) in cases {
    let mut loader = TestLoader::with_zk();
    let module = loader.load_module(file, src);
    let (meta, _) = parse_module_meta(&module);
    let Err(diags) = backend.compile(&module, &meta, &CompileContext::default()) else {
      panic!("expected `{file}` to be rejected with `{expected_code}`");
    };
    assert!(
      diags.iter().any(|d| d.code == expected_code),
      "{file}: expected `{expected_code}`, got {diags:?}"
    );
  }
}

#[test]
fn compiles_stdlib_crypto_own_pk_keccak256_and_block_time_timelock() {
  let src = r#"
    (module crypto-timelock GOV
      @model [(target 'midnight)]
      (defcap GOV () true)

      (defun verify-and-check:bool
        (msg:string sig:string pk:string x:integer unlock-at:time deadline:time)
        (let ((caller:string (zk.disclose (zk.own-public-key)))
              (digest:string (hash-keccak256 [msg caller]))
              (pt:integer (zk.hash-to-curve x))
              (now:time (at 'block-time (chain-data))))
          (enforce (>= now unlock-at) "too early")
          (enforce (< (at 'block-time (chain-data)) deadline) "expired")
          (enforce (<= (at 'block-time (chain-data)) deadline) "past deadline")
          (enforce (> (at 'block-time (chain-data)) unlock-at) "not strictly after unlock")
          (enforce (zk.verify-ed25519 digest sig pk) "bad ed25519")
          (enforce (zk.verify-p256 digest sig pk) "bad p256")
          (>= pt 0)))
    )
  "#;

  let (_artifacts, ir) = compile_ok("crypto_timelock.pact", src, true);

  // 1. Verify ownPublicKey native has class == "witness" and returns ZswapCoinPublicKey.
  let own_pk = ir
    .natives
    .iter()
    .find(|n| n.name == "ownPublicKey")
    .unwrap_or_else(|| panic!("missing ownPublicKey native: {:?}", ir.natives));
  assert_eq!(own_pk.class, "witness");
  assert!(own_pk.internal_uniq.is_some());
  assert!(
    matches!(
      &own_pk.result_type,
      TypeDescriptor::Struct { name, elements }
        if name == "ZswapCoinPublicKey"
          && elements.len() == 1
          && elements[0].name == "bytes"
          && elements[0].field_type == TypeDescriptor::Bytes { length: 32 }
    ),
    "ownPublicKey result type must be ZswapCoinPublicKey, got: {:?}",
    own_pk.result_type
  );

  // 2. Verify keccak256, ed25519Verify, secp256r1EcdsaVerify, hashToCurve, and jubjubPointX natives.
  for expected in [
    "keccak256",
    "ed25519Verify",
    "secp256r1EcdsaVerify",
    "hashToCurve",
    "jubjubPointX",
  ] {
    let n = ir
      .natives
      .iter()
      .find(|n| n.name == expected)
      .unwrap_or_else(|| panic!("missing `{expected}` native: {:?}", ir.natives));
    assert_eq!(n.class, "circuit", "`{expected}` must have class=\"circuit\"");
    assert!(n.internal_uniq.is_some(), "`{expected}` must have internal_uniq");
  }

  // 3. Verify all 4 Kernel.blockTime* ADT ops are emitted with valid Impact VM ops.
  let exprs = circuit_exprs(&ir, "verify_and_check");
  for expected_op in [
    "blockTimeGte",
    "blockTimeLessThan",
    "blockTimeLte",
    "blockTimeGreaterThan",
  ] {
    let found = exprs.iter().find_map(|e| match e {
      Expression::AdtOp(inv) if inv.adt == "Kernel" && inv.operation == expected_op => Some(inv),
      _ => None,
    });
    let inv = found.unwrap_or_else(|| panic!("missing Kernel.{expected_op} AdtOp in verify_and_check"));
    assert_eq!(inv.op_class, "read");
    assert_eq!(inv.result_type, TypeDescriptor::Boolean);
    assert_valid_vm_ops(&inv.vm_ops, expected_op);
  }
}

#[test]
fn compiles_list_and_merkle_tree_ledger_adts() {
  let src = r#"
    (module adt-suite GOV
      @model [
        (target 'midnight)
        (ledger-table events-list { 'adt: 'list })
        (ledger-table leaves-tree { 'adt: 'merkle-tree, 'depth: 10 })
      ]
      (defcap GOV () true)

      (defschema entry
        val:integer)

      (deftable events-list:{entry})
      (deftable leaves-tree:{entry})

      (defun push-and-peek:integer (v:integer)
        (insert events-list "k" { "val": v })
        (insert leaves-tree "k" { "val": v })
        (let ((head:object{entry} (read events-list "head"))
              (root:integer (read leaves-tree "root")))
          (+ (at "val" head) root)))
    )
  "#;

  let (_artifacts, ir) = compile_ok("adt_suite.pact", src, false);

  assert!(
    ir.ledger
      .iter()
      .any(|f| f.name == "events_list" && matches!(f.storage, Storage::List { .. })),
    "missing Storage::List field: {:?}",
    ir.ledger
  );
  assert!(
    ir.ledger
      .iter()
      .any(|f| f.name == "leaves_tree" && matches!(f.storage, Storage::MerkleTree { .. })),
    "missing Storage::MerkleTree field: {:?}",
    ir.ledger
  );

  // Constructor init_ops: canonical 3-slot List.resetToDefault & 2-slot MerkleTree.resetToDefault.
  assert_eq!(ir.constructor.init_ops.len(), 2);
  let mut saw_list_init = false;
  let mut saw_tree_init = false;
  for init_op in &ir.constructor.init_ops {
    let Expression::AdtOp(inv) = init_op else {
      panic!("expected AdtOp in init_ops: {init_op:?}");
    };
    assert_eq!(inv.operation, "resetToDefault");
    assert_valid_vm_ops(&inv.vm_ops, &format!("{}.resetToDefault", inv.adt));
    match inv.adt.as_str() {
      "List" => {
        saw_list_init = true;
        assert_eq!(inv.vm_ops.len(), 3);
        let arr_len = inv.vm_ops[1]
          .0
          .get("value")
          .and_then(|v| v.get("values"))
          .and_then(RuntimeValue::as_array)
          .map(Vec::len);
        assert_eq!(arr_len, Some(3), "List init must push 3-slot [null, null, 0u64] array");
      },
      "MerkleTree" => {
        saw_tree_init = true;
        assert_eq!(inv.vm_ops.len(), 3);
        let arr_len = inv.vm_ops[1]
          .0
          .get("value")
          .and_then(|v| v.get("values"))
          .and_then(RuntimeValue::as_array)
          .map(Vec::len);
        assert_eq!(
          arr_len,
          Some(2),
          "MerkleTree init must push 2-slot [BoundedMerkleTree, 0u64] array"
        );
      },
      other => panic!("unexpected ADT in init_ops: {other}"),
    }
  }
  assert!(saw_list_init && saw_tree_init);

  // Circuit body ops: List.pushFront (13 ops), List.head (15 ops), MerkleTree.insert (10 ops), MerkleTree.root (5 ops).
  let exprs = circuit_exprs(&ir, "push_and_peek");
  let check_op = |adt: &str, op: &str, expected_len: usize| {
    let inv = exprs
      .iter()
      .find_map(|e| match e {
        Expression::AdtOp(inv) if inv.adt == adt && inv.operation == op => Some(inv),
        _ => None,
      })
      .unwrap_or_else(|| panic!("missing {adt}.{op} in push_and_peek"));
    assert_eq!(
      inv.vm_ops.len(),
      expected_len,
      "{adt}.{op} vm_ops len mismatch: {:?}",
      inv.vm_ops
    );
    assert_valid_vm_ops(&inv.vm_ops, &format!("{adt}.{op}"));
  };
  check_op("List", "pushFront", 13);
  check_op("List", "head", 15);
  check_op("MerkleTree", "insert", 10);
  check_op("MerkleTree", "root", 5);
}

#[test]
fn compiles_managed_capability_with_user_manager_and_event() {
  let src = r#"
    (module managed-token GOV
      @model [(target 'midnight)]
      (defcap GOV () true)

      (defun transfer-mgr:integer (managed:integer requested:integer)
        (enforce (>= managed requested) "insufficient allowance")
        (- managed requested))

      (defcap TRANSFER (sender:string receiver:string amount:integer)
        @managed amount transfer-mgr
        (enforce (> amount 0) "positive transfer required")
        true)

      (defun transfer:bool (sender:string receiver:string amount:integer)
        (with-capability (TRANSFER sender receiver amount)
          (require-capability (TRANSFER sender receiver amount))
          true))
    )
  "#;

  let (_artifacts, ir) = compile_ok("managed_token.pact", src, true);

  let Some(caps) = &ir.capabilities else {
    panic!("missing CapabilitiesMeta");
  };
  let transfer_cap = caps
    .capabilities
    .iter()
    .find(|c| c.name == "TRANSFER")
    .unwrap_or_else(|| panic!("missing TRANSFER in capabilities: {:?}", caps.capabilities));
  assert_eq!(transfer_cap.kind, CapabilityKind::Managed);
  assert_eq!(transfer_cap.managed_param.as_deref(), Some("amount"));
  assert_eq!(transfer_cap.manager_circuit.as_deref(), Some("transfer_mgr"));

  let exprs = circuit_exprs(&ir, "transfer");
  assert!(
    exprs.iter().any(|e| matches!(
      e,
      Expression::Assert { cond, .. }
        if matches!(cond.as_ref(), Expression::Call { function, .. } if function == "__cap_TRANSFER")
    )),
    "with-capability must assert __cap_TRANSFER"
  );
  assert!(
    exprs.iter().any(|e| matches!(
      e,
      Expression::Call { function, arguments, .. } if function == "transfer_mgr" && arguments.len() == 2
    )),
    "with-capability on @managed cap must invoke transfer_mgr(managed, requested)"
  );
  assert!(
    exprs.iter().any(|e| matches!(e, Expression::Emit { .. })),
    "with-capability on @managed cap must emit MIP-0002 event"
  );
}

#[test]
fn compiles_cross_contract_modref_calls_with_contracts_table() {
  let src = r"
    (interface token-v1
      (defun transfer:bool (to:string amount:integer))
    )

    (module router GOV
      @model [(target 'midnight)]
      (defcap GOV () true)

      (defun forward:bool (token:module{token-v1} to:string amt:integer)
        (token::transfer to amt))
    )
  ";

  // 1. Default MidnightBackend path (inferred contract circuit sigs + back-patching).
  let (_artifacts, ir) = compile_ok("router.pact", src, true);
  assert_eq!(ir.contracts.len(), 1, "expected 1 contract type in ir.contracts");
  assert!(
    matches!(
      &ir.contracts[0],
      TypeDescriptor::Contract { name, circuits }
        if name == "token_v1"
          && circuits.len() == 1
          && circuits[0].name == "transfer"
          && circuits[0].argument_types == vec![TypeDescriptor::Bytes { length: 32 }, TypeDescriptor::Field]
          && circuits[0].result_type == TypeDescriptor::Boolean
    ),
    "unexpected ir.contracts[0]: {:?}",
    ir.contracts[0]
  );

  let forward = ir
    .circuits
    .iter()
    .find(|c| c.name == "forward")
    .unwrap_or_else(|| panic!("missing forward circuit"));
  assert!(
    matches!(
      &forward.arguments[0].arg_type,
      TypeDescriptor::Contract { name, circuits } if name == "token_v1" && circuits.len() == 1
    ),
    "forward token arg must be patched TypeDescriptor::Contract, got: {:?}",
    forward.arguments[0].arg_type
  );

  let exprs = circuit_exprs(&ir, "forward");
  assert!(
    exprs.iter().any(|e| matches!(
      e,
      Expression::ContractCall {
        circuit,
        address,
        address_type: TypeDescriptor::Contract { name, circuits },
        arguments,
      } if circuit == "transfer"
        && matches!(address.as_ref(), Expression::Var { name: v } if v == "token")
        && name == "token_v1"
        && circuits.len() == 1
        && arguments.len() == 2
    )),
    "expected Expression::ContractCall for token::transfer, got: {exprs:?}"
  );

  // 2. Explicit `lower_to_moon_ir_with_interfaces` path + CBOR round-trip.
  let mut loader = TestLoader::with_zk();
  let module = loader.load_module("router_iface.pact", src);
  let (meta, _) = parse_module_meta(&module);
  let ifaces: Vec<&Interface> = loader
    .modules
    .values()
    .filter_map(|d| match d {
      ModuleData::Interface(i) => Some(i.as_ref()),
      ModuleData::Module(_) => None,
    })
    .collect();
  assert_eq!(ifaces.len(), 1);
  let ir2 = match lower_to_moon_ir_with_interfaces(&module, &meta, &ifaces) {
    Ok(ir) => ir,
    Err(errs) => panic!("lower_to_moon_ir_with_interfaces failed: {errs:?}"),
  };
  let rt_bytes = to_cbor_vec(&ir2);
  let decoded = match from_cbor_slice(&rt_bytes) {
    Ok(d) => d,
    Err(e) => panic!("CBOR roundtrip failed: {e}"),
  };
  assert_eq!(decoded.contracts.len(), 1);
  assert!(matches!(
    &decoded.contracts[0],
    TypeDescriptor::Contract { name, circuits } if name == "token_v1" && circuits.len() == 1
  ));
}

fn compile_extended_ok(file: &str, src: &str) -> MoonIr {
  let mut loader = TestLoader::with_zk();
  let module = loader.load_module_extended(file, src);
  let tc = check_module(&module, &loader);
  assert!(tc.is_ok(), "{file} failed typechecking: {:?}", tc.diagnostics);
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "{file} meta diags: {meta_diags:?}");
  let backend = MidnightBackend::new();
  let artifacts = match backend.compile(&module, &meta, &CompileContext::default()) {
    Ok(a) => a,
    Err(diags) => panic!("{file} failed Midnight compilation: {diags:?}"),
  };
  let cbor = artifacts
    .iter()
    .find(|a| a.path.ends_with("contract.mpir"))
    .unwrap_or_else(|| panic!("{file}: missing contract.mpir"));
  let ArtifactContent::Binary(bytes) = &cbor.content else {
    panic!("{file}: contract.mpir must be binary");
  };
  match from_cbor_slice(bytes) {
    Ok(decoded) => decoded,
    Err(e) => panic!("{file}: CBOR decode failed: {e}"),
  }
}

fn assert_sugared_escrow_ir(ir: &MoonIr) {
  assert!(!ir.circuits.iter().any(|c| c.name == "init"));
  assert_eq!(ir.constructor.register_operations, vec!["cast".to_owned()]);
  assert_eq!(ir.constructor.arguments.len(), 2);
  assert_eq!(ir.constructor.arguments[0].name, "admin");
  assert!(matches!(
    &ir.constructor.arguments[0].arg_type,
    TypeDescriptor::Struct { name, .. } if name == "ZswapCoinPublicKey"
  ));
  assert_eq!(ir.constructor.arguments[1].name, "cap");
  assert_eq!(
    ir.constructor.arguments[1].arg_type,
    TypeDescriptor::Uint {
      maxval: IntLit::from_u128(u128::from(u32::MAX)),
      alignment_bytes: Some(4),
    }
  );
  assert!(!matches!(ir.constructor.body, Statement::Noop));
  assert_eq!(ir.constructor.init_ops.len(), ir.ledger.len());

  assert!(matches!(
    ir.descriptors.get("escrow_phase"),
    Some(TypeDescriptor::Enum { name, elements })
      if name == "escrow_phase" && elements == &["open", "funded", "closed"]
  ));
  assert!(ir.descriptors.contains_key("ZswapCoinPublicKey"));
  assert!(ir.descriptors.contains_key("ContractAddress"));
  assert!(ir.descriptors.contains_key("note"));
  assert!(!ir.descriptors.keys().any(|k| k.starts_with("__ledger_")));

  let balances = ir
    .ledger
    .iter()
    .find(|f| f.name == "balances")
    .unwrap_or_else(|| panic!("missing balances ledger field"));
  assert!(matches!(
    &balances.storage,
    Storage::Map {
      key: TypeDescriptor::Struct { name, .. },
      value: TypeDescriptor::Uint { maxval, alignment_bytes: Some(16) },
    } if name == "ZswapCoinPublicKey" && *maxval == IntLit::from_u128(u128::MAX)
  ));
  let phase = ir
    .ledger
    .iter()
    .find(|f| f.name == "phase")
    .unwrap_or_else(|| panic!("missing phase ledger field"));
  assert!(matches!(
    &phase.storage,
    Storage::Cell { of: TypeDescriptor::Enum { name, .. } } if name == "escrow_phase"
  ));

  let cast = ir
    .circuits
    .iter()
    .find(|c| c.name == "cast")
    .unwrap_or_else(|| panic!("missing cast circuit"));
  assert_eq!(cast.arguments.len(), 2);
  assert!(matches!(&cast.arguments[0].arg_type, TypeDescriptor::Enum { name, .. } if name == "escrow_phase"));
  assert!(matches!(&cast.arguments[1].arg_type, TypeDescriptor::Struct { name, .. } if name == "Either"));
  assert_eq!(
    cast.result_type,
    TypeDescriptor::Uint {
      maxval: IntLit::from_u128(u128::from(u64::MAX)),
      alignment_bytes: Some(8),
    }
  );
  assert!(ir.witnesses.iter().any(|w| w.name == "cast_secret"));
  assert!(ir.witnesses.iter().any(|w| w.name == "cast_amt"));

  let exprs = circuit_exprs(ir, "cast");
  assert!(exprs.iter().any(|e| matches!(
    e,
    Expression::EnumRef { of_type: TypeDescriptor::Enum { name, .. }, variant }
      if name == "escrow_phase" && variant == "open"
  )));
  assert!(exprs.iter().any(|e| matches!(
    e,
    Expression::AdtOp(AdtOpInvocation { adt, operation, field: Some(f), .. })
      if adt == "Set" && operation == "member" && f == "spent"
  )));
  assert!(exprs.iter().any(|e| matches!(
    e,
    Expression::AdtOp(AdtOpInvocation { adt, operation, field: Some(f), .. })
      if adt == "Map" && operation == "member" && f == "balances"
  )));
}

#[test]
fn compiles_full_sugared_contract_with_definit_defenum_defledger_maybe_either() {
  let src = r#"
    (module shielded_escrow GOV
      @model [(target 'midnight)]
      (defcap GOV () true)
      (defenum escrow-phase open funded closed)
      (defschema note
        owner:pubkey
        amount:u64
        small:u8
        salt:bytes32)

      (defledger tally:counter)
      (defledger spent:nullifier)
      (defledger balances:(map pubkey u128))
      (defledger notes:(private-tree 20 object{note}))
      (defledger phase:escrow-phase)
      (defledger limit:(cell u32))

      (definit (admin:pubkey cap:u32)
        (ledger.set phase escrow-phase.open)
        (ledger.set limit cap)
        (ledger.put balances admin 100))

      (defcircuit cast:u64 (choice:escrow-phase target:(either pubkey contract-addr) (witness secret:bytes32 amt:u64))
        (let* ((owner "alice")
               (amount amt)
               (small 1)
               (salt secret)
               (n { 'owner, 'amount, 'small, 'salt })
               (pub-amt:u64 (zk.disclose amt))
               (pub-secret:bytes32 (zk.disclose secret))
               (h (zk.persistent-hash [amt]))
               (opt:(maybe u64) (if (> (zk.disclose h) 0) (some pub-amt) none)))
          (when (> pub-amt 0)
            (ledger.inc tally 1)
            (ledger.spend! spent pub-secret)
            (ledger.commit! notes n))
          (unless (ledger.has? spent pub-secret)
            (ledger.set limit 9))
          (let ((has-bal:bool (ledger.has? balances "alice"))
                (step1 (-> 10 (+ 1) (* 2)))
                (step2 (->> 5 (+ 3) (* 2)))
                (phase-score (match choice
                  (escrow-phase.open 1)
                  (escrow-phase.funded 2)
                  (escrow-phase.closed 3)))
                (opt-score (match opt
                  ((some v) v)
                  (none 0)))
                (dest-tag (match target
                  ((left _pk) 1)
                  ((right _ca) 2))))
            (+ (+ (+ step1 step2) (+ phase-score opt-score))
               (if has-bal dest-tag 0)))))
    )
  "#;
  let ir = compile_extended_ok("shielded_escrow.pact", src);
  assert_sugared_escrow_ir(&ir);
}

#[test]
fn compiles_sound_guards_keysets_account_id_and_caller_contract() {
  let src = r#"
    (module sound_auth GOV
      @model [(target 'midnight)]
      (defcap GOV () true)
      (defledger treasury-guard:(cell guard))
      (defledger counter:counter)

      (definit ()
        (ledger.set treasury-guard (read-keyset 'treasury)))

      (defun admin-only:bool ()
        (enforce-keyset "admin")
        (ledger.inc counter 1)
        true)

      (defun guard-only:bool (g:guard)
        (enforce-guard g)
        true)

      (defun treasury-action:bool ()
        (enforce-guard (ledger.read treasury-guard))
        true)

      (defun compute-id:string (sk:bytes32)
        (zk.account-id sk))

      (defun inspect-caller:object ()
        (zk.caller-contract))
    )
  "#;

  let ir = compile_extended_ok("sound_auth.pact", src);

  // NEVER use ownPublicKey for enforce-guard / enforce-keyset!
  assert!(!ir.natives.iter().any(|n| n.name == "ownPublicKey"));

  let wit = ir
    .witnesses
    .iter()
    .find(|w| w.name == "wit_guard_sk")
    .unwrap_or_else(|| panic!("missing wit_guard_sk witness: {:?}", ir.witnesses));
  assert_eq!(wit.result_type, TypeDescriptor::Bytes { length: 32 });

  let ks_cell = ir
    .ledger
    .iter()
    .find(|f| f.name == "__ks_admin")
    .unwrap_or_else(|| panic!("missing synthesized __ks_admin cell: {:?}", ir.ledger));
  assert_eq!(
    ks_cell.storage,
    Storage::Cell {
      of: TypeDescriptor::Bytes { length: 32 }
    }
  );
  assert_eq!(
    ir.privacy.as_ref().and_then(|p| p.field_roles.get("__ks_admin")),
    Some(&FieldRole::Authority)
  );
  for arg_name in ["admin", "treasury"] {
    assert!(
      ir.constructor
        .arguments
        .iter()
        .any(|a| a.name == arg_name && a.arg_type == TypeDescriptor::Bytes { length: 32 }),
      "missing `{arg_name}` constructor arg: {:?}",
      ir.constructor.arguments
    );
  }

  let admin_exprs = circuit_exprs(&ir, "admin_only");
  assert!(admin_exprs.iter().any(|e| matches!(
    e,
    Expression::AdtOp(AdtOpInvocation { adt, operation, field: Some(f), .. })
      if adt == "Cell" && operation == "read" && f == "__ks_admin"
  )));
  assert!(admin_exprs.iter().any(|e| matches!(
    e,
    Expression::Assert { cond, .. }
      if matches!(cond.as_ref(), Expression::Eq { left, .. }
        if matches!(left.as_ref(), Expression::Call { function, .. } if function == "persistentHash"))
  )));

  let cid_exprs = circuit_exprs(&ir, "compute_id");
  assert!(cid_exprs.iter().any(|e| matches!(
    e,
    Expression::Call { function, arguments, .. }
      if function == "persistentHash"
        && matches!(arguments.as_slice(), [Expression::Vector { items }] if items.len() == 1)
  )));

  let caller_exprs = circuit_exprs(&ir, "inspect_caller");
  let caller_adt = caller_exprs
    .iter()
    .find_map(|e| match e {
      Expression::AdtOp(inv) if inv.adt == "Kernel" && inv.operation == "caller" => Some(inv),
      _ => None,
    })
    .unwrap_or_else(|| panic!("missing Kernel.caller AdtOp: {caller_exprs:?}"));
  assert_eq!(caller_adt.op_class, "read");
  assert_eq!(caller_adt.vm_ops.len(), 14);
  assert!(matches!(
    &caller_adt.result_type,
    TypeDescriptor::Struct { name, elements }
      if name == "Maybe"
        && elements.len() == 2
        && matches!(&elements[1].field_type, TypeDescriptor::Struct { name: en, .. } if en == "Either")
  ));
}

#[test]
fn rejects_read_keyset_outside_constructor_module_guard_and_define_keyset() {
  let backend = MidnightBackend::new();
  for (file, bad_src, expected_substr) in [
    (
      "rk_outside.pact",
      r#"(module rk_out GOV (defcap GOV () true) (defun bad:guard () (read-keyset "k")))"#,
      "only supported inside a constructor",
    ),
    (
      "mod_guard.pact",
      r#"(module mg_bad GOV (defcap GOV () true) (defun bad:guard () (create-module-guard "m")))"#,
      "`create-module-guard` is not supported",
    ),
    (
      "def_ks.pact",
      r#"(module dks_bad GOV (defcap GOV () true) (defun bad:string (g:guard) (define-keyset "k" g)))"#,
      "`define-keyset` is not supported",
    ),
  ] {
    let mut l = TestLoader::with_zk();
    let m = l.load_module(file, bad_src);
    let (mm, _) = parse_module_meta(&m);
    let Err(diags) = backend.compile(&m, &mm, &CompileContext::default()) else {
      panic!("{file}: expected compilation failure");
    };
    assert!(
      diags
        .iter()
        .any(|d| d.code == DIAG_TARGET_INCOMPATIBLE && d.message.contains(expected_substr)),
      "{file}: expected DIAG_TARGET_INCOMPATIBLE containing `{expected_substr}`, got: {diags:?}"
    );
  }
}

#[test]
fn merkle_member_hashes_leaf_with_mdn_lh_and_checks_explicit_historic_and_private_trees() {
  let src = r#"
    (module merkle_parity GOV
      @model [(target 'midnight)]
      (defcap GOV () true)

      (defledger hist-tree:(historic-merkle-tree 8 bytes32))
      (defledger priv-tree:(private-tree 6 bytes32))

      (defcircuit insert-hist:unit (leaf:bytes32)
        (ledger.commit! hist-tree leaf))

      (defcircuit verify-hist:unit (leaf:bytes32)
        (enforce (zk.merkle-member (ledger.read hist-tree) leaf) "missing from hist-tree"))

      (defcircuit verify-priv:unit ((witness secret-leaf:bytes32))
        (enforce (zk.merkle-member (ledger.read priv-tree) secret-leaf) "missing from priv-tree"))
    )
  "#;
  let mut loader = TestLoader::with_zk();
  let module = loader.load_module_extended("merkle_parity.pact", src);
  let tc = kda_pact_typecheck::Checker::new(&loader).check_module(&module);
  assert!(tc.diagnostics.is_empty(), "typecheck failed: {:?}", tc.diagnostics);

  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "{meta_diags:?}");

  let ir = match crate::lower_to_moon_ir(&module, &meta) {
    Ok(ir) => ir,
    Err(errs) => panic!("lowering failed: {errs:?}"),
  };

  for (circuit_name, tree_field, expected_depth) in [
    ("verify_hist", "hist_tree", 8),
    ("verify_priv", "priv_tree_commitments", 6),
  ] {
    let exprs = circuit_exprs(&ir, circuit_name);
    assert!(
      exprs.iter().any(|e| matches!(
        e,
        Expression::Call { function, arguments, .. }
          if function == "persistentHash"
            && matches!(
              arguments.as_slice(),
              [Expression::Tuple { items }]
                if items.len() == 2
                  && matches!(
                    &items[0].value,
                    Expression::Literal { value: RuntimeValue::Bytes(b) } if b.as_slice() == b"mdn:lh"
                  )
            )
      )),
      "{circuit_name}: missing persistentHash([\"mdn:lh\", leaf])"
    );
    assert!(
      exprs
        .iter()
        .any(|e| matches!(e, Expression::Call { function, .. } if function == "degradeToTransient")),
      "{circuit_name}: missing degradeToTransient on leaf hash"
    );
    assert!(
      exprs.iter().any(|e| matches!(
        e,
        Expression::AdtOp(AdtOpInvocation { adt, operation, field: Some(f), .. })
          if adt == "HistoricMerkleTree" && operation == "checkRoot" && f == tree_field
      )),
      "{circuit_name}: missing HistoricMerkleTree.checkRoot on `{tree_field}`"
    );
    let thash_count = exprs
      .iter()
      .filter(|e| matches!(e, Expression::Call { function, .. } if function == "transientHash"))
      .count();
    assert_eq!(
      thash_count, expected_depth,
      "{circuit_name}: expected {expected_depth} transientHash calls for depth-{expected_depth} tree"
    );
  }
}

#[test]
fn compiles_ledger_dec_ledger_lookup_and_verify_secp256k1() {
  let src = r"
    (module ergonomic_ops GOV
      @model [(target 'midnight)]
      (defcap GOV () true)

      (defledger supply:counter)
      (defledger balances:(map bytes32 u64))

      (defcircuit burn-lit:unit ()
        (ledger.dec supply 5))

      (defcircuit burn-dyn:unit (delta:u64)
        (ledger.dec supply delta))

      (defcircuit get-maybe:(maybe u64) (acct:bytes32)
        (ledger.lookup balances acct))

      (defcircuit get-or-zero:u64 (acct:bytes32)
        (match (ledger.lookup balances acct)
          ((some v) v)
          (none 0)))

      (defcircuit check-btc-sig:bool (msg:bytes32 sig:bytes64 pk:bytes32)
        (zk.verify-secp256k1 msg sig pk))
    )
  ";
  let mut loader = TestLoader::with_zk();
  let module = loader.load_module_extended("ergonomic_ops.pact", src);
  let tc = kda_pact_typecheck::Checker::new(&loader).check_module(&module);
  assert!(tc.diagnostics.is_empty(), "typecheck failed: {:?}", tc.diagnostics);

  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "{meta_diags:?}");

  let ir = match crate::lower_to_moon_ir(&module, &meta) {
    Ok(ir) => ir,
    Err(errs) => panic!("lowering failed: {errs:?}"),
  };

  // 1. `ledger.dec` (literal and dynamic) emits `Counter.decrement` with `subi`.
  for cname in ["burn_lit", "burn_dyn"] {
    let exprs = circuit_exprs(&ir, cname);
    let dec = exprs
      .iter()
      .find_map(|e| match e {
        Expression::AdtOp(inv)
          if inv.adt == "Counter" && inv.operation == "decrement" && inv.field.as_deref() == Some("supply") =>
        {
          Some(inv)
        },
        _ => None,
      })
      .unwrap_or_else(|| panic!("{cname}: missing Counter.decrement on supply"));
    assert_eq!(dec.vm_ops.len(), 3);
    assert_eq!(dec.vm_ops[1].op(), Some("subi"));
  }

  // 2. `ledger.lookup` emits `Map.member` + `Map.lookup` and constructs `Maybe<u64>`.
  for cname in ["get_maybe", "get_or_zero"] {
    let exprs = circuit_exprs(&ir, cname);
    assert!(
      exprs.iter().any(|e| matches!(
        e,
        Expression::AdtOp(AdtOpInvocation { adt, operation, field: Some(f), .. })
          if adt == "Map" && operation == "member" && f == "balances"
      )),
      "{cname}: missing Map.member"
    );
    assert!(
      exprs.iter().any(|e| matches!(
        e,
        Expression::AdtOp(AdtOpInvocation { adt, operation, field: Some(f), .. })
          if adt == "Map" && operation == "lookup" && f == "balances"
      )),
      "{cname}: missing Map.lookup"
    );
    assert!(
      exprs.iter().any(|e| matches!(
        e,
        Expression::New { of_type: TypeDescriptor::Struct { name, .. }, .. } if name == "Maybe"
      )),
      "{cname}: missing Maybe struct construction"
    );
  }

  // 3. `zk.verify-secp256k1` lowers to `secp256k1EcdsaVerify` with `Secp256k1Point`.
  let secp_exprs = circuit_exprs(&ir, "check_btc_sig");
  assert!(
    secp_exprs
      .iter()
      .any(|e| matches!(e, Expression::Call { function, .. } if function == "secp256k1EcdsaVerify")),
    "check_btc_sig must call secp256k1EcdsaVerify"
  );
  assert!(
    ir.natives.iter().any(|n| {
      n.name == "secp256k1EcdsaVerify"
        && n.arguments.len() == 3
        && n.arguments[2].arg_type == TypeDescriptor::Secp256k1Point
    }),
    "missing secp256k1EcdsaVerify native with Secp256k1Point: {:?}",
    ir.natives
  );
}

#[test]
fn scalability_60_circuit_contract_taint_and_midnight_compile() {
  use std::fmt::Write as _;

  let mut src = String::from(
    r"(module large_scale_registry GOV
  @model [(target 'midnight)]
  (defcap GOV () true)

  (defledger counter-total:counter)
  (defledger records:(map bytes32 u64))
  (defledger nullifiers:(nullifier bytes32))

  (defschema rec-0 a0:u64 b0:bytes32)
  (defschema rec-1 a1:u64 b1:bytes32)
  (defschema rec-2 a2:u64 b2:bytes32)
  (defschema rec-3 a3:u64 b3:bytes32)

  (defun helper-hash:bytes32 (tag:bytes32 x:bytes32 y:u64 z:u64 w:bytes32)
    @model [(private)]
    (zk.persistent-hash [tag x y z w]))

  (defun helper-record:bool (k:bytes32 v:u64)
    @model [(private)]
    (ledger.put records k v)
    (ledger.inc counter-total 1)
    true)
",
  );

  for i in 0..60_u32 {
    let _ = writeln!(
      src,
      r#"
  (defcircuit circuit-{i}:u64 (k:bytes32 v:u64 p1:u64 p2:u64 (witness secret:bytes32 salt:bytes32))
    (let ((h (helper-hash "tag:{i}" secret v p1 salt))
          (obj {{ "a0": (+ v p2), "b0": k }}))
      (enforce (!= h "") "empty hash")
      (let ((nul (zk.disclose (zk.persistent-hash ["nul:{i}" secret salt]))))
        (enforce (not (ledger.has? nullifiers nul)) "replay")
        (ledger.spend! nullifiers nul))
      (helper-record k (at "a0" obj))
      (match (ledger.lookup records k)
        ((some found) found)
        (none 0))))"#
    );
  }
  src.push_str("\n)\n");

  let mut loader = TestLoader::with_zk();
  let module = loader.load_module_extended("large_scale_registry.pact", &src);
  let tc = kda_pact_typecheck::Checker::new(&loader).check_module(&module);
  assert!(tc.diagnostics.is_empty(), "typecheck failed: {:?}", tc.diagnostics);

  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "{meta_diags:?}");

  let profile = kda_pact_target::midnight_profile();
  let val_diags = kda_pact_target::validate_module_for_target(&module, &meta, &profile);
  assert!(val_diags.is_empty(), "validation failed: {val_diags:?}");

  let taint_diags = kda_pact_target::analyze_taint(&module, &meta, &profile);
  assert!(taint_diags.is_empty(), "taint analysis failed: {taint_diags:?}");

  let backend = MidnightBackend::new();
  let mut ctx = CompileContext::default();
  ctx.options.insert("prevalidated".to_owned(), "true".to_owned());
  let artifacts = match backend.compile(&module, &meta, &ctx) {
    Ok(a) => a,
    Err(errs) => panic!("MidnightBackend::compile failed on 60-circuit contract: {errs:?}"),
  };
  let Some(mpir_art) = artifacts.iter().find(|a| a.path.ends_with("/compiler/contract.mpir")) else {
    panic!("missing contract.mpir");
  };
  let ArtifactContent::Binary(bytes) = &mpir_art.content else {
    panic!("contract.mpir must be binary");
  };
  let ir = match from_cbor_slice(bytes) {
    Ok(ir) => ir,
    Err(e) => panic!("CBOR decode failed: {e}"),
  };
  assert_eq!(ir.constructor.register_operations.len(), 60);
}

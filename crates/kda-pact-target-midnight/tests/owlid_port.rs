//! End-to-end verification of the three real production `OwlID` Midnight Ledger 9
//! contracts ported to idiomatic Pact 5:
//! - `trust-registry.pact`
//! - `identity-registry.pact`
//! - `predicate-registry.pact`

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use kda_pact_fmt::{FormatOptions, format as format_pact};
use kda_pact_ir::{
  DefKind, Interface, LowerEnv, LowerError, LowerOptions, Module, ModuleData, SourceName, SourceText, Span, TopLevel,
  lower_with,
};
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{Entry, LineIndex, ParseOptions, parse_with};
use kda_pact_target::{
  ArtifactContent, CompileContext, TargetBackend, ZK_MODULE_SOURCE, ZK_VIRTUAL_URI, analyze_taint, midnight_profile,
  parse_module_meta, validate_module_for_target,
};
use kda_pact_target_midnight::MidnightBackend;
use kda_pact_target_midnight::lower::lower_to_moon_ir_with_interfaces;
use kda_pact_typecheck::{Checker, ModuleSource};
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};
use moonproof_runtime_ir::ir::{IntLit, StateValue, Storage};
use moonproof_runtime_ir::{
  AdtOpInvocation, Expression, FieldRole, FrontendLanguage, MoonIr, RuntimeValue, Statement, TypeDescriptor, VmInstr,
  from_cbor_slice, to_cbor_vec,
};

const TRUST_REGISTRY_SRC: &str = include_str!("owlid/trust-registry.pact");
const IDENTITY_REGISTRY_SRC: &str = include_str!("owlid/identity-registry.pact");
const PREDICATE_REGISTRY_SRC: &str = include_str!("owlid/predicate-registry.pact");

#[derive(Default)]
struct OwlLoader {
  modules: BTreeMap<ModuleName, ModuleData>,
  top: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
}

impl OwlLoader {
  fn with_zk() -> Self {
    let mut loader = Self::default();
    let _ = loader.load_with(
      ZK_VIRTUAL_URI,
      ZK_MODULE_SOURCE,
      ParseOptions::default(),
      LowerOptions::default(),
    );
    loader
  }

  fn load_extended(&mut self, file: &str, text: &str) -> (Arc<Module>, Vec<Arc<Interface>>) {
    self.load_with(file, text, ParseOptions::extended(), LowerOptions::extended())
  }

  fn load_with(
    &mut self,
    file: &str,
    text: &str,
    parse_opts: ParseOptions,
    lower_opts: LowerOptions,
  ) -> (Arc<Module>, Vec<Arc<Interface>>) {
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
    let mut interfaces = Vec::new();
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
              self.modules.insert(i.name.clone(), ModuleData::Interface(i.clone()));
              interfaces.push(i);
            },
            _ => {},
          }
        },
        Item::Expr(_) | Item::Defun(_) | Item::Defconst(_) => {},
      }
    }
    let Some(module) = last_module else {
      panic!("no module found in {file}");
    };
    (module, interfaces)
  }
}

impl LowerEnv for OwlLoader {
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

impl ModuleSource for OwlLoader {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.modules.get(name).cloned()
  }
}

fn compile_owlid_contract(file: &str, src: &str, out_mpir_name: &str) -> (MoonIr, Vec<u8>) {
  // 1. Format cleanly with `kda-pact-fmt` under `ParseOptions::extended()` and assert idempotence.
  let fmt_opts = FormatOptions {
    width: 100,
    entry: Entry::Program,
    parse_options: ParseOptions::extended(),
  };
  let formatted = match format_pact(src, &fmt_opts) {
    Ok(f) => f,
    Err(err) => panic!("kda-pact-fmt failed on {file}: {err}"),
  };
  let formatted_twice = match format_pact(&formatted, &fmt_opts) {
    Ok(f) => f,
    Err(err) => panic!("kda-pact-fmt second pass failed on {file}: {err}"),
  };
  assert_eq!(formatted, formatted_twice, "{file}: formatter is not idempotent");

  // 2. Parse + lower with `ParseOptions::extended()` and `LowerOptions::extended()`.
  let mut loader = OwlLoader::with_zk();
  let (module, interfaces) = loader.load_extended(file, src);

  // 2b. Full Pact 5 static typechecking via `kda-pact-typecheck`.
  let tc_report = Checker::new(&loader).check_module(&module);
  assert!(
    tc_report.diagnostics.is_empty(),
    "{file}: kda-pact-typecheck diagnostics: {:?}",
    tc_report.diagnostics
  );

  // 3. Parse `@model` metadata, run Midnight target validation & privacy taint analysis with 0 errors.
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(
    meta_diags.is_empty(),
    "{file}: parse_module_meta diagnostics: {meta_diags:?}"
  );

  let profile = midnight_profile();
  let val_diags = validate_module_for_target(&module, &meta, &profile);
  assert!(
    val_diags.is_empty(),
    "{file}: validate_module_for_target diagnostics: {val_diags:?}"
  );

  let taint_diags = analyze_taint(&module, &meta, &profile);
  assert!(
    taint_diags.is_empty(),
    "{file}: analyze_taint diagnostics: {taint_diags:?}"
  );

  // 4. Compile via `MidnightBackend` to canonical MoonIr v3 (`contract.mpir`).
  let backend = MidnightBackend::new();
  let artifacts = match backend.compile(&module, &meta, &CompileContext::default()) {
    Ok(a) => a,
    Err(errs) => panic!("{file}: MidnightBackend::compile failed: {errs:?}"),
  };
  assert_eq!(artifacts.len(), 3, "{file}: expected 3 canonical compiler artifacts");
  let Some(mpir_art) = artifacts.iter().find(|a| a.path.ends_with("/compiler/contract.mpir")) else {
    panic!("{file}: missing contract.mpir artifact");
  };
  let ArtifactContent::Binary(mpir_bytes) = &mpir_art.content else {
    panic!("{file}: contract.mpir must be binary");
  };

  let ir = match from_cbor_slice(mpir_bytes) {
    Ok(decoded) => decoded,
    Err(e) => panic!("{file}: failed to decode contract.mpir: {e}"),
  };
  assert_eq!(ir.schema_version, 3);
  let Some(frontend) = &ir.frontend else {
    panic!("{file}: missing FrontendMeta");
  };
  assert_eq!(frontend.language, FrontendLanguage::Pact5);

  // Also verify explicit interface lowering path round-trips cleanly when interfaces are present.
  if !interfaces.is_empty() {
    let iface_refs: Vec<&Interface> = interfaces.iter().map(Arc::as_ref).collect();
    let ir_with_ifaces = match lower_to_moon_ir_with_interfaces(&module, &meta, &iface_refs) {
      Ok(ir2) => ir2,
      Err(errs) => panic!("{file}: lower_to_moon_ir_with_interfaces failed: {errs:?}"),
    };
    let rt = to_cbor_vec(&ir_with_ifaces);
    if let Err(e) = from_cbor_slice(&rt) {
      panic!("{file}: interface-lowered CBOR round-trip failed: {e}");
    }
    assert_eq!(ir_with_ifaces.contracts, ir.contracts);
  }

  // Write `.mpir` to `/tmp/owlid_pact/<name>.mpir` for downstream ZKIR / CircuitSimulator verification.
  let out_dir = Path::new("/tmp/owlid_pact");
  if let Err(e) = std::fs::create_dir_all(out_dir) {
    panic!("failed to create /tmp/owlid_pact: {e}");
  }
  let out_path = out_dir.join(format!("{out_mpir_name}.mpir"));
  if let Err(e) = std::fs::write(&out_path, mpir_bytes) {
    panic!("failed to write {}: {e}", out_path.display());
  }

  verify_ir_vm_ops_and_state(&ir, file);

  (ir, mpir_bytes.clone())
}

fn verify_ir_vm_ops_and_state(ir: &MoonIr, file: &str) {
  // Verify every `init_op` and circuit body `AdtOp` has well-formed Impact VM instructions.
  assert_eq!(ir.constructor.init_ops.len(), ir.ledger.len());
  match &ir.constructor.initial_state {
    StateValue::Array { items } => {
      assert_eq!(items.len(), ir.ledger.len());
      assert!(items.iter().all(|s| matches!(s, StateValue::Null)));
    },
    other => panic!("{file}: expected StateValue::Array of Nulls, got {other:?}"),
  }
  for init_op in &ir.constructor.init_ops {
    if let Expression::AdtOp(inv) = init_op {
      assert_valid_vm_ops(&inv.vm_ops, &format!("{file}:init_op:{}", inv.adt));
    }
  }
  for c in &ir.circuits {
    let mut exprs = Vec::new();
    collect_exprs_stmt(&c.body, &mut exprs);
    for e in exprs {
      if let Expression::AdtOp(inv) = e {
        assert_valid_vm_ops(&inv.vm_ops, &format!("{file}:{}:{}.{}", c.name, inv.adt, inv.operation));
      }
    }
  }

  // NEVER emit `ownPublicKey` for auth in any OwlID contract!
  assert!(
    !ir.natives.iter().any(|n| n.name == "ownPublicKey"),
    "{file}: must not use ownPublicKey for Ownable auth"
  );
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

fn circuit_exprs<'a>(ir: &'a MoonIr, name: &str) -> Vec<&'a Expression> {
  let Some(c) = ir.circuits.iter().find(|c| c.name == name) else {
    let names: Vec<&str> = ir.circuits.iter().map(|c| c.name.as_str()).collect();
    panic!("missing circuit `{name}`; available: {names:?}");
  };
  let mut out = Vec::new();
  collect_exprs_stmt(&c.body, &mut out);
  out
}

fn assert_valid_vm_ops(vm_ops: &[VmInstr], context: &str) {
  for instr in vm_ops {
    let Some(op) = instr.op() else {
      panic!("{context}: VmInstr missing `op`: {instr:?}");
    };
    match op {
      "idx" => {
        let Some(RuntimeValue::Array(path)) = instr.0.get("path") else {
          panic!("{context}: idx missing path array: {instr:?}");
        };
        for elt in path {
          let Some(obj) = elt.as_object() else {
            panic!("{context}: idx path element must be a `vm` object: {elt:?}");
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
      "rem" => {
        assert!(
          matches!(instr.0.get("cached"), Some(RuntimeValue::Bool(_))),
          "{context}: rem must specify boolean `cached`: {instr:?}"
        );
      },
      _ => {},
    }
  }
}

fn assert_has_wit_guard_sk(ir: &MoonIr, contract: &str) {
  let Some(wit) = ir.witnesses.iter().find(|w| w.name == "wit_guard_sk") else {
    panic!("{contract}: missing `wit_guard_sk` witness for Ownable preimage auth");
  };
  assert_eq!(wit.result_type, TypeDescriptor::Bytes { length: 32 });

  let assert_owner_exprs = circuit_exprs(ir, "assert_owner");
  assert!(
    assert_owner_exprs.iter().any(|e| matches!(
      e,
      Expression::Call { function, .. } if function == "wit_guard_sk"
    )),
    "{contract}: assert_owner must invoke wit_guard_sk()"
  );
  assert!(
    assert_owner_exprs.iter().any(|e| matches!(
      e,
      Expression::Assert { cond, .. }
        if matches!(cond.as_ref(), Expression::Eq { left, .. }
          if matches!(left.as_ref(), Expression::Call { function, .. } if function == "persistentHash"))
    )),
    "{contract}: assert_owner must enforce persistentHash([wit_guard_sk()]) == owner_guard"
  );
}

fn assert_trust_registry_adts_and_enums(ir: &MoonIr) {
  assert!(matches!(
    ir.descriptors.get("issuer_status"),
    Some(TypeDescriptor::Enum { name, elements })
      if name == "issuer_status" && elements == &["inactive", "active", "deactivated"]
  ));
  assert!(matches!(
    ir.descriptors.get("credential_status"),
    Some(TypeDescriptor::Enum { name, elements })
      if name == "credential_status" && elements == &["active", "revoked", "suspended"]
  ));
  assert!(
    ir.ledger
      .iter()
      .any(|f| f.name == "issuer_count" && matches!(f.storage, Storage::Counter))
  );
  assert!(
    ir.ledger
      .iter()
      .any(|f| f.name == "revocation_count" && matches!(f.storage, Storage::Counter))
  );
  assert!(
    ir.ledger
      .iter()
      .any(|f| f.name == "owner_guard" && matches!(f.storage, Storage::Cell { .. }))
  );
  assert!(ir.ledger.iter().any(|f| {
    f.name == "paused"
      && matches!(
        f.storage,
        Storage::Cell {
          of: TypeDescriptor::Boolean
        }
      )
  }));
  assert!(ir.ledger.iter().any(|f| {
    f.name == "issuer_statuses"
      && matches!(&f.storage, Storage::Map { value: TypeDescriptor::Enum { name, .. }, .. } if name == "issuer_status")
  }));
  assert!(ir.ledger.iter().any(|f| {
    f.name == "credential_statuses"
      && matches!(&f.storage, Storage::Map { value: TypeDescriptor::Enum { name, .. }, .. } if name == "credential_status")
  }));
  assert!(
    ir.ledger
      .iter()
      .any(|f| f.name == "registered_issuers" && matches!(f.storage, Storage::Set { .. }))
  );
  assert!(
    ir.ledger
      .iter()
      .any(|f| f.name == "revoked_credentials" && matches!(f.storage, Storage::Set { .. }))
  );
  assert!(
    ir.ledger
      .iter()
      .any(|f| { f.name == "revoked_tree" && matches!(f.storage, Storage::HistoricMerkleTree { .. }) })
  );
}

fn assert_trust_registry_removes_and_queries(ir: &MoonIr) {
  // `reactivate` emits canonical 4-op `Map.remove` (`credential_reasons`) and `Set.remove` (`revoked_credentials`).
  let reactivate_exprs = circuit_exprs(ir, "reactivate");
  for (adt, field) in [("Map", "credential_reasons"), ("Set", "revoked_credentials")] {
    let found = reactivate_exprs.iter().find_map(|e| match e {
      Expression::AdtOp(inv) if inv.adt == adt && inv.operation == "remove" && inv.field.as_deref() == Some(field) => {
        Some(inv)
      },
      _ => None,
    });
    let Some(inv) = found else {
      panic!("missing {adt}.remove on `{field}` in reactivate");
    };
    assert_eq!(inv.op_class, "remove");
    assert_eq!(inv.vm_ops.len(), 4, "{adt}.remove must emit 4 Impact VM ops");
    assert_eq!(inv.vm_ops[0].op(), Some("idx"));
    assert_eq!(inv.vm_ops[1].op(), Some("push"));
    assert_eq!(inv.vm_ops[2].op(), Some("rem"));
    assert_eq!(inv.vm_ops[2].0.get("cached"), Some(&RuntimeValue::Bool(false)));
    assert_eq!(inv.vm_ops[3].op(), Some("ins"));
    assert_eq!(inv.vm_ops[3].0.get("cached"), Some(&RuntimeValue::Bool(true)));
  }

  // Multi-arg `zk.persistent-hash` and enum/bytes32 `!=` comparisons.
  let ikh_exprs = circuit_exprs(ir, "issuer_key_hash");
  assert!(ikh_exprs.iter().any(|e| matches!(
    e,
    Expression::Call { function, arguments, .. }
      if function == "persistentHash"
        && matches!(arguments.as_slice(), [Expression::Vector { items }] if items.len() == 2)
  )));
  let reg_exprs = circuit_exprs(ir, "register_issuer");
  assert!(reg_exprs.iter().any(|e| matches!(
    e,
    Expression::Neq { of_type: Some(TypeDescriptor::Enum { name, .. }), .. } if name == "issuer_status"
  )));
  assert!(reg_exprs.iter().any(|e| matches!(
    e,
    Expression::Neq {
      of_type: Some(TypeDescriptor::Bytes { length: 32 }),
      ..
    }
  )));

  // Witness-free cross-contract queries: `is_trusted_by_hash` and `is_revoked` invoke zero witnesses.
  let witness_names: BTreeSet<&str> = ir.witnesses.iter().map(|w| w.name.as_str()).collect();
  for q in ["is_trusted_by_hash", "is_revoked"] {
    let q_exprs = circuit_exprs(ir, q);
    assert!(
      !q_exprs.iter().any(|e| matches!(
        e,
        Expression::Call { function, .. } if witness_names.contains(function.as_str())
      )),
      "query circuit `{q}` must be witness-free"
    );
  }

  // `prove_revocation_inclusion` verifies Merkle inclusion against `revoked_tree`
  // using 6-byte `"mdn:lh"` leaf hashing + `degradeToTransient` + `HistoricMerkleTree.checkRoot`.
  let prove_exprs = circuit_exprs(ir, "prove_revocation_inclusion");
  assert!(prove_exprs.iter().any(|e| matches!(
    e,
    Expression::AdtOp(AdtOpInvocation { adt, operation, field: Some(f), .. })
      if adt == "HistoricMerkleTree" && operation == "root" && f == "revoked_tree"
  )));
  assert!(
    prove_exprs.iter().any(|e| matches!(
      e,
      Expression::AdtOp(AdtOpInvocation { adt, operation, field: Some(f), .. })
        if adt == "HistoricMerkleTree" && operation == "checkRoot" && f == "revoked_tree"
    )),
    "prove_revocation_inclusion must emit HistoricMerkleTree.checkRoot on revoked_tree"
  );
  assert!(
    prove_exprs.iter().any(|e| matches!(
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
    "prove_revocation_inclusion must hash leaf with 6-byte \"mdn:lh\" domain separator"
  );
  assert!(
    prove_exprs
      .iter()
      .any(|e| matches!(e, Expression::Call { function, .. } if function == "degradeToTransient")),
    "prove_revocation_inclusion must degrade persistent leaf hash to transient Field"
  );
}

#[test]
fn owlid_trust_registry_compiles_to_valid_moon_ir() {
  let (ir, _bytes) = compile_owlid_contract("trust-registry.pact", TRUST_REGISTRY_SRC, "trust_registry");

  assert!(!ir.circuits.iter().any(|c| c.name == "init"));
  assert_eq!(ir.constructor.arguments.len(), 1);
  assert_eq!(ir.constructor.arguments[0].name, "initial_owner");
  assert_eq!(
    ir.constructor.arguments[0].arg_type,
    TypeDescriptor::Bytes { length: 32 }
  );

  let expected_exported: BTreeSet<&str> = [
    "register_issuer",
    "deactivate_issuer",
    "reactivate_issuer",
    "is_trusted",
    "is_trusted_by_hash",
    "get_issuer_status",
    "get_issuer_key",
    "revoke",
    "suspend",
    "reactivate",
    "is_revoked",
    "get_status",
    "get_issuer",
    "prove_revocation_inclusion",
    "pause",
    "unpause",
    "transfer_ownership",
    "owner",
    "is_paused",
  ]
  .into_iter()
  .collect();
  let actual_exported: BTreeSet<&str> = ir.constructor.register_operations.iter().map(String::as_str).collect();
  assert_eq!(actual_exported, expected_exported);

  for helper in ["assert_owner", "assert_not_paused", "issuer_key_hash"] {
    let Some(c) = ir.circuits.iter().find(|c| c.name == helper) else {
      panic!("missing private helper `{helper}`");
    };
    assert!(!c.exported, "helper `{helper}` must not be exported");
    assert!(!c.proof, "helper `{helper}` must not be a standalone proof circuit");
  }

  assert_trust_registry_adts_and_enums(&ir);
  assert_trust_registry_removes_and_queries(&ir);
  assert_has_wit_guard_sk(&ir, "trust-registry");
}

fn vm_ops_have_patched_contract(vm_ops: &[VmInstr], contract_name: &str, circuit_count: usize) -> bool {
  vm_ops.iter().any(|instr| {
    instr
      .0
      .get("value")
      .and_then(|sv| sv.get("value"))
      .and_then(|v| v.get("type"))
      .is_some_and(|td| {
        td.get("type-name").and_then(RuntimeValue::as_str) == Some("Contract")
          && td.get("name").and_then(RuntimeValue::as_str) == Some(contract_name)
          && td.get("circuits").and_then(RuntimeValue::as_array).map(Vec::len) == Some(circuit_count)
      })
  })
}

fn assert_identity_registry_cross_contract_and_time(ir: &MoonIr) {
  let Some(tr_cell) = ir.ledger.iter().find(|f| f.name == "trust_registry_cell") else {
    panic!("missing trust_registry_cell ledger field");
  };
  assert!(
    matches!(
      &tr_cell.storage,
      Storage::Cell { of: TypeDescriptor::Contract { name, circuits } }
        if name == "trust_registry"
          && circuits.iter().any(|c| c.name == "is_trusted_by_hash" && c.result_type == TypeDescriptor::Boolean)
          && circuits.iter().any(|c| c.name == "is_revoked" && c.result_type == TypeDescriptor::Boolean)
    ),
    "trust_registry_cell must be Cell<Contract<trust_registry>> with patched circuits, got: {:?}",
    tr_cell.storage
  );

  assert!(
    ir.constructor.init_ops.iter().any(|op| matches!(
      op,
      Expression::AdtOp(inv)
        if inv.field.as_deref() == Some("trust_registry_cell")
          && vm_ops_have_patched_contract(&inv.vm_ops, "trust_registry", 2)
    )),
    "constructor init_op for trust_registry_cell must have patched Contract descriptor in vm_ops"
  );
  let mut ctor_exprs = Vec::new();
  collect_exprs_stmt(&ir.constructor.body, &mut ctor_exprs);
  assert!(
    ctor_exprs.iter().any(|e| matches!(
      e,
      Expression::AdtOp(inv)
        if inv.adt == "Cell"
          && inv.operation == "write"
          && inv.field.as_deref() == Some("trust_registry_cell")
          && vm_ops_have_patched_contract(&inv.vm_ops, "trust_registry", 2)
    )),
    "constructor body Cell.write for trust_registry_cell must have patched Contract descriptor in vm_ops"
  );

  for cname in ["register_identity", "update_commitment"] {
    let exprs = circuit_exprs(ir, cname);
    for callee in ["is_trusted_by_hash", "is_revoked"] {
      assert!(
        exprs.iter().any(|e| matches!(
          e,
          Expression::ContractCall {
            circuit,
            address_type: TypeDescriptor::Contract { name, circuits },
            arguments,
            ..
          } if circuit == callee && name == "trust_registry" && circuits.len() == 2 && arguments.len() == 1
        )),
        "{cname}: missing ContractCall to trust_registry::{callee}"
      );
    }
  }

  let expire_exprs = circuit_exprs(ir, "expire_if_past_deadline");
  assert!(
    expire_exprs.iter().any(|e| matches!(
      e,
      Expression::AdtOp(AdtOpInvocation { adt, operation, op_class, result_type, .. })
        if adt == "Kernel"
          && operation == "blockTimeGreaterThan"
          && op_class == "read"
          && *result_type == TypeDescriptor::Boolean
    )),
    "expire_if_past_deadline must emit Kernel.blockTimeGreaterThan"
  );
}

#[test]
fn owlid_identity_registry_compiles_to_valid_moon_ir() {
  let (ir, _bytes) = compile_owlid_contract("identity-registry.pact", IDENTITY_REGISTRY_SRC, "identity_registry");

  assert!(!ir.circuits.iter().any(|c| c.name == "init"));
  assert_eq!(ir.constructor.arguments.len(), 2);
  assert!(ir.constructor.arguments.iter().any(|a| {
    a.name == "initial_trust_registry"
      && matches!(&a.arg_type, TypeDescriptor::Contract { name, circuits } if name == "trust_registry" && circuits.len() == 2)
  }));
  assert!(
    ir.constructor
      .arguments
      .iter()
      .any(|a| a.name == "initial_owner" && a.arg_type == TypeDescriptor::Bytes { length: 32 })
  );

  let expected_exported: BTreeSet<&str> = [
    "register_identity",
    "update_commitment",
    "admin_update_commitment",
    "set_commitment_expiry",
    "expire_if_past_deadline",
    "expire_commitment",
    "is_commitment_registered",
    "get_commitment",
    "get_commitment_status",
    "get_commitment_issuer",
    "set_trust_registry",
    "pause",
    "unpause",
    "transfer_ownership",
    "owner",
    "is_paused",
  ]
  .into_iter()
  .collect();
  let actual_exported: BTreeSet<&str> = ir.constructor.register_operations.iter().map(String::as_str).collect();
  assert_eq!(actual_exported, expected_exported);

  assert!(matches!(
    ir.descriptors.get("commitment_status"),
    Some(TypeDescriptor::Enum { name, elements })
      if name == "commitment_status" && elements == &["inactive", "active", "expired"]
  ));

  assert_identity_registry_cross_contract_and_time(&ir);
  assert!(ir.witnesses.iter().any(|w| w.name == "register_identity_owner_sk"));
  assert!(ir.witnesses.iter().any(|w| w.name == "update_commitment_owner_sk"));
  assert_has_wit_guard_sk(&ir, "identity-registry");
}

fn assert_predicate_registry_circuits_and_proofs(ir: &MoonIr) {
  let anr_exprs = circuit_exprs(ir, "assert_not_revoked");
  assert!(
    anr_exprs.iter().any(|e| matches!(
      e,
      Expression::ContractCall {
        circuit,
        address_type: TypeDescriptor::Contract { name, .. },
        arguments,
        ..
      } if circuit == "is_revoked" && name == "trust_registry" && arguments.len() == 1
    )),
    "assert_not_revoked must emit ContractCall to trust_registry::is_revoked"
  );

  let Some(age_gte) = ir.circuits.iter().find(|c| c.name == "attest_age_gte") else {
    panic!("missing attest_age_gte");
  };
  assert_eq!(
    age_gte.arguments[1].arg_type,
    TypeDescriptor::Uint {
      maxval: IntLit::from_u128(u128::from(u16::MAX)),
      alignment_bytes: Some(2),
    }
  );
  let u32_ty = TypeDescriptor::Uint {
    maxval: IntLit::from_u128(u128::from(u32::MAX)),
    alignment_bytes: Some(4),
  };
  assert_eq!(age_gte.arguments[2].arg_type, u32_ty);

  let age_gte_exprs = circuit_exprs(ir, "attest_age_gte");
  assert!(age_gte_exprs.iter().any(|e| matches!(
    e,
    Expression::Binop { op, of_type: Some(ty), left, .. }
      if op == "*" && ty == &u32_ty && matches!(left.as_ref(), Expression::SafeCast { to, .. } if to == &u32_ty)
  )));
  assert!(age_gte_exprs.iter().any(|e| matches!(
    e,
    Expression::Binop { op, of_type: Some(ty), .. } if op == "-" && ty == &u32_ty
  )));

  let Some(kyc_gte) = ir.circuits.iter().find(|c| c.name == "attest_kyc_gte") else {
    panic!("missing attest_kyc_gte");
  };
  assert_eq!(
    kyc_gte.arguments[1].arg_type,
    TypeDescriptor::Uint {
      maxval: IntLit::from_u128(u128::from(u8::MAX)),
      alignment_bytes: Some(1),
    }
  );

  let uniq_exprs = circuit_exprs(ir, "attest_unique_personhood");
  assert!(uniq_exprs.iter().any(|e| matches!(
    e,
    Expression::AdtOp(AdtOpInvocation { adt, operation, field: Some(f), .. })
      if adt == "Set" && operation == "member" && f == "nullifiers"
  )));
  assert!(uniq_exprs.iter().any(|e| matches!(
    e,
    Expression::AdtOp(AdtOpInvocation { adt, operation, field: Some(f), .. })
      if adt == "Set" && operation == "insert" && f == "nullifiers"
  )));

  for cname in ["attest_nationality_in", "attest_residency_in"] {
    let exprs = circuit_exprs(ir, cname);
    let thash_count = exprs
      .iter()
      .filter(|e| matches!(e, Expression::Call { function, .. } if function == "transientHash"))
      .count();
    assert!(
      thash_count >= 64,
      "{cname}: expected two 32-level Merkle path verifications (>= 64 transientHash calls), got {thash_count}"
    );
  }
}

#[test]
fn owlid_predicate_registry_compiles_to_valid_moon_ir() {
  let (ir, _bytes) = compile_owlid_contract("predicate-registry.pact", PREDICATE_REGISTRY_SRC, "predicate_registry");

  assert!(!ir.circuits.iter().any(|c| c.name == "init"));
  assert_eq!(ir.constructor.arguments.len(), 2);

  let expected_exported: BTreeSet<&str> = [
    "attest_age_gte",
    "attest_age_range",
    "attest_email_verified",
    "attest_kyc_gte",
    "attest_nationality_in",
    "attest_unique_personhood",
    "attest_residency_in",
    "is_attested",
    "set_trust_registry",
    "pause",
    "unpause",
    "transfer_ownership",
    "owner",
    "is_paused",
  ]
  .into_iter()
  .collect();
  let actual_exported: BTreeSet<&str> = ir.constructor.register_operations.iter().map(String::as_str).collect();
  assert_eq!(actual_exported, expected_exported);

  assert!(
    ir.ledger
      .iter()
      .any(|f| f.name == "attestations" && matches!(f.storage, Storage::Set { .. }))
  );
  assert!(
    ir.ledger
      .iter()
      .any(|f| { f.name == "attest_tree" && matches!(f.storage, Storage::HistoricMerkleTree { .. }) })
  );
  assert!(
    ir.ledger
      .iter()
      .any(|f| f.name == "attest_count" && matches!(f.storage, Storage::Counter))
  );
  assert!(
    ir.ledger
      .iter()
      .any(|f| f.name == "nullifiers" && matches!(f.storage, Storage::Set { .. }))
  );
  assert_eq!(
    ir.privacy.as_ref().and_then(|p| p.field_roles.get("nullifiers")),
    Some(&FieldRole::Nullifier)
  );

  assert_predicate_registry_circuits_and_proofs(&ir);
  assert_has_wit_guard_sk(&ir, "predicate-registry");
}

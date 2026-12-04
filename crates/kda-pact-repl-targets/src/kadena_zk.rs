//! Kadena BN254 Groth16 zero-knowledge target runtime (`--target kadena-zk`
//! and `--target zk-circuit`).
//!
//! Lowers `@model [(zk)]` / `defcircuit` functions into deterministic BN254
//! `CircuitIr` + `R1csSystem`, enforces static privacy taint analysis (so
//! `(expect-taint-error ...)` passes), runs fast R1CS witness synthesis and
//! constraint checking (`ZkExecMode::Check`), and performs cached real BN254
//! Groth16 `setup` + `prove` + `verify_native` under `--prove` /
//! `(env-zk-mode 'prove)`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, RwLock};

use kda_pact_crypto::{decode_base16, encode_base16};
use kda_pact_ir::{Def, LowerOptions, Module};
use kda_pact_num::Integer;
use kda_pact_repl::{
  AuditPolicy, AuditSummary, CircuitStats, LoadAction, ReplTargetRuntime, TargetErrorKind, TargetRuntimeError,
  TargetRuntimeOptions, ZkExecMode,
};
use kda_pact_syntax::{Entry, ParseOptions, parse_with};
use kda_pact_target::emit_kadena::parsed_uses_extended_syntax;
use kda_pact_target::{
  DIAG_ZK_TAINT_LEAK, DiagnosticSeverity, ModuleMeta, TargetId, TargetProfile, analyze_taint, kadena_zk_profile,
  parse_module_meta, validate_module_for_target, zk_circuit_profile,
};
use kda_pact_value::{Field, FullyQualifiedName, ModuleName, Object, PactValue, PrimType, Type};
use kda_pact_verify::ff_audit::{AuditError, AuditOutcome};
use kda_pact_vm::Machine;
use kda_pact_zk_ir::{
  CircuitIr, FieldKind, R1csSystem, ZkIrError, check_r1cs_satisfied, export_r1cs, lower_zk_module,
  synthesize_r1cs_witness,
};
use kda_pact_zk_kadena::{
  DeterministicTestRng, Groth16Keys, audit_circuit, audit_witness_uniqueness, prove, setup, verify_native,
};

use crate::SharedTargetCache;
use crate::lower_util::{int_from_u64, int_from_usize, lower_pact_file};

struct CompiledZkCircuit {
  circuit: CircuitIr,
  r1cs: R1csSystem,
  circuit_hash: String,
  return_is_bool: bool,
}

struct ZkLoadedModule {
  ir: Arc<Module>,
  meta: ModuleMeta,
  circuits: BTreeMap<String, CompiledZkCircuit>,
}

#[derive(Clone)]
struct ZkSnapshot {
  witnesses: BTreeMap<String, PactValue>,
  zk_mode: ZkExecMode,
  loaded_modules: Vec<ModuleName>,
}

/// Kadena BN254 Groth16 ZK REPL target runtime.
pub struct KadenaZkRuntime {
  target: TargetId,
  options: TargetRuntimeOptions,
  zk_mode: ZkExecMode,
  cache: Arc<RwLock<SharedTargetCache>>,
  modules: BTreeMap<ModuleName, ZkLoadedModule>,
  witnesses: BTreeMap<String, PactValue>,
  tx_snapshots: Vec<ZkSnapshot>,
  snapshots: RefCell<(u64, BTreeMap<u64, ZkSnapshot>)>,
}

impl KadenaZkRuntime {
  /// Creates a new Kadena ZK runtime backed by `cache`.
  #[must_use]
  pub fn new(options: TargetRuntimeOptions, cache: Arc<RwLock<SharedTargetCache>>) -> Self {
    let zk_mode = if options.zk_prove {
      ZkExecMode::Prove
    } else {
      ZkExecMode::Check
    };
    Self {
      target: options.target.clone(),
      options,
      zk_mode,
      cache,
      modules: BTreeMap::new(),
      witnesses: BTreeMap::new(),
      tx_snapshots: Vec::new(),
      snapshots: RefCell::new((1, BTreeMap::new())),
    }
  }

  fn profile(&self) -> TargetProfile {
    if self.target.as_str() == TargetId::ZK_CIRCUIT {
      zk_circuit_profile()
    } else {
      kadena_zk_profile()
    }
  }

  fn capture_snapshot(&self) -> ZkSnapshot {
    ZkSnapshot {
      witnesses: self.witnesses.clone(),
      zk_mode: self.zk_mode,
      loaded_modules: self.modules.keys().cloned().collect(),
    }
  }

  fn restore_snapshot(&mut self, snap: ZkSnapshot) {
    self.witnesses = snap.witnesses;
    self.zk_mode = snap.zk_mode;
    self.modules.retain(|k, _| snap.loaded_modules.contains(k));
  }

  fn get_or_setup_keys(&self, compiled: &CompiledZkCircuit) -> Result<Arc<Groth16Keys>, TargetRuntimeError> {
    let seed_label = self
      .options
      .setup_seed
      .clone()
      .unwrap_or_else(|| "kda-pact-repl-deterministic-setup".to_owned());
    let key = (compiled.circuit_hash.clone(), seed_label.clone());
    if let Ok(guard) = self.cache.read()
      && let Some(existing) = guard.groth16_keys.get(&key)
    {
      return Ok(Arc::clone(existing));
    }
    let label = format!("{seed_label}:{}", compiled.circuit_hash);
    let mut rng = DeterministicTestRng::from_label(label.as_bytes());
    let keys = setup(&compiled.r1cs, &mut rng)
      .map_err(|err| TargetRuntimeError::new(TargetErrorKind::Execution, format!("Groth16 setup failed: {err}")))?;
    let keys = Arc::new(keys);
    if let Ok(mut guard) = self.cache.write() {
      guard.groth16_keys.insert(key, Arc::clone(&keys));
    }
    Ok(keys)
  }

  fn resolve_witness_integer(&self, name: &str) -> Result<Option<Integer>, TargetRuntimeError> {
    if let Some(val) = self.witnesses.get(name) {
      return pact_value_to_field_int(val, name).map(Some);
    }
    let norm = normalize_key(name);
    for (k, v) in &self.witnesses {
      if normalize_key(k) == norm {
        return pact_value_to_field_int(v, name).map(Some);
      }
    }
    Ok(None)
  }

  fn prove_and_verify_groth16(
    &self,
    fqn: &FullyQualifiedName,
    compiled: &CompiledZkCircuit,
    r1cs: &R1csSystem,
    witness: &[Integer],
  ) -> Result<(), TargetRuntimeError> {
    let keys = self.get_or_setup_keys(compiled)?;
    let prove_label = format!("prove:{}:{}", compiled.circuit_hash, witness.len());
    let mut prove_rng = DeterministicTestRng::from_label(prove_label.as_bytes());
    let bundle = prove(r1cs, witness, &keys.pk, &mut prove_rng).map_err(|err| {
      TargetRuntimeError::new(
        TargetErrorKind::ConstraintFailed,
        format!("Groth16 prove failed for `{}.{}`: {err}", fqn.module, fqn.name),
      )
    })?;
    let modulus = FieldKind::Bn254Fr.modulus();
    let pub_ints: Vec<Integer> = r1cs
      .public_wires
      .iter()
      .map(|w| {
        witness
          .get(w.index())
          .and_then(|v| v.mod_floor(&modulus))
          .unwrap_or(Integer::ZERO)
      })
      .collect();
    match verify_native(&keys.vk, &bundle.proof, &pub_ints) {
      Ok(true) => Ok(()),
      Ok(false) => Err(TargetRuntimeError::new(
        TargetErrorKind::ConstraintFailed,
        format!(
          "Groth16 proof verification returned false for `{}.{}`",
          fqn.module, fqn.name
        ),
      )),
      Err(err) => Err(TargetRuntimeError::new(
        TargetErrorKind::ConstraintFailed,
        format!("Groth16 verification error for `{}.{}`: {err}", fqn.module, fqn.name),
      )),
    }
  }
}

impl ReplTargetRuntime for KadenaZkRuntime {
  fn target_id(&self) -> &TargetId {
    &self.target
  }

  fn parse_options(&self) -> ParseOptions {
    ParseOptions::extended()
  }

  fn lower_options(&self) -> LowerOptions {
    LowerOptions::extended()
  }

  fn on_load_pact(&mut self, m: &mut Machine, path: &str, source: &str) -> Result<LoadAction, TargetRuntimeError> {
    let parsed = parse_with(source, Entry::Program, ParseOptions::extended());
    let lowered = lower_pact_file(m, path, source, &parsed, LowerOptions::extended(), &BTreeMap::new())?;
    if lowered.modules.is_empty() {
      return Ok(LoadAction::Standard);
    }

    let profile = self.profile();
    let uses_ext = parsed_uses_extended_syntax(source, &parsed);
    let mut needs_proxy = uses_ext;

    for module in &lowered.modules {
      let (meta, meta_diags) = parse_module_meta(module);
      if let Some(err) = meta_diags.iter().find(|d| d.severity == DiagnosticSeverity::Error) {
        return Err(TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("[{}] {}", err.code, err.message),
        ));
      }

      let val_diags = validate_module_for_target(module, &meta, &profile);
      let val_errors: Vec<String> = val_diags
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .map(|d| format!("[{}] {}", d.code, d.message))
        .collect();
      if !val_errors.is_empty() {
        return Err(TargetRuntimeError::new(
          TargetErrorKind::Execution,
          val_errors.join("; "),
        ));
      }

      let taint_diags = analyze_taint(module, &meta, &profile);
      let taint_errors: Vec<String> = taint_diags
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error || d.code == DIAG_ZK_TAINT_LEAK)
        .map(|d| format!("[{}] {}", d.code, d.message))
        .collect();
      if !taint_errors.is_empty() {
        return Err(TargetRuntimeError::new(
          TargetErrorKind::TaintLeak,
          taint_errors.join("; "),
        ));
      }

      let lowered_circuits = lower_zk_module(module, &meta, FieldKind::Bn254Fr).map_err(|diags| {
        let msg = diags
          .iter()
          .map(|d| format!("[{}] {}", d.code, d.message))
          .collect::<Vec<_>>()
          .join("; ");
        TargetRuntimeError::new(TargetErrorKind::Execution, msg)
      })?;

      let mut compiled_map = BTreeMap::new();
      for (fn_name, circuit) in lowered_circuits {
        let r1cs = export_r1cs(&circuit).map_err(|err| {
          TargetRuntimeError::new(
            TargetErrorKind::Execution,
            format!("R1CS export failed for `{}.{fn_name}`: {err}", module.name),
          )
        })?;
        let circuit_hash = encode_base16(&circuit.circuit_hash());
        let return_is_bool = module_fn_returns_bool(module, &fn_name);
        if module.extended.circuits.contains_key(fn_name.as_str()) {
          needs_proxy = true;
        }
        compiled_map.insert(
          fn_name,
          CompiledZkCircuit {
            circuit,
            r1cs,
            circuit_hash,
            return_is_bool,
          },
        );
      }

      self.modules.insert(
        module.name.clone(),
        ZkLoadedModule {
          ir: Arc::clone(module),
          meta,
          circuits: compiled_map,
        },
      );
    }

    if needs_proxy {
      let proxy = build_zk_proxy_source(&lowered.modules, &self.modules);
      let msg = format!(
        "Loaded {} ZK module(s) for target `{}`",
        lowered.modules.len(),
        self.target
      );
      Ok(LoadAction::Handled {
        proxy_source: Some(proxy),
        message: msg,
      })
    } else {
      Ok(LoadAction::Standard)
    }
  }

  fn invoke_module_fn(
    &mut self,
    _m: &mut Machine,
    fqn: &FullyQualifiedName,
    args: &[PactValue],
  ) -> Option<Result<PactValue, TargetRuntimeError>> {
    let loaded = self.modules.get(&fqn.module)?;
    let compiled = loaded.circuits.get(fqn.name.as_ref())?;

    if args.len() != compiled.circuit.public_inputs.len() {
      return Some(Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!(
          "`{}.{}` expects {} public argument(s), got {}",
          fqn.module,
          fqn.name,
          compiled.circuit.public_inputs.len(),
          args.len()
        ),
      )));
    }

    let mut pub_vals = BTreeMap::new();
    for (inp, arg) in compiled.circuit.public_inputs.iter().zip(args.iter()) {
      match pact_value_to_field_int(arg, &inp.name) {
        Ok(v) => {
          pub_vals.insert(inp.name.clone(), v);
        },
        Err(err) => return Some(Err(err)),
      }
    }

    let mut priv_vals = BTreeMap::new();
    for wit in &compiled.circuit.witnesses {
      match self.resolve_witness_integer(&wit.name) {
        Ok(Some(v)) => {
          priv_vals.insert(wit.name.clone(), v);
        },
        Ok(None) => {
          return Some(Err(TargetRuntimeError::new(
            TargetErrorKind::Execution,
            format!(
              "missing witness `{}` for `{}.{}`; supply it with (env-witness {{ \"{}\": ... }})",
              wit.name, fqn.module, fqn.name, wit.name
            ),
          )));
        },
        Err(err) => return Some(Err(err)),
      }
    }

    let (r1cs, witness) = match synthesize_r1cs_witness(&compiled.circuit, &pub_vals, &priv_vals) {
      Ok(pair) => pair,
      Err(err) => return Some(Err(map_zk_ir_error(fqn, &err))),
    };

    if let Err(err) = check_r1cs_satisfied(&r1cs, &witness) {
      return Some(Err(map_zk_ir_error(fqn, &err)));
    }

    if self.zk_mode != ZkExecMode::Check
      && let Err(err) = self.prove_and_verify_groth16(fqn, compiled, &r1cs, &witness)
    {
      return Some(Err(err));
    }

    let out_val = match compiled.circuit.outputs.as_slice() {
      [] => PactValue::Bool(true),
      [single] => {
        let raw = witness.get(single.index()).cloned().unwrap_or(Integer::ZERO);
        if compiled.return_is_bool {
          PactValue::Bool(!raw.is_zero())
        } else {
          PactValue::Integer(raw)
        }
      },
      many => PactValue::List(
        many
          .iter()
          .map(|w| PactValue::Integer(witness.get(w.index()).cloned().unwrap_or(Integer::ZERO)))
          .collect(),
      ),
    };

    Some(Ok(out_val))
  }

  fn set_witnesses(&mut self, values: &BTreeMap<String, PactValue>) -> Result<(), TargetRuntimeError> {
    for (k, v) in values {
      self.witnesses.insert(k.clone(), v.clone());
    }
    Ok(())
  }

  fn clear_witnesses(&mut self) {
    self.witnesses.clear();
  }

  fn set_zk_mode(&mut self, mode: ZkExecMode) -> Result<(), TargetRuntimeError> {
    self.zk_mode = mode;
    self.options.zk_prove = mode != ZkExecMode::Check;
    Ok(())
  }

  fn set_privacy_audit(&mut self, policy: AuditPolicy) -> Result<(), TargetRuntimeError> {
    self.options.privacy_audit = policy;
    Ok(())
  }

  fn begin_tx(&mut self) {
    self.tx_snapshots.push(self.capture_snapshot());
  }

  fn commit_tx(&mut self) {
    let _ = self.tx_snapshots.pop();
  }

  fn rollback_tx(&mut self) {
    if let Some(snap) = self.tx_snapshots.pop() {
      self.restore_snapshot(snap);
    }
  }

  fn snapshot(&self) -> u64 {
    let snap = self.capture_snapshot();
    let mut store = self.snapshots.borrow_mut();
    let id = store.0;
    store.0 = id.saturating_add(1);
    store.1.insert(id, snap);
    id
  }

  fn revert_to(&mut self, snap: u64) {
    let entry = self.snapshots.borrow_mut().1.remove(&snap);
    if let Some(saved) = entry {
      self.restore_snapshot(saved);
    }
  }

  fn reset(&mut self) {
    self.modules.clear();
    self.witnesses.clear();
    self.tx_snapshots.clear();
    self.snapshots.borrow_mut().1.clear();
  }

  fn audit_module(&self, module: &ModuleName, fn_name: Option<&str>) -> Result<AuditSummary, TargetRuntimeError> {
    let Some(loaded) = self.modules.get(module) else {
      return Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!("ZK module `{module}` is not loaded"),
      ));
    };

    let profile = self.profile();
    let mut findings: Vec<String> = analyze_taint(&loaded.ir, &loaded.meta, &profile)
      .into_iter()
      .map(|d| format!("[{}] {}", d.code, d.message))
      .collect();

    let mut circuit_reports = BTreeMap::new();
    for (name, compiled) in &loaded.circuits {
      if fn_name.is_some_and(|want| want != name) {
        continue;
      }
      let outcome = match audit_circuit(&compiled.circuit, None) {
        Err(AuditError::TrivialConstantOutputs) if !compiled.circuit.witnesses.is_empty() => {
          audit_witness_uniqueness(&compiled.circuit, None)
        },
        other => other,
      };
      match outcome {
        Ok(AuditOutcome::Unique) => {
          circuit_reports.insert(Field(name.as_str().into()), PactValue::String("unique".into()));
        },
        Ok(AuditOutcome::Underconstrained { .. }) => {
          findings.push(format!(
            "[ZK-UNDERCONSTRAINED] circuit `{module}.{name}` is underconstrained"
          ));
          circuit_reports.insert(
            Field(name.as_str().into()),
            PactValue::String("underconstrained".into()),
          );
        },
        Ok(AuditOutcome::Unknown(reason)) => {
          circuit_reports.insert(
            Field(name.as_str().into()),
            PactValue::String(format!("unknown: {reason}").into()),
          );
        },
        Err(AuditError::Solver(msg)) => {
          circuit_reports.insert(
            Field(name.as_str().into()),
            PactValue::String(format!("skipped (solver unavailable: {msg})").into()),
          );
        },
        Err(err) => {
          findings.push(format!("[ZK-AUDIT] circuit `{module}.{name}` audit error: {err}"));
          circuit_reports.insert(
            Field(name.as_str().into()),
            PactValue::String(format!("error: {err}").into()),
          );
        },
      }
    }

    let clean = findings.is_empty();
    let raw = PactValue::Object(Arc::new(Object::from_fields([
      (Field("target".into()), PactValue::String(self.target.as_str().into())),
      (Field("module".into()), PactValue::String(module.to_string().into())),
      (Field("clean".into()), PactValue::Bool(clean)),
      (
        Field("findings".into()),
        PactValue::List(findings.iter().cloned().map(|s| PactValue::String(s.into())).collect()),
      ),
      (
        Field("circuits".into()),
        PactValue::Object(Arc::new(Object::from_fields(circuit_reports))),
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
    let Some(loaded) = self.modules.get(module) else {
      return Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!("ZK module `{module}` is not loaded"),
      ));
    };
    let Some(compiled) = loaded.circuits.get(fn_name) else {
      return Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!("circuit `{module}.{fn_name}` not found"),
      ));
    };

    let constraints = compiled.r1cs.constraints.len() as u64;
    let raw = PactValue::Object(Arc::new(Object::from_fields([
      (Field("target".into()), PactValue::String(self.target.as_str().into())),
      (Field("module".into()), PactValue::String(module.to_string().into())),
      (Field("circuit".into()), PactValue::String(fn_name.into())),
      (
        Field("field".into()),
        PactValue::String(compiled.circuit.field.as_str().into()),
      ),
      (
        Field("constraints".into()),
        PactValue::Integer(int_from_u64(constraints)),
      ),
      (
        Field("variables".into()),
        PactValue::Integer(int_from_usize(compiled.r1cs.num_variables)),
      ),
      (
        Field("public-inputs".into()),
        PactValue::Integer(int_from_usize(compiled.circuit.public_inputs.len())),
      ),
      (
        Field("witnesses".into()),
        PactValue::Integer(int_from_usize(compiled.circuit.witnesses.len())),
      ),
      (
        Field("gates".into()),
        PactValue::Integer(int_from_usize(compiled.circuit.gates.len())),
      ),
      (
        Field("circuit-hash".into()),
        PactValue::String(compiled.circuit_hash.as_str().into()),
      ),
    ])));

    Ok(CircuitStats {
      target: self.target.to_string(),
      module: module.to_string(),
      circuit: fn_name.to_owned(),
      constraint_or_instr_count: constraints,
      raw,
    })
  }
}

fn normalize_key(name: &str) -> String {
  name.replace('-', "_")
}

fn module_fn_returns_bool(module: &Module, fn_name: &str) -> bool {
  module.defs.iter().any(|d| match d {
    Def::Defun(f) if f.spec.name.as_ref() == fn_name => {
      matches!(f.spec.ty, Some(Type::Prim(PrimType::Bool)))
    },
    _ => false,
  })
}

fn pact_value_to_field_int(val: &PactValue, field_name: &str) -> Result<Integer, TargetRuntimeError> {
  match val {
    PactValue::Integer(i) => Ok(i.clone()),
    PactValue::Bool(b) => Ok(if *b { Integer::ONE } else { Integer::ZERO }),
    PactValue::String(s) => {
      let trimmed = s.trim();
      if let Some(hex_str) = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X")) {
        let bytes = decode_base16(hex_str.as_bytes()).map_err(|err| {
          TargetRuntimeError::new(
            TargetErrorKind::Execution,
            format!("invalid hex field value for `{field_name}`: {err}"),
          )
        })?;
        let mut acc = Integer::ZERO;
        let base = int_from_u64(256);
        for b in bytes {
          acc = &(&acc * &base) + &int_from_u64(u64::from(b));
        }
        return Ok(acc);
      }
      Integer::parse(trimmed).ok_or_else(|| {
        TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("expected integer or hex string for ZK input `{field_name}`, got `{s}`"),
        )
      })
    },
    other => Err(TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("expected integer/bool for ZK input `{field_name}`, got `{other}`"),
    )),
  }
}

fn map_zk_ir_error(fqn: &FullyQualifiedName, err: &ZkIrError) -> TargetRuntimeError {
  let kind = match err {
    ZkIrError::AssertionFailed { .. }
    | ZkIrError::RangeCheckFailed { .. }
    | ZkIrError::DivisionByZero { .. }
    | ZkIrError::R1csConstraintUnsatisfied { .. } => TargetErrorKind::ConstraintFailed,
    _ => TargetErrorKind::Execution,
  };
  TargetRuntimeError::new(kind, format!("{}.{}: {err}", fqn.module, fqn.name))
}

fn build_zk_proxy_source(modules: &[Arc<Module>], loaded: &BTreeMap<ModuleName, ZkLoadedModule>) -> String {
  let mut out = String::new();
  for module in modules {
    if let Some(ns) = &module.name.namespace {
      let _ = writeln!(out, "(namespace \"{}\")", ns.0);
    }
    let _ = writeln!(out, "(module {} __ZK_PROXY_GOV", module.name.name);
    out.push_str("  (defcap __ZK_PROXY_GOV () true)\n");
    for (enum_name, variants) in &module.extended.enums {
      for v in variants {
        let _ = writeln!(out, "  (defconst {enum_name}_{v}:string \"{v}\")");
      }
    }
    if let Some(info) = loaded.get(&module.name) {
      for (fn_name, compiled) in &info.circuits {
        let params: Vec<String> = compiled
          .circuit
          .public_inputs
          .iter()
          .enumerate()
          .map(|(i, _)| format!("__arg_{i}"))
          .collect();
        let _ = writeln!(
          out,
          "  (defun {fn_name} ({}) (enforce false \"intercepted by kadena-zk runtime\"))",
          params.join(" ")
        );
      }
    }
    out.push_str(")\n");
  }
  out
}

//! Midnight Network target runtime (`--target midnight`), powered directly by
//! [`moonproof_simulator::SimWorld`].
//!
//! Compiles extended Pact 5 modules directly into Moonproof IR v3 (`MoonIr`),
//! executes real multi-contract call trees on `MoonVM` with atomic snapshots and
//! rollbacks, runs live Ledger 9 ZKIR v3.2 transcript verification
//! (`IrSource::check`) when `--verify-zkir` / `(env-zk-verify true)` is enabled,
//! and enforces `MP001`–`MP005` privacy auditing.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::{Arc, RwLock};

use kda_pact_crypto::{blake2b_256, decode_base16, encode_base16};
use kda_pact_ir::{Def, Interface, LowerOptions, Module, ModuleData};
use kda_pact_repl::{
  AuditPolicy, AuditSummary, CircuitStats, LoadAction, ReplTargetRuntime, TargetErrorKind, TargetRuntimeError,
  TargetRuntimeOptions,
};
use kda_pact_syntax::{Entry, ParseOptions, parse_with};
use kda_pact_target::{
  DIAG_ZK_TAINT_LEAK, DiagnosticSeverity, ModuleMeta, TargetId, analyze_taint, midnight_profile, parse_module_meta,
  validate_module_for_target,
};
use kda_pact_target_midnight::lower::lower_to_moon_ir_with_interfaces;
use kda_pact_target_midnight::sanitize_ident;
use kda_pact_value::{Field, FullyQualifiedName, Guard, ModuleName, Object, PactValue};
use kda_pact_vm::{ChainData, Machine};
use moonproof_contracts::types::CoinPublicKey;
use moonproof_ledger::base_crypto::hash::{HashOutput, PersistentHashWriter};
use moonproof_ledger::base_crypto::repr::BinaryHashRepr;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_runtime::contract_address_to_hex;
use moonproof_runtime_ir::ir::{Argument, Storage, TypeDescriptor};
use moonproof_runtime_ir::{MoonIr, RuntimeValue, to_cbor_vec};
use moonproof_simulator::{
  DynamicWitnesses, LedgerValue, Severity, SimWorld, WorldSnapshot, ZkirVerifier, audit_contract,
};

use crate::SharedTargetCache;
use crate::lower_util::{int_from_i128, int_from_u64, int_from_usize, lower_pact_file};

struct MidnightLoadedModule {
  sanitized_name: String,
  ir: Arc<MoonIr>,
  ir_hash: [u8; 32],
  fn_to_circuit: BTreeMap<String, String>,
  constructor_name: Option<String>,
  explicit_init_arg_count: usize,
  address: Option<ContractAddress>,
  zkir_stats_cache: BTreeMap<String, (usize, u32)>,
}

#[derive(Clone)]
struct MidnightSnapshot {
  world: WorldSnapshot,
  deployed_addrs: BTreeMap<ModuleName, Option<ContractAddress>>,
  addr_to_module: BTreeMap<ContractAddress, ModuleName>,
  witnesses: BTreeMap<String, PactValue>,
  env_data: PactValue,
  init_data: Option<PactValue>,
}

/// Midnight Network REPL target runtime backed by [`SimWorld`].
pub struct MidnightRuntime {
  target: TargetId,
  options: TargetRuntimeOptions,
  cache: Arc<RwLock<SharedTargetCache>>,
  world: SimWorld,
  loaded_interfaces: BTreeMap<ModuleName, Arc<Interface>>,
  modules: BTreeMap<ModuleName, MidnightLoadedModule>,
  addr_to_module: BTreeMap<ContractAddress, ModuleName>,
  witnesses: BTreeMap<String, PactValue>,
  env_data: PactValue,
  init_data: Option<PactValue>,
  tx_snapshots: Vec<MidnightSnapshot>,
  snapshots: RefCell<(u64, BTreeMap<u64, MidnightSnapshot>)>,
}

impl MidnightRuntime {
  /// Creates a new Midnight runtime configured with `options` and shared `cache`.
  #[must_use]
  pub fn new(options: TargetRuntimeOptions, cache: Arc<RwLock<SharedTargetCache>>) -> Self {
    let world = SimWorld::new().with_zkir_check(options.verify_zkir);
    Self {
      target: TargetId::midnight(),
      options,
      cache,
      world,
      loaded_interfaces: BTreeMap::new(),
      modules: BTreeMap::new(),
      addr_to_module: BTreeMap::new(),
      witnesses: BTreeMap::new(),
      env_data: PactValue::Object(Arc::new(Object::default())),
      init_data: None,
      tx_snapshots: Vec::new(),
      snapshots: RefCell::new((1, BTreeMap::new())),
    }
  }

  fn capture_snapshot(&self) -> MidnightSnapshot {
    let deployed_addrs = self
      .modules
      .iter()
      .map(|(name, info)| (name.clone(), info.address))
      .collect();
    MidnightSnapshot {
      world: self.world.snapshot(),
      deployed_addrs,
      addr_to_module: self.addr_to_module.clone(),
      witnesses: self.witnesses.clone(),
      env_data: self.env_data.clone(),
      init_data: self.init_data.clone(),
    }
  }

  fn restore_snapshot(&mut self, snap: MidnightSnapshot) {
    self.world.revert_to(snap.world);
    for (name, addr) in snap.deployed_addrs {
      if let Some(info) = self.modules.get_mut(&name) {
        info.address = addr;
      }
    }
    self.addr_to_module = snap.addr_to_module;
    self.witnesses = snap.witnesses;
    self.env_data = snap.env_data;
    self.init_data = snap.init_data;
  }

  fn compile_or_cached_ir(
    &self,
    source: &str,
    module: &Module,
    meta: &ModuleMeta,
    ifaces: &[&Interface],
  ) -> Result<Arc<MoonIr>, TargetRuntimeError> {
    let mut key_payload = Vec::with_capacity(source.len().saturating_add(128));
    key_payload.extend_from_slice(b"moon-ir-v3:");
    key_payload.extend_from_slice(module.name.to_string().as_bytes());
    key_payload.push(0);
    key_payload.extend_from_slice(source.as_bytes());
    for iface in ifaces {
      key_payload.push(0);
      key_payload.extend_from_slice(iface.name.to_string().as_bytes());
      key_payload.extend_from_slice(&iface.hash.0.0);
    }
    let cache_key = blake2b_256(&key_payload);

    if let Ok(guard) = self.cache.read()
      && let Some(cached) = guard.moon_ir.get(&cache_key)
    {
      return Ok(Arc::clone(cached));
    }

    let ir = lower_to_moon_ir_with_interfaces(module, meta, ifaces).map_err(|diags| {
      let msg = diags
        .iter()
        .map(|d| format!("[{}] {}", d.code, d.message))
        .collect::<Vec<_>>()
        .join("; ");
      TargetRuntimeError::new(TargetErrorKind::Execution, msg)
    })?;
    let ir = Arc::new(ir);
    if let Ok(mut guard) = self.cache.write() {
      guard.moon_ir.insert(cache_key, Arc::clone(&ir));
    }
    Ok(ir)
  }

  fn get_or_compile_zkir_verifier(
    &self,
    loaded: &MidnightLoadedModule,
  ) -> Result<Arc<ZkirVerifier>, TargetRuntimeError> {
    if let Ok(guard) = self.cache.read()
      && let Some(v) = guard.zkir_verifiers.get(&loaded.ir_hash)
    {
      return Ok(Arc::clone(v));
    }
    let compiled = ZkirVerifier::compile(&loaded.ir).map_err(|err| {
      TargetRuntimeError::new(
        TargetErrorKind::ZkirVerifyFailed,
        format!("ZKIR v3.2 compilation failed for `{}`: {err}", loaded.sanitized_name),
      )
    })?;
    let compiled = Arc::new(compiled);
    if let Ok(mut guard) = self.cache.write() {
      guard.zkir_verifiers.insert(loaded.ir_hash, Arc::clone(&compiled));
    }
    Ok(compiled)
  }

  fn populate_witnesses(&self, ir: &MoonIr, target: &DynamicWitnesses) -> Result<(), TargetRuntimeError> {
    if self.witnesses.is_empty() {
      return Ok(());
    }
    let circuit_prefixes: Vec<String> = ir
      .circuits
      .iter()
      .filter(|c| c.exported)
      .map(|c| format!("{}_", c.name))
      .collect();

    for wit in &ir.witnesses {
      let matched = self.find_witness_value(&wit.name, &circuit_prefixes);
      if let Some(pv) = matched {
        let rv = pact_to_runtime(pv, &wit.result_type, &self.modules)?;
        target.set_const(&wit.name, rv);
      }
    }
    Ok(())
  }

  fn find_witness_value<'a>(&'a self, ir_name: &str, circuit_prefixes: &[String]) -> Option<&'a PactValue> {
    if let Some(v) = self.witnesses.get(ir_name) {
      return Some(v);
    }
    let norm_ir = normalize_ident(ir_name);
    for (k, v) in &self.witnesses {
      if normalize_ident(k) == norm_ir {
        return Some(v);
      }
    }
    for prefix in circuit_prefixes {
      if let Some(suffix) = ir_name.strip_prefix(prefix.as_str()) {
        let norm_suffix = normalize_ident(suffix);
        for (k, v) in &self.witnesses {
          if normalize_ident(k) == norm_suffix {
            return Some(v);
          }
        }
      }
    }
    None
  }

  fn sync_all_deployed_witnesses(&self) -> Result<(), TargetRuntimeError> {
    for loaded in self.modules.values() {
      if let Some(addr) = loaded.address {
        let handle = self
          .world
          .witnesses(&addr)
          .map_err(|err| TargetRuntimeError::new(TargetErrorKind::Execution, err.to_string()))?;
        self.populate_witnesses(&loaded.ir, handle)?;
      }
    }
    Ok(())
  }

  fn lookup_env_init_arg(&self, arg_name: &str) -> Option<&PactValue> {
    let sources = [self.init_data.as_ref(), Some(&self.env_data)];
    let kebab = arg_name.replace('_', "-");
    let snake = arg_name.replace('-', "_");
    for src in sources.into_iter().flatten() {
      if let PactValue::Object(obj) = src {
        if let Some(v) = obj.get(arg_name) {
          return Some(v);
        }
        if let Some(v) = obj.get(&kebab) {
          return Some(v);
        }
        if let Some(v) = obj.get(&snake) {
          return Some(v);
        }
      }
    }
    None
  }

  fn resolve_constructor_args(
    &self,
    ctor_args: &[Argument],
    explicit: &[PactValue],
    require_all_from_env: bool,
  ) -> Result<Option<RuntimeValue>, TargetRuntimeError> {
    if ctor_args.is_empty() {
      if !explicit.is_empty() {
        return Err(TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("constructor expects 0 arguments, got {}", explicit.len()),
        ));
      }
      return Ok(Some(RuntimeValue::Array(Vec::new())));
    }

    if explicit.len() > ctor_args.len() {
      return Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!(
          "constructor expects at most {} argument(s), got {}",
          ctor_args.len(),
          explicit.len()
        ),
      ));
    }

    let mut converted = Vec::with_capacity(ctor_args.len());
    for (idx, arg_def) in ctor_args.iter().enumerate() {
      let pv = if let Some(val) = explicit.get(idx) {
        val
      } else if let Some(env_val) = self.lookup_env_init_arg(&arg_def.name) {
        env_val
      } else if require_all_from_env {
        return Ok(None);
      } else {
        return Err(TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!(
            "missing constructor argument `{}` (supply explicitly or via env-data / env-init)",
            arg_def.name
          ),
        ));
      };
      converted.push(pact_to_runtime(pv, &arg_def.arg_type, &self.modules)?);
    }

    Ok(Some(pack_runtime_args(converted)))
  }

  fn deploy_loaded_module(
    &mut self,
    module_name: &ModuleName,
    explicit_args: &[PactValue],
  ) -> Result<PactValue, TargetRuntimeError> {
    let (sanitized_name, ir, ctor_val) = {
      let Some(loaded) = self.modules.get(module_name) else {
        return Err(TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("Midnight module `{module_name}` is not loaded"),
        ));
      };
      let Some(rv) = self.resolve_constructor_args(&loaded.ir.constructor.arguments, explicit_args, false)? else {
        return Err(TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("missing constructor arguments for `{module_name}`"),
        ));
      };
      (loaded.sanitized_name.clone(), Arc::clone(&loaded.ir), rv)
    };

    let witnesses = DynamicWitnesses::new();
    self.populate_witnesses(&ir, &witnesses)?;

    let addr = self
      .world
      .deploy_with_witnesses(sanitized_name, ir, ctor_val, witnesses)
      .map_err(|err| TargetRuntimeError::new(TargetErrorKind::Execution, err.to_string()))?;

    if let Some(loaded) = self.modules.get_mut(module_name) {
      loaded.address = Some(addr);
    }
    self.addr_to_module.insert(addr, module_name.clone());
    Ok(PactValue::String(contract_address_to_hex(&addr).into()))
  }

  fn try_auto_deploy(&mut self, module_name: &ModuleName) -> Result<bool, TargetRuntimeError> {
    let (sanitized_name, ir, maybe_ctor) = {
      let Some(loaded) = self.modules.get(module_name) else {
        return Ok(false);
      };
      if loaded.address.is_some() {
        return Ok(false);
      }
      let maybe = self.resolve_constructor_args(&loaded.ir.constructor.arguments, &[], true)?;
      (loaded.sanitized_name.clone(), Arc::clone(&loaded.ir), maybe)
    };
    let Some(ctor_val) = maybe_ctor else {
      return Ok(false);
    };

    let witnesses = DynamicWitnesses::new();
    self.populate_witnesses(&ir, &witnesses)?;
    let addr = self
      .world
      .deploy_with_witnesses(sanitized_name, ir, ctor_val, witnesses)
      .map_err(|err| TargetRuntimeError::new(TargetErrorKind::Execution, err.to_string()))?;
    if let Some(loaded) = self.modules.get_mut(module_name) {
      loaded.address = Some(addr);
    }
    self.addr_to_module.insert(addr, module_name.clone());
    Ok(true)
  }

  fn load_single_module(
    &mut self,
    m: &Machine,
    source: &str,
    module: &Module,
    iface_refs: &[&Interface],
  ) -> Result<String, TargetRuntimeError> {
    let profile = midnight_profile();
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

    let ir = self.compile_or_cached_ir(source, module, &meta, iface_refs)?;
    let sanitized_name = sanitize_module_name(&module.name);
    let ir_hash = blake2b_256(&to_cbor_vec(&ir));

    let audit_report = audit_contract(&sanitized_name, &ir);
    if self.options.privacy_audit == AuditPolicy::Fail && audit_report.count_at_least(Severity::Medium) > 0 {
      let msgs: Vec<String> = audit_report
        .findings
        .iter()
        .filter(|f| f.severity >= Severity::Medium)
        .map(|f| format!("[{}] {}: {}", f.rule_id, f.circuit, f.message))
        .collect();
      return Err(TargetRuntimeError::new(
        TargetErrorKind::PrivacyAuditFailed,
        format!(
          "Midnight privacy audit failed for `{}`: {}",
          module.name,
          msgs.join("; ")
        ),
      ));
    }

    let mut fn_to_circuit = BTreeMap::new();
    for def in &module.defs {
      if let Def::Defun(f) = def {
        let pact_fn = f.spec.name.as_ref();
        let cand = sanitize_ident(pact_fn);
        if ir.circuits.iter().any(|c| c.exported && c.name == cand) {
          fn_to_circuit.insert(pact_fn.to_owned(), cand);
        }
      }
    }
    for circuit in &ir.circuits {
      if circuit.exported {
        fn_to_circuit
          .entry(circuit.name.clone())
          .or_insert_with(|| circuit.name.clone());
      }
    }

    let constructor_name = module.extended.constructor.as_ref().map(ToString::to_string);
    let explicit_init_arg_count = constructor_name
      .as_deref()
      .and_then(|ctor| module.extended.fn_types.get(ctor))
      .map_or(0, |ft| ft.params.len());

    if matches!(&self.env_data, PactValue::Object(o) if o.is_empty()) {
      self.env_data = m.tx_env().data.clone();
    }

    self.modules.insert(
      module.name.clone(),
      MidnightLoadedModule {
        sanitized_name,
        ir,
        ir_hash,
        fn_to_circuit,
        constructor_name,
        explicit_init_arg_count,
        address: None,
        zkir_stats_cache: BTreeMap::new(),
      },
    );

    let deployed = self.try_auto_deploy(&module.name)?;
    let status = if deployed { "deployed" } else { "pending init" };
    Ok(format!("{} ({status})", module.name))
  }
}

impl ReplTargetRuntime for MidnightRuntime {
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
    let lowered = lower_pact_file(
      m,
      path,
      source,
      &parsed,
      LowerOptions::extended(),
      &self.loaded_interfaces,
    )?;

    for iface in &lowered.interfaces {
      self.loaded_interfaces.insert(iface.name.clone(), Arc::clone(iface));
    }

    if lowered.modules.is_empty() {
      return Ok(LoadAction::Standard);
    }

    let iface_arcs: Vec<Arc<Interface>> = self.loaded_interfaces.values().cloned().collect();
    let iface_refs: Vec<&Interface> = iface_arcs.iter().map(Arc::as_ref).collect();
    let mut loaded_summary = Vec::with_capacity(lowered.modules.len());

    for module in &lowered.modules {
      loaded_summary.push(self.load_single_module(m, source, module, &iface_refs)?);
    }

    let proxy = build_midnight_proxy_source(m, &lowered.interfaces, &lowered.modules, &self.modules);
    Ok(LoadAction::Handled {
      proxy_source: Some(proxy),
      message: format!("Loaded Midnight contract(s): {}", loaded_summary.join(", ")),
    })
  }

  fn invoke_module_fn(
    &mut self,
    _m: &mut Machine,
    fqn: &FullyQualifiedName,
    args: &[PactValue],
  ) -> Option<Result<PactValue, TargetRuntimeError>> {
    let is_init = {
      let loaded = self.modules.get(&fqn.module)?;
      fqn.name.as_ref() == "init"
        || loaded
          .constructor_name
          .as_deref()
          .is_some_and(|c| c == fqn.name.as_ref())
    };
    if is_init {
      return Some(self.deploy_loaded_module(&fqn.module, args));
    }

    let (addr, circuit_name, arg_defs, result_type) = {
      let loaded = self.modules.get(&fqn.module)?;
      let Some(addr) = loaded.address else {
        return Some(Err(TargetRuntimeError::new(
          TargetErrorKind::DeployRequired,
          format!(
            "Midnight contract `{}` is not deployed yet; call `({}.init ...)` or `(deploy-contract '{} [...])` first",
            fqn.module, fqn.module, fqn.module
          ),
        )));
      };
      let circuit_name = loaded
        .fn_to_circuit
        .get(fqn.name.as_ref())
        .cloned()
        .unwrap_or_else(|| sanitize_ident(&fqn.name));
      let Some(circuit) = loaded.ir.circuits.iter().find(|c| c.exported && c.name == circuit_name) else {
        return Some(Err(TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("exported circuit `{}.{}` not found in MoonIR", fqn.module, fqn.name),
        )));
      };
      (
        addr,
        circuit_name,
        circuit.arguments.clone(),
        circuit.result_type.clone(),
      )
    };

    if args.len() != arg_defs.len() {
      return Some(Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!(
          "`{}.{}` expects {} public argument(s), got {}",
          fqn.module,
          fqn.name,
          arg_defs.len(),
          args.len()
        ),
      )));
    }

    if let Err(err) = self.sync_all_deployed_witnesses() {
      return Some(Err(err));
    }

    let mut rv_args = Vec::with_capacity(args.len());
    for (pv, def) in args.iter().zip(&arg_defs) {
      match pact_to_runtime(pv, &def.arg_type, &self.modules) {
        Ok(rv) => rv_args.push(rv),
        Err(err) => return Some(Err(err)),
      }
    }
    let packed = pack_runtime_args(rv_args);

    let call_res = match self.world.call(&addr, &circuit_name, packed) {
      Ok(r) => r,
      Err(err) => {
        let msg = err.to_string();
        let kind = if msg.contains("ZKIR") {
          TargetErrorKind::ZkirVerifyFailed
        } else if msg.contains("reverted") || msg.contains("assert") || msg.contains("Assertion") {
          TargetErrorKind::ConstraintFailed
        } else {
          TargetErrorKind::Execution
        };
        return Some(Err(TargetRuntimeError::new(kind, msg)));
      },
    };

    for report in &call_res.zkir_reports {
      if let Some(loaded) = self.modules.get_mut(&fqn.module) {
        loaded
          .zkir_stats_cache
          .insert(report.circuit.clone(), (report.instruction_count, report.halo2_k));
      }
    }

    let pact_result = runtime_to_pact(&call_res.root.result, Some(&result_type));
    Some(Ok(pact_result))
  }

  fn deploy_contract(
    &mut self,
    _m: &mut Machine,
    module: &ModuleName,
    args: &[PactValue],
  ) -> Result<PactValue, TargetRuntimeError> {
    self.deploy_loaded_module(module, args)
  }

  fn set_witnesses(&mut self, values: &BTreeMap<String, PactValue>) -> Result<(), TargetRuntimeError> {
    for (k, v) in values {
      self.witnesses.insert(k.clone(), v.clone());
    }
    self.sync_all_deployed_witnesses()
  }

  fn clear_witnesses(&mut self) {
    self.witnesses.clear();
    for loaded in self.modules.values() {
      if let Some(addr) = loaded.address
        && let Ok(w) = self.world.witnesses(&addr)
      {
        w.clear();
      }
    }
  }

  fn on_env_chain_data(&mut self, chain: &ChainData) -> Result<(), TargetRuntimeError> {
    let secs = chain.block_time.div_euclid(1_000_000);
    let secs_u64 = u64::try_from(secs).unwrap_or(0);
    self.world.warp(Timestamp::from_secs(secs_u64));
    Ok(())
  }

  fn on_env_data(&mut self, data: &PactValue) {
    self.env_data = data.clone();
  }

  fn set_caller(&mut self, caller_hex: &str) -> Result<(), TargetRuntimeError> {
    let bytes = decode_hex_32(caller_hex, "caller")?;
    self.world.start_prank(CoinPublicKey(bytes));
    Ok(())
  }

  fn set_init_data(&mut self, data: &PactValue) -> Result<(), TargetRuntimeError> {
    self.init_data = Some(data.clone());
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
    self.world = SimWorld::new().with_zkir_check(self.options.verify_zkir);
    self.loaded_interfaces.clear();
    self.modules.clear();
    self.addr_to_module.clear();
    self.witnesses.clear();
    self.env_data = PactValue::Object(Arc::new(Object::default()));
    self.init_data = None;
    self.tx_snapshots.clear();
    self.snapshots.borrow_mut().1.clear();
  }

  fn set_verify_zkir(&mut self, enabled: bool) -> Result<(), TargetRuntimeError> {
    self.options.verify_zkir = enabled;
    self.world.set_zkir_check(enabled);
    Ok(())
  }

  fn set_privacy_audit(&mut self, policy: AuditPolicy) -> Result<(), TargetRuntimeError> {
    self.options.privacy_audit = policy;
    Ok(())
  }

  fn read_ledger_state(&self, module: &ModuleName, field: Option<&str>) -> Result<PactValue, TargetRuntimeError> {
    let Some(loaded) = self.modules.get(module) else {
      return Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!("Midnight module `{module}` is not loaded"),
      ));
    };
    let Some(addr) = loaded.address else {
      return Err(TargetRuntimeError::new(
        TargetErrorKind::DeployRequired,
        format!("Midnight contract `{module}` is not deployed yet"),
      ));
    };

    if let Some(field_name) = field {
      let resolved = resolve_ledger_field_name(&loaded.ir, field_name);
      let lv = self
        .world
        .read_ledger(&addr, &resolved)
        .map_err(|err| TargetRuntimeError::new(TargetErrorKind::Execution, err.to_string()))?;
      let storage = loaded.ir.ledger.iter().find(|f| f.name == resolved).map(|f| &f.storage);
      return Ok(ledger_value_to_pact(&lv, storage));
    }

    let all = self
      .world
      .inspect_ledger(&addr)
      .map_err(|err| TargetRuntimeError::new(TargetErrorKind::Execution, err.to_string()))?;
    let mut fields = Vec::with_capacity(all.len());
    for (name, lv) in &all {
      let storage = loaded.ir.ledger.iter().find(|f| f.name == *name).map(|f| &f.storage);
      fields.push((Field(name.as_str().into()), ledger_value_to_pact(lv, storage)));
    }
    Ok(PactValue::Object(Arc::new(Object::from_fields(fields))))
  }

  fn audit_module(&self, module: &ModuleName, fn_name: Option<&str>) -> Result<AuditSummary, TargetRuntimeError> {
    let Some(loaded) = self.modules.get(module) else {
      return Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!("Midnight module `{module}` is not loaded"),
      ));
    };
    let report = if let Some(addr) = loaded.address {
      self
        .world
        .audit(&addr)
        .map_err(|err| TargetRuntimeError::new(TargetErrorKind::Execution, err.to_string()))?
    } else {
      audit_contract(&loaded.sanitized_name, &loaded.ir)
    };

    let target_circuit = fn_name.map(|f| {
      loaded
        .fn_to_circuit
        .get(f)
        .cloned()
        .unwrap_or_else(|| sanitize_ident(f))
    });

    let mut findings = Vec::new();
    let mut failing_count = 0usize;
    for finding in &report.findings {
      if let Some(ref want) = target_circuit
        && finding.circuit != *want
        && fn_name.is_none_or(|raw| finding.circuit != raw)
      {
        continue;
      }
      if finding.severity >= Severity::Medium {
        failing_count += 1;
      }
      findings.push(format!(
        "[{}][{}] {}: {}",
        finding.rule_id, finding.severity, finding.circuit, finding.message
      ));
    }

    let clean = failing_count == 0;
    let raw = PactValue::Object(Arc::new(Object::from_fields([
      (Field("target".into()), PactValue::String(self.target.as_str().into())),
      (Field("module".into()), PactValue::String(module.to_string().into())),
      (Field("clean".into()), PactValue::Bool(clean)),
      (
        Field("circuits-analyzed".into()),
        PactValue::Integer(int_from_usize(report.circuits_analyzed)),
      ),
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
    let Some(loaded) = self.modules.get(module) else {
      return Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!("Midnight module `{module}` is not loaded"),
      ));
    };
    let circuit_name = loaded
      .fn_to_circuit
      .get(fn_name)
      .cloned()
      .unwrap_or_else(|| sanitize_ident(fn_name));

    let profile = self
      .world
      .profiler()
      .circuit_profile(&loaded.sanitized_name, &circuit_name);

    let zkir_pair = profile
      .as_ref()
      .and_then(|p| p.zkir_instructions.zip(p.halo2_k))
      .or_else(|| loaded.zkir_stats_cache.get(&circuit_name).copied());

    let (instrs, halo2_k) = if let Some(pair) = zkir_pair {
      pair
    } else {
      let verifier = self.get_or_compile_zkir_verifier(loaded)?;
      verifier.circuit_stats(&circuit_name).unwrap_or((0, 0))
    };

    let (calls, failures, avg_us, avg_pub_ops, avg_popeq, avg_priv) = match &profile {
      Some(p) => (
        p.calls as u64,
        p.failures as u64,
        p.avg_us,
        p.avg_public_ops as u64,
        p.avg_popeq_reads as u64,
        p.avg_private_outputs as u64,
      ),
      None => (0, 0, 0, 0, 0, 0),
    };

    let raw = PactValue::Object(Arc::new(Object::from_fields([
      (Field("target".into()), PactValue::String(self.target.as_str().into())),
      (Field("module".into()), PactValue::String(module.to_string().into())),
      (Field("circuit".into()), PactValue::String(circuit_name.as_str().into())),
      (
        Field("zkir-instructions".into()),
        PactValue::Integer(int_from_usize(instrs)),
      ),
      (
        Field("halo2-k".into()),
        PactValue::Integer(int_from_u64(u64::from(halo2_k))),
      ),
      (Field("calls".into()), PactValue::Integer(int_from_u64(calls))),
      (Field("failures".into()), PactValue::Integer(int_from_u64(failures))),
      (Field("avg-us".into()), PactValue::Integer(int_from_u64(avg_us))),
      (
        Field("avg-public-ops".into()),
        PactValue::Integer(int_from_u64(avg_pub_ops)),
      ),
      (
        Field("avg-popeq-reads".into()),
        PactValue::Integer(int_from_u64(avg_popeq)),
      ),
      (
        Field("avg-private-outputs".into()),
        PactValue::Integer(int_from_u64(avg_priv)),
      ),
    ])));

    Ok(CircuitStats {
      target: self.target.to_string(),
      module: module.to_string(),
      circuit: fn_name.to_owned(),
      constraint_or_instr_count: instrs as u64,
      raw,
    })
  }
}

fn sanitize_module_name(name: &ModuleName) -> String {
  match &name.namespace {
    Some(ns) => format!("{}_{}", sanitize_ident(ns.0.as_ref()), sanitize_ident(&name.name)),
    None => sanitize_ident(&name.name),
  }
}

fn normalize_ident(name: &str) -> String {
  name.replace('-', "_")
}

fn resolve_ledger_field_name(ir: &MoonIr, field: &str) -> String {
  if ir.ledger.iter().any(|f| f.name == field) {
    return field.to_owned();
  }
  let sanitized = sanitize_ident(field);
  if ir.ledger.iter().any(|f| f.name == sanitized) {
    return sanitized;
  }
  field.to_owned()
}

fn pack_runtime_args(mut args: Vec<RuntimeValue>) -> RuntimeValue {
  match args.len() {
    0 => RuntimeValue::Array(Vec::new()),
    1 => args.remove(0),
    _ => RuntimeValue::Array(args),
  }
}

fn persistent_hash_bytes32(bytes: &[u8; 32]) -> [u8; 32] {
  let mut hasher = PersistentHashWriter::default();
  bytes.binary_repr(&mut hasher);
  let HashOutput(digest) = hasher.finalize();
  digest
}

fn contract_ref_value(addr: ContractAddress) -> RuntimeValue {
  let mut obj = BTreeMap::new();
  obj.insert("bytes".to_owned(), RuntimeValue::Bytes(addr.0.0.to_vec()));
  RuntimeValue::Object(obj)
}

fn decode_hex_32(raw: &str, label: &str) -> Result<[u8; 32], TargetRuntimeError> {
  let stripped = raw
    .trim()
    .strip_prefix("0x")
    .or_else(|| raw.trim().strip_prefix("0X"))
    .unwrap_or_else(|| raw.trim());
  let bytes = decode_base16(stripped.as_bytes()).map_err(|err| {
    TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("invalid hex {label} `{raw}`: {err}"),
    )
  })?;
  let arr: [u8; 32] = bytes.try_into().map_err(|v: Vec<u8>| {
    TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("{label} must be 32 bytes (64 hex chars), got {} bytes", v.len()),
    )
  })?;
  Ok(arr)
}

fn decode_fixed_bytes_str(s: &str, length: usize) -> Result<Vec<u8>, TargetRuntimeError> {
  let trimmed = s.trim();
  let hex_candidate = trimmed
    .strip_prefix("0x")
    .or_else(|| trimmed.strip_prefix("0X"))
    .unwrap_or(trimmed);
  if hex_candidate.len() == length.saturating_mul(2) && hex_candidate.bytes().all(|b| b.is_ascii_hexdigit()) {
    return decode_base16(hex_candidate.as_bytes())
      .map_err(|err| TargetRuntimeError::new(TargetErrorKind::Execution, format!("invalid hex bytes: {err}")));
  }
  if s.is_empty() {
    return Ok(vec![0u8; length]);
  }
  let raw = s.as_bytes();
  if raw.len() <= length {
    let mut buf = vec![0u8; length];
    buf[..raw.len()].copy_from_slice(raw);
    return Ok(buf);
  }
  Err(TargetRuntimeError::new(
    TargetErrorKind::Execution,
    format!(
      "expected {length} bytes (or {} hex chars), got {} bytes",
      length.saturating_mul(2),
      raw.len()
    ),
  ))
}

fn pact_bytes_to_runtime(pv: &PactValue, len: usize) -> Result<RuntimeValue, TargetRuntimeError> {
  match pv {
    PactValue::String(s) => Ok(RuntimeValue::Bytes(decode_fixed_bytes_str(s, len)?)),
    PactValue::Object(obj) if len == 32 => {
      if let Some(PactValue::String(sec)) = obj.get("secret") {
        let sk_vec = decode_fixed_bytes_str(sec, 32)?;
        let sk: [u8; 32] = sk_vec
          .try_into()
          .map_err(|_| TargetRuntimeError::new(TargetErrorKind::Execution, "guard secret must be 32 bytes"))?;
        return Ok(RuntimeValue::Bytes(persistent_hash_bytes32(&sk).to_vec()));
      }
      if let Some(PactValue::String(h)) = obj.get("hash").or_else(|| obj.get("bytes")) {
        return Ok(RuntimeValue::Bytes(decode_fixed_bytes_str(h, 32)?));
      }
      if let Some(PactValue::List(keys)) = obj.get("keys")
        && let Some(PactValue::String(first_key)) = keys.first()
      {
        return Ok(RuntimeValue::Bytes(decode_fixed_bytes_str(first_key, 32)?));
      }
      Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        "expected Bytes<32> string or object with `secret`, `hash`, or `keys`",
      ))
    },
    PactValue::Guard(guard) if len == 32 => match guard.as_ref() {
      Guard::KeySet(ks) => {
        if let Some(first_key) = ks.keys.first() {
          Ok(RuntimeValue::Bytes(decode_fixed_bytes_str(first_key, 32)?))
        } else {
          Err(TargetRuntimeError::new(
            TargetErrorKind::Execution,
            "keyset guard has no keys for Bytes<32> conversion",
          ))
        }
      },
      other => Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!("cannot convert guard `{other:?}` into Bytes<32>"),
      )),
    },
    other => Err(TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("expected Bytes<{len}> string, got `{other}`"),
    )),
  }
}

fn pact_enum_to_runtime(pv: &PactValue, name: &str, elements: &[String]) -> Result<RuntimeValue, TargetRuntimeError> {
  match pv {
    PactValue::String(s) => {
      let stripped = s
        .strip_prefix(&format!("{name}_"))
        .or_else(|| s.strip_prefix(&format!("{name}.")))
        .unwrap_or(s);
      let norm = normalize_ident(stripped);
      if let Some(matched) = elements
        .iter()
        .find(|e| e.as_str() == stripped || normalize_ident(e) == norm)
      {
        Ok(RuntimeValue::String(matched.clone()))
      } else {
        Err(TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!(
            "unknown variant `{s}` for enum `{name}` (expected one of: {})",
            elements.join(", ")
          ),
        ))
      }
    },
    PactValue::Integer(i) => {
      let idx = i.to_string().parse::<usize>().map_err(|_| {
        TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("invalid enum discriminant `{i}` for `{name}`"),
        )
      })?;
      elements.get(idx).cloned().map(RuntimeValue::String).ok_or_else(|| {
        TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("enum `{name}` discriminant {idx} out of range"),
        )
      })
    },
    other => Err(TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("expected enum `{name}` variant, got `{other}`"),
    )),
  }
}

fn pact_contract_to_runtime(
  pv: &PactValue,
  modules: &BTreeMap<ModuleName, MidnightLoadedModule>,
) -> Result<RuntimeValue, TargetRuntimeError> {
  match pv {
    PactValue::ModRef(mr) => {
      let Some(loaded) = modules.get(&mr.module) else {
        return Err(TargetRuntimeError::new(
          TargetErrorKind::DeployRequired,
          format!("referenced module `{}` is not loaded in Midnight runtime", mr.module),
        ));
      };
      let Some(addr) = loaded.address else {
        return Err(TargetRuntimeError::new(
          TargetErrorKind::DeployRequired,
          format!("referenced module `{}` is not deployed yet", mr.module),
        ));
      };
      Ok(contract_ref_value(addr))
    },
    PactValue::String(s) => {
      if let Some(mod_name) = ModuleName::parse(s)
        && let Some(loaded) = modules.get(&mod_name)
        && let Some(addr) = loaded.address
      {
        return Ok(contract_ref_value(addr));
      }
      let bytes = decode_hex_32(s, "contract address")?;
      Ok(contract_ref_value(ContractAddress(HashOutput(bytes))))
    },
    other => Err(TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("expected module reference or 32-byte hex contract address, got `{other}`"),
    )),
  }
}

fn pact_struct_to_runtime(
  pv: &PactValue,
  name: &str,
  elements: &[moonproof_runtime_ir::ir::StructField],
  modules: &BTreeMap<ModuleName, MidnightLoadedModule>,
) -> Result<RuntimeValue, TargetRuntimeError> {
  let PactValue::Object(obj) = pv else {
    return Err(TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("expected object for struct `{name}`, got `{pv}`"),
    ));
  };
  let mut out = BTreeMap::new();
  for field in elements {
    let kebab = field.name.replace('_', "-");
    let val = obj.get(&field.name).or_else(|| obj.get(&kebab)).ok_or_else(|| {
      TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!("missing field `{}` on struct `{name}`", field.name),
      )
    })?;
    out.insert(field.name.clone(), pact_to_runtime(val, &field.field_type, modules)?);
  }
  Ok(RuntimeValue::Object(out))
}

fn pact_seq_to_runtime(
  pv: &PactValue,
  types: &[TypeDescriptor],
  label: &str,
  modules: &BTreeMap<ModuleName, MidnightLoadedModule>,
) -> Result<RuntimeValue, TargetRuntimeError> {
  if types.is_empty() && matches!(pv, PactValue::Unit) {
    return Ok(RuntimeValue::Array(Vec::new()));
  }
  let PactValue::List(items) = pv else {
    return Err(TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("expected list for {label} of length {}, got `{pv}`", types.len()),
    ));
  };
  if items.len() != types.len() {
    return Err(TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("expected {label} of length {}, got {}", types.len(), items.len()),
    ));
  }
  let mut out = Vec::with_capacity(types.len());
  for (item, ty) in items.iter().zip(types) {
    out.push(pact_to_runtime(item, ty, modules)?);
  }
  Ok(RuntimeValue::Array(out))
}

fn pact_to_runtime(
  pv: &PactValue,
  desc: &TypeDescriptor,
  modules: &BTreeMap<ModuleName, MidnightLoadedModule>,
) -> Result<RuntimeValue, TargetRuntimeError> {
  match desc {
    TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of } => pact_to_runtime(pv, of, modules),
    TypeDescriptor::Boolean => match pv {
      PactValue::Bool(b) => Ok(RuntimeValue::Bool(*b)),
      other => Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!("expected bool, got `{other}`"),
      )),
    },
    TypeDescriptor::Uint { maxval, .. } => {
      let n = pact_to_u128(pv)?;
      if let Some(max) = maxval.as_u128()
        && n > max
      {
        return Err(TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("integer {n} exceeds Uint maximum {max}"),
        ));
      }
      let as_i128 = i128::try_from(n).map_err(|_| {
        TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("integer {n} out of i128 runtime range"),
        )
      })?;
      Ok(RuntimeValue::Int(as_i128))
    },
    TypeDescriptor::Counter => {
      let n = pact_to_u128(pv)?;
      if n > u128::from(u64::MAX) {
        return Err(TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("counter value {n} exceeds u64::MAX"),
        ));
      }
      Ok(RuntimeValue::Int(i128::try_from(n).unwrap_or(0)))
    },
    TypeDescriptor::Bytes { length } => pact_bytes_to_runtime(pv, *length as usize),
    TypeDescriptor::Enum { elements, name } => pact_enum_to_runtime(pv, name, elements),
    TypeDescriptor::Contract { .. } => pact_contract_to_runtime(pv, modules),
    TypeDescriptor::Struct { elements, name } => pact_struct_to_runtime(pv, name, elements, modules),
    TypeDescriptor::Tuple { types } => pact_seq_to_runtime(pv, types, "tuple", modules),
    TypeDescriptor::Vector { elt_type, length } => {
      let repeated = vec![(**elt_type).clone(); *length as usize];
      pact_seq_to_runtime(pv, &repeated, "vector", modules)
    },
    TypeDescriptor::Opaque { ts_type } => match (ts_type.as_str(), pv) {
      ("string", PactValue::String(s)) => Ok(RuntimeValue::String(s.to_string())),
      ("Uint8Array", PactValue::String(s)) => {
        let stripped = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
        let bytes = decode_base16(stripped.as_bytes()).unwrap_or_else(|_| s.as_bytes().to_vec());
        Ok(RuntimeValue::Bytes(bytes))
      },
      _ => Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!("unsupported Opaque<{ts_type}> argument `{pv}`"),
      )),
    },
    TypeDescriptor::Field => match pv {
      PactValue::Integer(i) => {
        let s = i.to_string();
        if let Ok(n) = s.parse::<i128>() {
          Ok(RuntimeValue::Int(n))
        } else {
          let (_, mut le) = i.to_big().to_bytes_le();
          le.resize(32, 0);
          Ok(RuntimeValue::Bytes(le))
        }
      },
      PactValue::String(s) => Ok(RuntimeValue::Bytes(decode_fixed_bytes_str(s, 32)?)),
      other => Err(TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!("expected Field integer or bytes32, got `{other}`"),
      )),
    },
    other => Err(TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("unsupported Midnight argument descriptor `{other:?}`"),
    )),
  }
}

fn pact_to_u128(pv: &PactValue) -> Result<u128, TargetRuntimeError> {
  match pv {
    PactValue::Integer(i) => i.to_string().parse::<u128>().map_err(|_| {
      TargetRuntimeError::new(
        TargetErrorKind::Execution,
        format!("expected non-negative unsigned integer, got `{i}`"),
      )
    }),
    PactValue::Time(t) => {
      let secs = t.posix_micros().div_euclid(1_000_000);
      u128::try_from(secs).map_err(|_| {
        TargetRuntimeError::new(
          TargetErrorKind::Execution,
          format!("timestamp {secs} cannot be negative"),
        )
      })
    },
    other => Err(TargetRuntimeError::new(
      TargetErrorKind::Execution,
      format!("expected unsigned integer or time, got `{other}`"),
    )),
  }
}

fn runtime_to_pact(rv: &RuntimeValue, desc: Option<&TypeDescriptor>) -> PactValue {
  match desc {
    Some(TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of }) => return runtime_to_pact(rv, Some(of)),
    Some(TypeDescriptor::Enum { elements, .. }) => {
      if let RuntimeValue::Int(n) = rv
        && let Ok(idx) = usize::try_from(*n)
        && let Some(variant) = elements.get(idx)
      {
        return PactValue::String(variant.as_str().into());
      }
    },
    Some(TypeDescriptor::Contract { .. }) => {
      if let RuntimeValue::Object(map) = rv
        && let Some(RuntimeValue::Bytes(bytes)) = map.get("bytes")
      {
        return PactValue::String(encode_base16(bytes).into());
      }
    },
    Some(TypeDescriptor::Tuple { types })
      if types.is_empty()
        && (matches!(rv, RuntimeValue::Array(arr) if arr.is_empty()) || matches!(rv, RuntimeValue::Null)) =>
    {
      return PactValue::Unit;
    },
    _ => {},
  }

  match rv {
    RuntimeValue::Null => PactValue::Unit,
    RuntimeValue::Bool(b) => PactValue::Bool(*b),
    RuntimeValue::Int(n) => PactValue::Integer(int_from_i128(*n)),
    RuntimeValue::String(s) => PactValue::String(s.as_str().into()),
    RuntimeValue::Bytes(b) => PactValue::String(encode_base16(b).into()),
    RuntimeValue::Array(items) => match desc {
      Some(TypeDescriptor::Tuple { types }) => PactValue::List(
        items
          .iter()
          .enumerate()
          .map(|(i, item)| runtime_to_pact(item, types.get(i)))
          .collect(),
      ),
      Some(TypeDescriptor::Vector { elt_type, .. }) => {
        PactValue::List(items.iter().map(|item| runtime_to_pact(item, Some(elt_type))).collect())
      },
      _ => PactValue::List(items.iter().map(|item| runtime_to_pact(item, None)).collect()),
    },
    RuntimeValue::Object(map) => {
      let struct_fields = match desc {
        Some(TypeDescriptor::Struct { elements, .. }) => Some(elements.as_slice()),
        _ => None,
      };
      let fields = map.iter().map(|(k, v)| {
        let fdesc = struct_fields
          .and_then(|els| els.iter().find(|f| f.name == *k))
          .map(|f| &f.field_type);
        (Field(k.as_str().into()), runtime_to_pact(v, fdesc))
      });
      PactValue::Object(Arc::new(Object::from_fields(fields)))
    },
  }
}

fn ledger_value_to_pact(lv: &LedgerValue, storage: Option<&Storage>) -> PactValue {
  match lv {
    LedgerValue::Counter(n) => PactValue::Integer(int_from_u64(*n)),
    LedgerValue::Cell(rv) => {
      let inner = match storage {
        Some(Storage::Cell { of }) => Some(of),
        _ => None,
      };
      runtime_to_pact(rv, inner)
    },
    LedgerValue::Map(entries) => {
      let val_desc = match storage {
        Some(Storage::Map { value, .. }) => Some(value),
        _ => None,
      };
      let fields = entries.iter().map(|(k, v)| {
        let key_str = match k {
          RuntimeValue::String(s) => s.clone(),
          RuntimeValue::Bytes(b) => encode_base16(b),
          RuntimeValue::Int(n) => n.to_string(),
          RuntimeValue::Bool(b) => b.to_string(),
          other => other.to_string(),
        };
        (Field(key_str.into()), runtime_to_pact(v, val_desc))
      });
      PactValue::Object(Arc::new(Object::from_fields(fields)))
    },
    LedgerValue::Set(items) => {
      let elem = match storage {
        Some(Storage::Set { of }) => Some(of),
        _ => None,
      };
      PactValue::List(items.iter().map(|i| runtime_to_pact(i, elem)).collect())
    },
    LedgerValue::List(items) => {
      let elem = match storage {
        Some(Storage::List { of }) => Some(of),
        _ => None,
      };
      PactValue::List(items.iter().map(|i| runtime_to_pact(i, elem)).collect())
    },
    LedgerValue::MerkleTree { root, size, depth } => PactValue::Object(Arc::new(Object::from_fields([
      (Field("root".into()), PactValue::String(root.as_str().into())),
      (Field("size".into()), PactValue::Integer(int_from_u64(*size))),
      (
        Field("depth".into()),
        PactValue::Integer(int_from_u64(u64::from(*depth))),
      ),
    ]))),
    LedgerValue::HistoricMerkleTree {
      root,
      size,
      depth,
      history_len,
    } => PactValue::Object(Arc::new(Object::from_fields([
      (Field("root".into()), PactValue::String(root.as_str().into())),
      (Field("size".into()), PactValue::Integer(int_from_u64(*size))),
      (
        Field("depth".into()),
        PactValue::Integer(int_from_u64(u64::from(*depth))),
      ),
      (
        Field("history-len".into()),
        PactValue::Integer(int_from_usize(*history_len)),
      ),
    ]))),
    LedgerValue::Raw(s) => PactValue::String(s.as_str().into()),
  }
}

fn build_midnight_proxy_source(
  m: &mut Machine,
  file_interfaces: &[Arc<Interface>],
  file_modules: &[Arc<Module>],
  loaded: &BTreeMap<ModuleName, MidnightLoadedModule>,
) -> String {
  let mut out = String::new();
  let mut emitted_interfaces = BTreeSet::new();

  // Only emit proxy interfaces that do NOT collide with an already-loaded module
  // (e.g. OwlID's `identity-registry.pact` declares `(interface trust-registry ...)`
  // with the same name as `(module trust-registry ...)`).
  for iface in file_interfaces {
    let collides_with_module = loaded.contains_key(&iface.name)
      || matches!(
        m.state().loaded.modules.get(&iface.name).map(|s| &s.module),
        Some(ModuleData::Module(_))
      )
      || matches!(
        m.db_mut()
          .read_module(&iface.name)
          .ok()
          .flatten()
          .map(|(s, _)| s.module.clone()),
        Some(ModuleData::Module(_))
      );
    if collides_with_module {
      continue;
    }
    if let Some(ns) = &iface.name.namespace {
      let _ = writeln!(out, "(namespace \"{}\")", ns.0);
    }
    let _ = writeln!(out, "(interface {}", iface.name.name);
    for sig in &iface.defs {
      if let kda_pact_ir::IfDef::Defun(d) = sig {
        let params: Vec<String> = d.args.iter().enumerate().map(|(i, _)| format!("__p_{i}")).collect();
        let _ = writeln!(out, "  (defun {} ({}))", d.spec.name, params.join(" "));
      }
    }
    out.push_str(")\n");
    emitted_interfaces.insert(iface.name.clone());
  }

  for module in file_modules {
    if let Some(ns) = &module.name.namespace {
      let _ = writeln!(out, "(namespace \"{}\")", ns.0);
    }
    let _ = writeln!(out, "(module {} __MIDNIGHT_PROXY_GOV", module.name.name);
    out.push_str("  (defcap __MIDNIGHT_PROXY_GOV () true)\n");

    for iface_name in &module.implements {
      let is_iface = emitted_interfaces.contains(iface_name)
        || matches!(
          m.state().loaded.modules.get(iface_name).map(|s| &s.module),
          Some(ModuleData::Interface(_))
        )
        || matches!(
          m.db_mut()
            .read_module(iface_name)
            .ok()
            .flatten()
            .map(|(s, _)| s.module.clone()),
          Some(ModuleData::Interface(_))
        );
      if is_iface {
        let _ = writeln!(out, "  (implements {iface_name})");
      }
    }

    for (enum_name, variants) in &module.extended.enums {
      for v in variants {
        let _ = writeln!(out, "  (defconst {enum_name}_{v}:string \"{v}\")");
      }
    }

    if let Some(info) = loaded.get(&module.name) {
      let mut emitted_fns = BTreeSet::new();
      // Emit `init` stub matching explicit `definit` parameter count.
      if info.constructor_name.is_some() || !info.ir.constructor.arguments.is_empty() {
        let ctor_fn = info.constructor_name.as_deref().unwrap_or("init");
        let params: Vec<String> = (0..info.explicit_init_arg_count)
          .map(|i| format!("__init_{i}"))
          .collect();
        let _ = writeln!(
          out,
          "  (defun {ctor_fn} ({}) (enforce false \"intercepted by midnight runtime\"))",
          params.join(" ")
        );
        emitted_fns.insert(ctor_fn.to_owned());
      }

      // Emit public `defun` stubs matching every exported circuit's Pact kebab-case name
      // and public parameter count.
      for def in &module.defs {
        if let Def::Defun(f) = def {
          let pact_fn = f.spec.name.as_ref();
          if emitted_fns.contains(pact_fn) {
            continue;
          }
          if let Some(circuit_name) = info.fn_to_circuit.get(pact_fn)
            && let Some(circuit) = info.ir.circuits.iter().find(|c| c.exported && c.name == *circuit_name)
          {
            let params: Vec<String> = (0..circuit.arguments.len()).map(|i| format!("__arg_{i}")).collect();
            let _ = writeln!(
              out,
              "  (defun {pact_fn} ({}) (enforce false \"intercepted by midnight runtime\"))",
              params.join(" ")
            );
            emitted_fns.insert(pact_fn.to_owned());
          }
        }
      }
    }

    out.push_str(")\n");
  }

  out
}

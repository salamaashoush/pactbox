//! Isolated lazy-loaded browser WASM module for Kadena BN254 Groth16 proving,
//! SMT-LIB2 uniqueness audit export, and Midnight IR v3 compilation.
//!
//! Keeps heavy `ark-groth16` BN254 proving and Moonproof/Midnight IR
//! compilation completely out of `kda-pact-runtime-wasm` and
//! `kda-pact-toolchain-wasm` so browser hosts load it on demand only when a
//! user selects `Kadena ZK` or `Midnight`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use kda_pact_ir::{
  DefKind, LowerEnv, LowerError, LowerOptions, Module, ModuleData, SourceName, SourceText, Span, TopLevel, lower_with,
};
use kda_pact_num::Integer;
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{Entry, LineIndex, ParseOptions, parse_with};
use kda_pact_target::{
  Artifact, ArtifactContent, CompileContext, DiagnosticSeverity, ModuleMeta, TargetBackend, TargetDiagnostic,
  TargetProfile, ZK_MODULE_SOURCE, ZK_VIRTUAL_URI, ZkSystem, analyze_taint, kadena_zk_profile, parse_module_meta,
  validate_module_for_target,
};
use kda_pact_target_midnight::MidnightBackend;
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};
use kda_pact_zk_ir::{
  CircuitIr, FieldKind, PublicInput, R1csSystem, WireId, WitnessInput, compute_r1cs_witness, export_r1cs,
  lower_function,
};
use kda_pact_zk_kadena::{
  Getrandom03Rng, Groth16Keys, Groth16ProofBytes, KadenaZkBackend, VerifyingKeyBytes, emit_circuit_audit_smtlib,
  emit_pact_groth16_verifier, prove, setup, verify_native,
};
use serde::Serialize;
use serde_json::Value as JsonValue;
use wasm_bindgen::prelude::wasm_bindgen;

const SINGLE_PARTY_SETUP_WARNING: &str = "\
;; WARNING: SINGLE-PARTY LOCAL SETUP — generated using local OS/browser entropy\n\
;; rather than a multi-party trusted-setup ceremony. Conduct an MPC ceremony\n\
;; before deploying this verifier to production.\n\n";

#[derive(Default)]
struct MemoryLowerEnv {
  modules: BTreeMap<ModuleName, ModuleData>,
  top: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
}

impl MemoryLowerEnv {
  fn with_zk_stdlib() -> Result<Self, String> {
    let mut env = Self::default();
    let _ = env.load_source_with(
      ZK_VIRTUAL_URI,
      ZK_MODULE_SOURCE,
      ParseOptions::default(),
      LowerOptions::default(),
    )?;
    Ok(env)
  }

  fn load_source(&mut self, file_name: &str, text: &str) -> Result<Option<Arc<Module>>, String> {
    self.load_source_with(file_name, text, ParseOptions::extended(), LowerOptions::extended())
  }

  fn load_source_with(
    &mut self,
    file_name: &str,
    text: &str,
    parse_opts: ParseOptions,
    lower_opts: LowerOptions,
  ) -> Result<Option<Arc<Module>>, String> {
    let parsed = parse_with(text, Entry::Program, parse_opts);
    if let Some(err) = parsed.consensus_error() {
      return Err(format!("syntax error: {}", err.message(text, &parsed.tokens)));
    }

    let lines = LineIndex::new(text);
    let source_name = SourceName::new(file_name);
    let source = SourceText {
      name: &source_name,
      text,
      lines: &lines,
    };

    let mut last_module: Option<Arc<Module>> = None;
    for item in SourceFile::new(text, &parsed).items() {
      match item {
        Item::Module(_) | Item::Interface(_) | Item::Use(_) => {
          let lowered =
            lower_with(item, source, self, lower_opts).map_err(|err| format!("lowering error: {err}"))?;
          match lowered.top_level {
            TopLevel::Module(module) => {
              let module = Arc::new(module);
              for def in &module.defs {
                self.top.insert(
                  Text::from(def.name()),
                  (
                    FullyQualifiedName {
                      module: module.name.clone(),
                      name: Text::from(def.name()),
                      hash: module.hash.clone(),
                    },
                    def.kind(),
                  ),
                );
              }
              self
                .modules
                .insert(module.name.clone(), ModuleData::Module(module.clone()));
              last_module = Some(module);
            },
            TopLevel::Interface(iface) => {
              let iface = Arc::new(iface);
              self.modules.insert(iface.name.clone(), ModuleData::Interface(iface));
            },
            TopLevel::Use(_) | TopLevel::Term(_) | TopLevel::ReplDefun(_) | TopLevel::ReplDefConst(_) => {},
          }
        },
        Item::Expr(_) | Item::Defun(_) | Item::Defconst(_) => {},
      }
    }

    Ok(last_module)
  }
}

impl LowerEnv for MemoryLowerEnv {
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

fn parse_module_from_source(source: &str) -> Result<(Arc<Module>, ModuleMeta, Vec<TargetDiagnostic>), String> {
  let mut env = MemoryLowerEnv::with_zk_stdlib()?;
  let module = env
    .load_source("playground.pact", source)?
    .ok_or_else(|| "no Pact module found in source".to_owned())?;
  let (meta, meta_diags) = parse_module_meta(&module);
  let meta_errors: Vec<TargetDiagnostic> = meta_diags
    .iter()
    .filter(|d| d.severity == DiagnosticSeverity::Error)
    .cloned()
    .collect();
  if !meta_errors.is_empty() {
    return Err(format_diagnostics(&meta_errors));
  }
  Ok((module, meta, meta_diags))
}

fn format_diagnostics(diags: &[TargetDiagnostic]) -> String {
  diags.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")
}

fn collect_non_error_diagnostics(
  module: &Module,
  meta: &ModuleMeta,
  profile: &TargetProfile,
  meta_diags: &[TargetDiagnostic],
) -> Vec<JsonValue> {
  let mut out: Vec<JsonValue> = meta_diags
    .iter()
    .filter(|d| d.severity != DiagnosticSeverity::Error)
    .map(TargetDiagnostic::to_json)
    .collect();

  for diag in validate_module_for_target(module, meta, profile) {
    if diag.severity != DiagnosticSeverity::Error {
      out.push(diag.to_json());
    }
  }
  for diag in analyze_taint(module, meta, profile) {
    if diag.severity != DiagnosticSeverity::Error {
      out.push(diag.to_json());
    }
  }
  out
}

fn hex_encode(bytes: &[u8]) -> String {
  let mut out = String::with_capacity(bytes.len().saturating_mul(2));
  for &byte in bytes {
    let _ = write!(out, "{byte:02x}");
  }
  out
}

fn parse_integer_json(value: &JsonValue, label: &str) -> Result<Integer, String> {
  match value {
    JsonValue::String(s) => {
      let trimmed = s.trim();
      Integer::parse(trimmed).ok_or_else(|| format!("invalid integer string for `{label}`: `{s}`"))
    },
    JsonValue::Number(n) => {
      if let Some(i) = n.as_i64() {
        Ok(Integer::from(i))
      } else if let Some(u) = n.as_u64() {
        Integer::parse(&u.to_string()).ok_or_else(|| format!("invalid integer number for `{label}`: `{n}`"))
      } else {
        Integer::parse(&n.to_string()).ok_or_else(|| format!("invalid integer number for `{label}`: `{n}`"))
      }
    },
    JsonValue::Bool(b) => Ok(Integer::from(i64::from(*b))),
    other => Err(format!(
      "expected decimal integer string, integer number, or boolean for `{label}`, got `{other}`"
    )),
  }
}

fn parse_input_map(json_str: &str, kind: &str) -> Result<BTreeMap<String, Integer>, String> {
  let parsed: JsonValue = serde_json::from_str(json_str).map_err(|err| format!("invalid {kind} JSON: {err}"))?;
  let JsonValue::Object(map) = parsed else {
    return Err(format!(
      "expected {kind} JSON to be an object mapping names to integers"
    ));
  };
  let mut out = BTreeMap::new();
  for (key, value) in &map {
    let parsed_int = parse_integer_json(value, key)?;
    out.insert(key.clone(), parsed_int);
  }
  Ok(out)
}

fn parse_verify_public_inputs(circuit: &CircuitIr, public_json: &str) -> Result<Vec<Integer>, String> {
  let parsed: JsonValue =
    serde_json::from_str(public_json).map_err(|err| format!("invalid public inputs JSON: {err}"))?;
  match parsed {
    JsonValue::Array(items) => items
      .iter()
      .enumerate()
      .map(|(idx, val)| parse_integer_json(val, &format!("public_inputs[{idx}]")))
      .collect(),
    JsonValue::Object(map) => {
      let mut values = Vec::with_capacity(circuit.public_inputs.len() + circuit.outputs.len());
      let mut seen: BTreeSet<WireId> = BTreeSet::new();

      for inp in &circuit.public_inputs {
        let raw = map
          .get(&inp.name)
          .ok_or_else(|| format!("missing public input `{}` in public JSON", inp.name))?;
        values.push(parse_integer_json(raw, &inp.name)?);
        seen.insert(inp.wire);
      }

      let mut one_alias_added = false;
      let mut extra_non_one_idx = 0_usize;
      for &wire in circuit.outputs.iter().chain(&circuit.disclosed) {
        if wire == WireId::ONE {
          if !one_alias_added {
            one_alias_added = true;
            let val = match map.get("output").or_else(|| map.get("return")) {
              Some(v) => parse_integer_json(v, "output")?,
              None => Integer::ONE,
            };
            values.push(val);
          }
        } else if seen.insert(wire) {
          let key_idx = format!("output_{extra_non_one_idx}");
          let key_wire = format!("w{}", wire.0);
          let raw = map
            .get(&key_idx)
            .or_else(|| map.get(&key_wire))
            .or_else(|| (extra_non_one_idx == 0).then(|| map.get("output")).flatten())
            .ok_or_else(|| {
              format!(
                "missing public output `{key_idx}` (wire `{wire}`); pass the `public_inputs` JSON array returned by `prove_json`"
              )
            })?;
          values.push(parse_integer_json(raw, &key_idx)?);
          extra_non_one_idx += 1;
        }
      }

      Ok(values)
    },
    _ => Err("expected public inputs JSON to be an array of integers or an object".to_owned()),
  }
}

#[derive(Serialize)]
struct MidnightStats {
  circuits: usize,
  witnesses: usize,
  ledger_fields: usize,
}

#[derive(Serialize)]
struct MidnightCompileOutput {
  module_name: String,
  runtime_ir_cbor_b64: String,
  contract_info: JsonValue,
  contract_manifest: JsonValue,
  stats: MidnightStats,
  diagnostics: Vec<JsonValue>,
}

#[derive(Serialize)]
struct KadenaZkCircuitOutput {
  name: String,
  gate_count: usize,
  r1cs_constraints: usize,
  public_inputs: Vec<PublicInput>,
  witnesses: Vec<WitnessInput>,
  circuit_hash: String,
  verifier_pact: String,
  vk_hash: String,
  acir: JsonValue,
}

#[derive(Serialize)]
struct KadenaZkCompileOutput {
  module_name: String,
  circuits: Vec<KadenaZkCircuitOutput>,
  diagnostics: Vec<JsonValue>,
}

#[derive(Serialize)]
struct ProveJsonOutput {
  proof_b64: String,
  pact_literal: String,
  public_inputs: Vec<String>,
}

#[derive(Default)]
struct RawCircuitArtifacts {
  circuit_json: Option<String>,
  acir_json: Option<String>,
  verifier_pact: Option<String>,
  vk_bytes: Option<Vec<u8>>,
}

fn find_artifact_bytes<'a>(artifacts: &'a [Artifact], suffix: &str) -> Result<&'a [u8], String> {
  let art = artifacts
    .iter()
    .find(|a| a.path.ends_with(suffix))
    .ok_or_else(|| format!("missing expected compiler artifact ending with `{suffix}`"))?;
  match &art.content {
    ArtifactContent::Binary(bytes) => Ok(bytes.as_slice()),
    ArtifactContent::Text(text) => Ok(text.as_bytes()),
  }
}

fn find_artifact_text<'a>(artifacts: &'a [Artifact], suffix: &str) -> Result<&'a str, String> {
  let art = artifacts
    .iter()
    .find(|a| a.path.ends_with(suffix))
    .ok_or_else(|| format!("missing expected compiler artifact ending with `{suffix}`"))?;
  match &art.content {
    ArtifactContent::Text(text) => Ok(text.as_str()),
    ArtifactContent::Binary(_) => Err(format!("expected text artifact for `{}`", art.path)),
  }
}

/// Compiles Pact 5 source through [`MidnightBackend`] into Moonproof IR v3
/// CBOR, `contract-info.json`, `contract-manifest.json`, summary stats, and
/// diagnostics encoded as a JSON string.
///
/// # Errors
///
/// Returns an error string if parsing, lowering, target validation, taint
/// analysis, or Midnight IR compilation fails.
#[wasm_bindgen]
pub fn compile_midnight(source: &str) -> Result<String, String> {
  let (module, meta, meta_diags) = parse_module_from_source(source)?;
  let backend = MidnightBackend::new();
  let artifacts = backend
    .compile(&module, &meta, &CompileContext::default())
    .map_err(|diags| format_diagnostics(&diags))?;

  let cbor_bytes = find_artifact_bytes(&artifacts, "/compiler/runtime-ir.cbor")?;
  let contract_info_str = find_artifact_text(&artifacts, "/compiler/contract-info.json")?;
  let contract_manifest_str = find_artifact_text(&artifacts, "/compiler/contract-manifest.json")?;

  let contract_info: JsonValue =
    serde_json::from_str(contract_info_str).map_err(|err| format!("failed to parse contract-info.json: {err}"))?;
  let contract_manifest: JsonValue = serde_json::from_str(contract_manifest_str)
    .map_err(|err| format!("failed to parse contract-manifest.json: {err}"))?;

  let stats = MidnightStats {
    circuits: contract_info
      .get("circuits")
      .and_then(JsonValue::as_array)
      .map_or(0, Vec::len),
    witnesses: contract_info
      .get("witnesses")
      .and_then(JsonValue::as_array)
      .map_or(0, Vec::len),
    ledger_fields: contract_info
      .get("ledger")
      .and_then(JsonValue::as_array)
      .map_or(0, Vec::len),
  };

  let diagnostics = collect_non_error_diagnostics(&module, &meta, backend.profile(), &meta_diags);
  let output = MidnightCompileOutput {
    module_name: module.name.to_string(),
    runtime_ir_cbor_b64: BASE64_STANDARD.encode(cbor_bytes),
    contract_info,
    contract_manifest,
    stats,
    diagnostics,
  };

  serde_json::to_string(&output).map_err(|err| format!("failed to serialize Midnight output JSON: {err}"))
}

/// Lowers `@model [(zk)]` functions in `source` through `kda-pact-zk-ir` and
/// [`KadenaZkBackend`], returning JSON with per-circuit metrics, R1CS
/// constraint counts, pure-Pact verifier source, verifying key hashes, ACIR,
/// and diagnostics.
///
/// # Errors
///
/// Returns an error string if parsing, lowering, validation, taint analysis,
/// R1CS export, or BN254 Groth16 setup fails.
#[wasm_bindgen]
pub fn compile_kadena_zk(source: &str) -> Result<String, String> {
  let (module, meta, meta_diags) = parse_module_from_source(source)?;
  let backend = KadenaZkBackend::new();
  let artifacts = backend
    .compile(&module, &meta, &CompileContext::default())
    .map_err(|diags| format_diagnostics(&diags))?;

  let mut grouped: BTreeMap<String, RawCircuitArtifacts> = BTreeMap::new();
  for artifact in artifacts {
    let Some(rel) = artifact.path.strip_prefix("artifacts/") else {
      continue;
    };
    if let Some(fn_name) = rel.strip_suffix(".circuit.json") {
      if let ArtifactContent::Text(text) = artifact.content {
        grouped.entry(fn_name.to_owned()).or_default().circuit_json = Some(text);
      }
    } else if let Some(fn_name) = rel.strip_suffix(".acir.json") {
      if let ArtifactContent::Text(text) = artifact.content {
        grouped.entry(fn_name.to_owned()).or_default().acir_json = Some(text);
      }
    } else if let Some(fn_name) = rel.strip_suffix("-verifier.pact") {
      if let ArtifactContent::Text(text) = artifact.content {
        grouped.entry(fn_name.to_owned()).or_default().verifier_pact = Some(text);
      }
    } else if let Some(fn_name) = rel.strip_suffix(".vk.bin")
      && let ArtifactContent::Binary(bytes) = artifact.content
    {
      grouped.entry(fn_name.to_owned()).or_default().vk_bytes = Some(bytes);
    }
  }

  let mut circuits = Vec::with_capacity(grouped.len());
  for (fn_name, raw) in grouped {
    let circuit_json = raw
      .circuit_json
      .ok_or_else(|| format!("missing CircuitIr artifact for `{fn_name}`"))?;
    let acir_json = raw
      .acir_json
      .ok_or_else(|| format!("missing ACIR artifact for `{fn_name}`"))?;
    let verifier_pact = raw
      .verifier_pact
      .ok_or_else(|| format!("missing Pact verifier artifact for `{fn_name}`"))?;
    let vk_bytes = raw
      .vk_bytes
      .ok_or_else(|| format!("missing verifying key artifact for `{fn_name}`"))?;

    let circuit: CircuitIr = serde_json::from_str(&circuit_json)
      .map_err(|err| format!("failed to parse CircuitIr JSON for `{fn_name}`: {err}"))?;
    let acir: JsonValue =
      serde_json::from_str(&acir_json).map_err(|err| format!("failed to parse ACIR JSON for `{fn_name}`: {err}"))?;
    let r1cs = export_r1cs(&circuit).map_err(|err| format!("R1CS export failed for `{fn_name}`: {err}"))?;
    let vk_hash = VerifyingKeyBytes::from_bytes(vk_bytes).vk_hash();
    let circuit_hash = hex_encode(&circuit.circuit_hash());

    circuits.push(KadenaZkCircuitOutput {
      name: fn_name,
      gate_count: circuit.gates.len(),
      r1cs_constraints: r1cs.constraints.len(),
      public_inputs: circuit.public_inputs,
      witnesses: circuit.witnesses,
      circuit_hash,
      verifier_pact,
      vk_hash,
      acir,
    });
  }

  let diagnostics = collect_non_error_diagnostics(&module, &meta, backend.profile(), &meta_diags);
  let output = KadenaZkCompileOutput {
    module_name: module.name.to_string(),
    circuits,
    diagnostics,
  };

  serde_json::to_string(&output).map_err(|err| format!("failed to serialize Kadena ZK output JSON: {err}"))
}

/// Emits a self-contained SMT-LIB2 Picus uniqueness audit script for `fn_name`
/// in `source` using [`emit_circuit_audit_smtlib`].
///
/// Pure Rust and 100% browser-native with no external solver process required.
///
/// # Errors
///
/// Returns an error string if parsing, lowering, circuit translation, or
/// SMT-LIB2 validation fails (including trivial constant-output circuits).
#[wasm_bindgen]
pub fn emit_zk_audit_smtlib(source: &str, fn_name: &str) -> Result<String, String> {
  let (module, meta, _) = parse_module_from_source(source)?;
  let circuit =
    lower_function(&module, &meta, fn_name, FieldKind::Bn254Fr).map_err(|diags| format_diagnostics(&diags))?;
  emit_circuit_audit_smtlib(&circuit, true).map_err(|err| err.to_string())
}

/// Stateful BN254 Groth16 prover handle caching the lowered circuit, R1CS
/// constraint system, and setup keys in WASM memory.
#[wasm_bindgen]
pub struct Groth16Prover {
  circuit: CircuitIr,
  r1cs: R1csSystem,
  keys: Groth16Keys,
}

#[wasm_bindgen]
impl Groth16Prover {
  /// Lowers `fn_name` from Pact 5 `source` into a BN254 R1CS circuit and runs
  /// Groth16 circuit-specific setup once using [`Getrandom03Rng`], caching the
  /// proving and verifying keys in WASM memory.
  ///
  /// # Errors
  ///
  /// Returns an error string if parsing, lowering, target/taint validation,
  /// R1CS export, or BN254 Groth16 setup fails.
  #[wasm_bindgen(constructor)]
  pub fn new(source: &str, fn_name: &str) -> Result<Groth16Prover, String> {
    let (module, meta, _) = parse_module_from_source(source)?;
    let profile = kadena_zk_profile();

    let mut errors: Vec<TargetDiagnostic> = validate_module_for_target(&module, &meta, &profile)
      .into_iter()
      .filter(|d| d.severity == DiagnosticSeverity::Error)
      .collect();
    if meta.zk_system == Some(ZkSystem::MidnightPlonk) {
      errors.push(
        TargetDiagnostic::error(
          kda_pact_target::DIAG_TARGET_INCOMPATIBLE,
          format!(
            "module `{}` declares `(zk-system \"midnight-plonk\")` which is incompatible with BN254 Groth16",
            module.name
          ),
        )
        .with_span(module.span.clone()),
      );
    }
    errors.extend(
      analyze_taint(&module, &meta, &profile)
        .into_iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error),
    );
    if !errors.is_empty() {
      return Err(format_diagnostics(&errors));
    }

    let circuit =
      lower_function(&module, &meta, fn_name, FieldKind::Bn254Fr).map_err(|diags| format_diagnostics(&diags))?;
    let r1cs = export_r1cs(&circuit).map_err(|err| err.to_string())?;
    let mut rng = Getrandom03Rng::new();
    let keys = setup(&r1cs, &mut rng).map_err(|err| err.to_string())?;

    Ok(Self { circuit, r1cs, keys })
  }

  /// Returns the canonical compressed BN254 Groth16 verifying key bytes.
  #[wasm_bindgen]
  #[must_use]
  pub fn vk_bytes(&self) -> Vec<u8> {
    self.keys.vk.as_bytes().to_vec()
  }

  /// Returns the canonical unpadded base64url Blake2b-256 verifying key hash.
  #[wasm_bindgen]
  #[must_use]
  pub fn vk_hash(&self) -> String {
    self.keys.vk_hash.clone()
  }

  /// Emits a hardened pure-Pact 5.4.1 BN254 Groth16 verifier module for this
  /// circuit's verifying key.
  ///
  /// # Errors
  ///
  /// Returns an error string if `module_name` is not a valid Pact identifier
  /// or verifier codegen fails.
  #[wasm_bindgen]
  pub fn verifier_pact(&self, module_name: &str) -> Result<String, String> {
    let body = emit_pact_groth16_verifier(
      module_name,
      "GOVERNANCE",
      &self.keys.vk_coords,
      self.keys.public_input_count,
    )
    .map_err(|err| err.to_string())?;
    Ok(format!("{SINGLE_PARTY_SETUP_WARNING}{body}"))
  }

  /// Synthesizes the R1CS witness from `public_json` and `witness_json` objects
  /// and generates a real BN254 Groth16 proof in WASM, returning JSON
  /// `{ proof_b64, pact_literal, public_inputs }`.
  ///
  /// # Errors
  ///
  /// Returns an error string if either JSON input is malformed, circuit
  /// evaluation or constraint satisfaction fails, or Groth16 proving fails.
  #[wasm_bindgen]
  pub fn prove_json(&self, public_json: &str, witness_json: &str) -> Result<String, String> {
    let pub_vals = parse_input_map(public_json, "public inputs")?;
    let priv_vals = parse_input_map(witness_json, "witness")?;

    let witness = compute_r1cs_witness(&self.circuit, &pub_vals, &priv_vals).map_err(|err| err.to_string())?;
    let mut rng = Getrandom03Rng::new();
    let bundle = prove(&self.r1cs, &witness, &self.keys.pk, &mut rng).map_err(|err| err.to_string())?;

    let out = ProveJsonOutput {
      proof_b64: BASE64_STANDARD.encode(bundle.proof.as_bytes()),
      pact_literal: bundle.proof_coords.to_pact_literal(),
      public_inputs: bundle.public_inputs,
    };

    serde_json::to_string(&out).map_err(|err| format!("failed to serialize proof bundle JSON: {err}"))
  }

  /// Verifies 128-byte compressed Groth16 proof bytes against `public_json`
  /// (either the `public_inputs` JSON array returned by [`Self::prove_json`] or
  /// a named JSON object of public inputs) via [`verify_native`].
  ///
  /// # Errors
  ///
  /// Returns an error string if `public_json` is malformed, proof bytes are
  /// invalid, or any public input is outside canonical `[0, BN254_FR)`.
  #[wasm_bindgen]
  pub fn verify_proof(&self, proof_bytes: &[u8], public_json: &str) -> Result<bool, String> {
    let public_inputs = parse_verify_public_inputs(&self.circuit, public_json)?;
    let proof = Groth16ProofBytes::from_bytes(proof_bytes.to_vec());
    verify_native(&self.keys.vk, &proof, &public_inputs).map_err(|err| err.to_string())
  }
}

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;

  use base64::Engine as _;
  use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
  use kda_pact_num::Integer;
  use kda_pact_zk_ir::{CircuitIr, FieldKind, Gate};
  use serde_json::Value as JsonValue;

  use super::{Groth16Prover, compile_kadena_zk, compile_midnight, emit_zk_audit_smtlib};

  const MIDNIGHT_VOTE_SRC: &str = r#"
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

  const POSEIDON_PREIMAGE_SRC: &str = r#"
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

  const AUDITABLE_POSEIDON_SRC: &str = r#"
    (module poseidon-commit GOVERNANCE
      @model [(target "kadena-zk") (zk-system "groth16-bn254")]

      (defcap GOVERNANCE () true)

      (defun compute-commitment:integer (secret:integer amount:integer)
        @model [(zk) (public secret amount)]
        (hash-poseidon secret amount))
    )
  "#;

  fn eval_poseidon_pair(a: Integer, b: Integer) -> Integer {
    let mut circuit = CircuitIr::new("poseidon-eval", FieldKind::Bn254Fr);
    let wa = circuit.add_public_input("a", None);
    let wb = circuit.add_public_input("b", None);
    let out = circuit.alloc_wire();
    circuit.push_gate(Gate::PoseidonHash {
      out,
      inputs: vec![wa, wb],
    });
    circuit.outputs.push(out);

    let mut pub_vals = BTreeMap::new();
    pub_vals.insert("a".to_owned(), a);
    pub_vals.insert("b".to_owned(), b);
    let outputs = match circuit.evaluate_witness(&pub_vals, &BTreeMap::new()) {
      Ok(vals) => vals,
      Err(err) => panic!("Poseidon evaluation failed: {err}"),
    };
    match outputs.into_iter().next() {
      Some(val) => val,
      None => panic!("expected one Poseidon output"),
    }
  }

  #[test]
  fn compile_midnight_returns_valid_cbor_and_manifest() {
    let raw = match compile_midnight(MIDNIGHT_VOTE_SRC) {
      Ok(json) => json,
      Err(err) => panic!("compile_midnight failed: {err}"),
    };
    let parsed: JsonValue = match serde_json::from_str(&raw) {
      Ok(val) => val,
      Err(err) => panic!("invalid JSON returned by compile_midnight: {err}"),
    };

    assert_eq!(parsed["module_name"], "private-vote");
    let Some(cbor_b64) = parsed["runtime_ir_cbor_b64"].as_str() else {
      panic!("missing runtime_ir_cbor_b64 string");
    };
    let cbor_bytes = match BASE64_STANDARD.decode(cbor_b64) {
      Ok(bytes) => bytes,
      Err(err) => panic!("invalid base64 in runtime_ir_cbor_b64: {err}"),
    };
    assert!(!cbor_bytes.is_empty(), "decoded runtime-ir.cbor must not be empty");

    assert_eq!(parsed["contract_manifest"]["manifest-version"], "1");
    assert_eq!(
      parsed["contract_manifest"]["compiler"]["runtime-ir.cbor"]["size"].as_u64(),
      u64::try_from(cbor_bytes.len()).ok()
    );
    assert!(parsed["contract_info"]["circuits"].is_array());
    assert_eq!(parsed["stats"]["circuits"], 1);
    assert!(parsed["stats"]["witnesses"].as_u64().unwrap_or(0) >= 3);
    assert_eq!(parsed["stats"]["ledger_fields"], 3);
    assert!(parsed["diagnostics"].is_array());
  }

  #[test]
  fn compile_kadena_zk_returns_circuit_summary_and_verifier() {
    let raw = match compile_kadena_zk(POSEIDON_PREIMAGE_SRC) {
      Ok(json) => json,
      Err(err) => panic!("compile_kadena_zk failed: {err}"),
    };
    let parsed: JsonValue = match serde_json::from_str(&raw) {
      Ok(val) => val,
      Err(err) => panic!("invalid JSON returned by compile_kadena_zk: {err}"),
    };

    assert_eq!(parsed["module_name"], "poseidon-preimage");
    let Some(circuits) = parsed["circuits"].as_array() else {
      panic!("expected circuits array");
    };
    assert_eq!(circuits.len(), 1);
    let circuit = &circuits[0];
    assert_eq!(circuit["name"], "prove-preimage");
    assert!(circuit["gate_count"].as_u64().unwrap_or(0) > 0);
    assert!(circuit["r1cs_constraints"].as_u64().unwrap_or(0) > 0);
    assert_eq!(circuit["public_inputs"].as_array().map(Vec::len), Some(1));
    assert_eq!(circuit["witnesses"].as_array().map(Vec::len), Some(2));
    assert_eq!(circuit["circuit_hash"].as_str().map(str::len), Some(64));
    assert!(
      circuit["verifier_pact"]
        .as_str()
        .is_some_and(|s| s.contains("(module poseidon-preimage-prove-preimage-verifier") && s.contains("pairing-check"))
    );
    assert!(circuit["vk_hash"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(circuit["acir"]["format"], "acir-v1");
    assert!(parsed["diagnostics"].is_array());
  }

  #[test]
  fn emit_zk_audit_smtlib_emits_smtlib2_script() {
    let smt = match emit_zk_audit_smtlib(AUDITABLE_POSEIDON_SRC, "compute-commitment") {
      Ok(script) => script,
      Err(err) => panic!("emit_zk_audit_smtlib failed: {err}"),
    };
    assert!(smt.contains("(set-logic"), "expected SMT-LIB2 logic header:\n{smt}");
    assert!(smt.contains("poseidon_2"), "expected Poseidon UF declaration:\n{smt}");
    assert!(smt.contains("(check-sat)"), "expected (check-sat):\n{smt}");

    // Trivial constant-output assertion circuit must not emit a vacuous UNSAT script.
    assert!(emit_zk_audit_smtlib(POSEIDON_PREIMAGE_SRC, "prove-preimage").is_err());
  }

  #[test]
  fn groth16_prover_poseidon_preimage_prove_and_verify() {
    let prover = match Groth16Prover::new(POSEIDON_PREIMAGE_SRC, "prove-preimage") {
      Ok(p) => p,
      Err(err) => panic!("Groth16Prover::new failed: {err}"),
    };

    assert_ne!(prover.vk_bytes().len(), 0);
    assert_ne!(prover.vk_hash(), "");

    let verifier = match prover.verifier_pact("preimage-verifier") {
      Ok(src) => src,
      Err(err) => panic!("verifier_pact failed: {err}"),
    };
    assert!(verifier.contains("(module preimage-verifier GOVERNANCE"));
    assert!(verifier.contains("verify-proof"));
    assert!(verifier.contains("enforce-proof"));
    assert!(verifier.contains("pairing-check"));

    let secret = Integer::from(9_876_543_210_i64);
    let amount = Integer::from(42_000_i64);
    let commitment = eval_poseidon_pair(secret.clone(), amount.clone());

    let public_obj_json = format!(r#"{{"commitment":"{commitment}"}}"#);
    let witness_obj_json = format!(r#"{{"secret":"{secret}","amount":"{amount}"}}"#);

    let proof_json_str = match prover.prove_json(&public_obj_json, &witness_obj_json) {
      Ok(json) => json,
      Err(err) => panic!("prove_json failed: {err}"),
    };
    let proof_json: JsonValue = match serde_json::from_str(&proof_json_str) {
      Ok(val) => val,
      Err(err) => panic!("invalid JSON from prove_json: {err}"),
    };

    let Some(proof_b64) = proof_json["proof_b64"].as_str() else {
      panic!("missing proof_b64");
    };
    let proof_bytes = match BASE64_STANDARD.decode(proof_b64) {
      Ok(bytes) => bytes,
      Err(err) => panic!("invalid base64 in proof_b64: {err}"),
    };
    assert_eq!(
      proof_bytes.len(),
      128,
      "compressed BN254 Groth16 proof must be 128 bytes"
    );

    assert!(
      proof_json["pact_literal"]
        .as_str()
        .is_some_and(|s| s.contains("'a:") && s.contains("'b:") && s.contains("'c:"))
    );

    let public_array_json = match serde_json::to_string(&proof_json["public_inputs"]) {
      Ok(s) => s,
      Err(err) => panic!("failed to re-encode public_inputs: {err}"),
    };
    assert_eq!(prover.verify_proof(&proof_bytes, &public_array_json), Ok(true));
    assert_eq!(prover.verify_proof(&proof_bytes, &public_obj_json), Ok(true));

    let tampered_commitment = &commitment + &Integer::ONE;
    let tampered_array_json = format!(r#"["{tampered_commitment}","1"]"#);
    assert_eq!(prover.verify_proof(&proof_bytes, &tampered_array_json), Ok(false));

    let forged_output_json = format!(r#"["{commitment}","0"]"#);
    assert_eq!(prover.verify_proof(&proof_bytes, &forged_output_json), Ok(false));
  }

  #[test]
  fn extended_sugared_contracts_compile_for_midnight_and_kadena_zk() {
    let midnight_sugared = r#"
      (module sugared-counter GOVERNANCE
        @model [(target 'midnight) (zk-system 'midnight-plonk)]

        (defcap GOVERNANCE () true)

        (defledger tally:counter)
        (defledger admin:(cell u64))

        (definit (initial:u64)
          (ledger.set admin initial)
          (ledger.inc tally 1))

        (defcircuit bump:bool (limit:u64 (witness delta:u64))
          (enforce (<= delta limit) "delta exceeds limit")
          (zk.checkpoint)
          (let ((pub-delta (zk.disclose delta)))
            (ledger.inc tally pub-delta)
            true))
      )
    "#;

    let mid_raw = match compile_midnight(midnight_sugared) {
      Ok(json) => json,
      Err(err) => panic!("compile_midnight failed on sugared contract: {err}"),
    };
    let mid_json: JsonValue = match serde_json::from_str(&mid_raw) {
      Ok(v) => v,
      Err(err) => panic!("invalid JSON from compile_midnight: {err}"),
    };
    assert_eq!(mid_json["module_name"], "sugared-counter");
    assert!(mid_json["stats"]["circuits"].as_u64().unwrap_or(0) >= 1);
    assert_eq!(mid_json["stats"]["ledger_fields"], 2);

    let kadena_zk_sugared = r#"
      (module sugared-zk GOVERNANCE
        @model [(target "kadena-zk") (zk-system "groth16-bn254")]

        (defcap GOVERNANCE () true)

        (defledger tally:counter)

        (definit (start:u64)
          (ledger.inc tally start))

        (defcircuit prove-sum:u64 (limit:u64 (witness secret:u64 bonus:u64))
          (let ((total (+ secret bonus)))
            (enforce (<= total limit) "exceeds limit")
            (zk.disclose (- limit total))))
      )
    "#;

    let zk_raw = match compile_kadena_zk(kadena_zk_sugared) {
      Ok(json) => json,
      Err(err) => panic!("compile_kadena_zk failed on sugared contract: {err}"),
    };
    let zk_json: JsonValue = match serde_json::from_str(&zk_raw) {
      Ok(v) => v,
      Err(err) => panic!("invalid JSON from compile_kadena_zk: {err}"),
    };
    assert_eq!(zk_json["module_name"], "sugared-zk");
    let Some(circuits) = zk_json["circuits"].as_array() else {
      panic!("expected circuits array in compile_kadena_zk output");
    };
    assert_eq!(circuits.len(), 1);
    assert_eq!(circuits[0]["name"], "prove-sum");
    assert_eq!(circuits[0]["public_inputs"].as_array().map(Vec::len), Some(1));
    assert_eq!(circuits[0]["witnesses"].as_array().map(Vec::len), Some(2));
    assert!(
      circuits[0]["verifier_pact"]
        .as_str()
        .is_some_and(|s| s.contains("pairing-check"))
    );
  }
}

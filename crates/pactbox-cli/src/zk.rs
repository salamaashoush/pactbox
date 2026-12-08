//! `pact zk`: BN254 Groth16 zero-knowledge circuit compilation, setup,
//! proving, verification, and compositional Picus SMT uniqueness auditing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Args, Subcommand, ValueEnum};
use pactbox_crypto::{decode_base16, decode_base64url, encode_base16};
use pactbox_ir::{Def, LowerOptions, Module};
use pactbox_num::Integer;
use pactbox_packages::PackageHost;
use pactbox_repl::check::{CheckOptions, Disk, Host, Severity, ZkStdlibMode, analyze_with_target};
use pactbox_target::{ModuleMeta, TargetDiagnostic, TargetId};
use pactbox_value::ModuleName;
use pactbox_verify::ff_audit::{AuditError, AuditOutcome, try_emit_uniqueness_smtlib};
use pactbox_verify::{SolverConfig, SolverKind, probe_cvc5_cocoa};
use pactbox_zk_ir::{
  CircuitIr, FieldKind, export_acir_json, export_r1cs, lower_function, lower_zk_module, synthesize_r1cs_witness,
};
use pactbox_zk_kadena::{
  Getrandom03Rng, Groth16ProofBytes, ProvingKeyBytes, VerifyingKeyBytes, audit_circuit, audit_witness_uniqueness,
  circuit_to_witness_ff_system, emit_circuit_audit_smtlib, emit_pact_groth16_verifier, prove, setup, verify_native,
};
use serde_json::{Value, json};

use crate::check::{format_target_diagnostic, human};
use crate::style::Style;
use crate::ui;

#[derive(Subcommand)]
pub(crate) enum ZkCommand {
  /// Lower `@model [(zk)]` functions to `CircuitIr`, ACIR JSON, and R1CS stats.
  Compile(CompileArgs),
  /// Generate BN254 Groth16 proving/verifying keys, `vk-hash`, and a hardened
  /// pure-Pact verifier module.
  Setup(SetupArgs),
  /// Generate a real BN254 Groth16 proof JSON bundle for a `@model [(zk)]`
  /// function.
  Prove(ProveArgs),
  /// Verify a compressed BN254 Groth16 proof JSON against a `.vk.bin` key.
  Verify(VerifyArgs),
  /// Run compositional Picus SMT uniqueness auditing on `@model [(zk)]`
  /// circuits (`UNIQUE` / `UNDERCONSTRAINED` / `UNKNOWN`).
  Audit(AuditArgs),
}

#[derive(Args)]
pub(crate) struct CompileArgs {
  /// Pact source file containing `@model [(zk)]` functions.
  file: PathBuf,

  /// Compile only this function name.
  #[arg(long = "fn", value_name = "NAME")]
  function: Option<String>,

  /// Optional directory to write `.circuit.json`, `.acir.json`, and `.r1cs.json`.
  #[arg(short, long, value_name = "DIR")]
  out: Option<PathBuf>,

  /// Emit a machine-readable JSON compilation report.
  #[arg(long)]
  json: bool,
}

#[derive(Args)]
pub(crate) struct SetupArgs {
  /// Pact source file containing `@model [(zk)]` functions.
  file: PathBuf,

  /// Run setup only for this function name.
  #[arg(long = "fn", value_name = "NAME")]
  function: Option<String>,

  /// Directory to write `.pk.bin`, `.vk.bin`, `.vk-hash`, and `-verifier.pact`.
  #[arg(short, long, value_name = "DIR", default_value = "artifacts")]
  out: PathBuf,

  /// Emit a machine-readable JSON setup report.
  #[arg(long)]
  json: bool,
}

#[derive(Args)]
pub(crate) struct ProveArgs {
  /// Pact source file containing the `@model [(zk)]` function.
  file: PathBuf,

  /// Name of the `@model [(zk)]` function to prove.
  #[arg(long = "fn", value_name = "NAME")]
  function: String,

  /// Path to the compressed BN254 Groth16 proving key (`.pk.bin`).
  #[arg(long, value_name = "PATH")]
  pk: PathBuf,

  /// Public inputs as an inline JSON object or a path to a JSON file.
  #[arg(long, value_name = "JSON")]
  public: String,

  /// Private witness inputs as an inline JSON object or a path to a JSON file.
  #[arg(long, value_name = "JSON")]
  witness: String,

  /// Optional output path for the generated proof JSON (defaults to stdout).
  #[arg(short, long, value_name = "PATH")]
  out: Option<PathBuf>,
}

#[derive(Args)]
pub(crate) struct VerifyArgs {
  /// Path to the canonical compressed verifying key (`.vk.bin`).
  #[arg(long, value_name = "PATH")]
  vk: PathBuf,

  /// Path to the proof JSON file produced by `pact zk prove`.
  #[arg(long, value_name = "PATH")]
  proof: PathBuf,

  /// Emit a machine-readable JSON verification report.
  #[arg(long)]
  json: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum AuditSolver {
  Auto,
  Cvc5,
  Z3,
}

#[derive(Args)]
pub(crate) struct AuditArgs {
  /// Pact source file containing `@model [(zk)]` functions.
  file: PathBuf,

  /// Audit only this function name.
  #[arg(long = "fn", value_name = "NAME")]
  function: Option<String>,

  /// SMT solver backend (`auto`, `cvc5`, or `z3`).
  #[arg(long, value_enum, default_value_t = AuditSolver::Auto)]
  solver: AuditSolver,

  /// Emit the self-contained SMT-LIB2 uniqueness query without invoking a solver.
  #[arg(long)]
  smtlib: bool,

  /// Emit a machine-readable JSON audit report.
  #[arg(long, conflicts_with = "smtlib")]
  json: bool,
}

struct LoweredCircuit {
  module_name: ModuleName,
  fn_name: String,
  circuit: CircuitIr,
}

pub(crate) fn run(command: &ZkCommand, style: Style) -> ExitCode {
  match command {
    ZkCommand::Compile(args) => run_compile(args, style),
    ZkCommand::Setup(args) => run_setup(args, style),
    ZkCommand::Prove(args) => run_prove(args, style),
    ZkCommand::Verify(args) => run_verify(args, style),
    ZkCommand::Audit(args) => run_audit(args, style),
  }
}

fn load_circuits(file: &Path, fn_filter: Option<&str>, style: Style) -> Result<Vec<LoweredCircuit>, ExitCode> {
  let file_display = file.to_string_lossy().into_owned();
  let source = match std::fs::read_to_string(file) {
    Ok(text) => text,
    Err(e) => {
      eprintln!("pact zk: {file_display}: {e}");
      return Err(ExitCode::FAILURE);
    },
  };

  let packages = match crate::package::locked_here().map(|r| PackageHost::new(&r)).transpose() {
    Ok(p) => p,
    Err(e) => {
      eprintln!("pact zk: packages: {e}");
      None
    },
  };
  let host: &dyn Host = packages.as_ref().map_or(&Disk, |p| p);
  let options = CheckOptions {
    target: TargetId::kadena_zk(),
    lower: LowerOptions::extended(),
    zk_stdlib: false,
    zk_stdlib_mode: Some(ZkStdlibMode::Enabled),
  };
  let checked = analyze_with_target(&file_display, &source, host, None, &options);

  if checked
    .analysis
    .diagnostics
    .iter()
    .any(|d| d.severity == Severity::Error)
  {
    let err_style = style.for_stderr();
    for d in &checked.analysis.diagnostics {
      eprintln!("{}", human(&file_display, d, err_style));
    }
    return Err(ExitCode::FAILURE);
  }

  let modules = checked.lowered_modules();

  if modules.is_empty() {
    eprintln!("pact zk: {file_display}: no module definition found");
    return Err(ExitCode::FAILURE);
  }

  lower_selected_circuits(&modules, &file_display, fn_filter, style)
}

fn lower_selected_circuits(
  modules: &[(Arc<Module>, ModuleMeta)],
  file_display: &str,
  fn_filter: Option<&str>,
  style: Style,
) -> Result<Vec<LoweredCircuit>, ExitCode> {
  let mut lowered = Vec::new();
  let mut diags: Vec<TargetDiagnostic> = Vec::new();

  if let Some(target_fn) = fn_filter {
    let mut found = false;
    for (module, meta) in modules {
      let has_fn = module
        .defs
        .iter()
        .any(|d| matches!(d, Def::Defun(f) if f.spec.name.as_ref() == target_fn));
      if !has_fn {
        continue;
      }
      found = true;
      match lower_function(module, meta, target_fn, FieldKind::Bn254Fr) {
        Ok(circuit) => lowered.push(LoweredCircuit {
          module_name: module.name.clone(),
          fn_name: target_fn.to_owned(),
          circuit,
        }),
        Err(errs) => diags.extend(errs),
      }
    }
    if !found {
      eprintln!("pact zk: function `{target_fn}` not found in {file_display}");
      return Err(ExitCode::FAILURE);
    }
  } else {
    for (module, meta) in modules {
      match lower_zk_module(module, meta, FieldKind::Bn254Fr) {
        Ok(circuits) => {
          for (fn_name, circuit) in circuits {
            lowered.push(LoweredCircuit {
              module_name: module.name.clone(),
              fn_name,
              circuit,
            });
          }
        },
        Err(errs) => diags.extend(errs),
      }
    }
  }

  if !diags.is_empty() {
    let err_style = style.for_stderr();
    for d in &diags {
      eprintln!("{}", format_target_diagnostic(file_display, d, err_style));
    }
    return Err(ExitCode::FAILURE);
  }

  if lowered.is_empty() {
    eprintln!("pact zk: no `@model [(zk)]` functions found in {file_display}");
    return Err(ExitCode::FAILURE);
  }

  Ok(lowered)
}

fn write_file_checked(path: &Path, bytes: &[u8]) -> Result<(), String> {
  if let Some(parent) = path.parent()
    && !parent.as_os_str().is_empty()
  {
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
  }
  std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

struct CompiledStats {
  hash_hex: String,
  r1cs_vars: usize,
  r1cs_constraints: usize,
  r1cs_public_wires: usize,
  acir_opcodes: usize,
  written: Vec<PathBuf>,
}

fn emit_compile_circuit(item: &LoweredCircuit, stats: &CompiledStats, style: Style) {
  if style.is_rich_tty() {
    ui::print_header(&format!("ZK Compile {}.{}", item.module_name, item.fn_name));
    ui::print_kv("Field", &item.circuit.field.to_string(), 10);
    ui::print_kv("Hash", &ui::dim(&stats.hash_hex), 10);
    ui::print_kv(
      "Circuit",
      &format!(
        "{} wires, {} gates, {} public, {} witnesses, {} outputs",
        ui::number(&ui::format_int(u64::from(item.circuit.next_wire))),
        ui::number(&ui::format_int(u64::try_from(item.circuit.gates.len()).unwrap_or(0))),
        item.circuit.public_inputs.len(),
        item.circuit.witnesses.len(),
        item.circuit.outputs.len(),
      ),
      10,
    );
    ui::print_kv(
      "R1CS",
      &format!(
        "{} variables, {} constraints, {} public wires",
        ui::number(&ui::format_int(u64::try_from(stats.r1cs_vars).unwrap_or(0))),
        ui::number(&ui::format_int(u64::try_from(stats.r1cs_constraints).unwrap_or(0))),
        stats.r1cs_public_wires,
      ),
      10,
    );
    ui::print_kv(
      "ACIR",
      &format!(
        "{} opcodes",
        ui::number(&ui::format_int(u64::try_from(stats.acir_opcodes).unwrap_or(0)))
      ),
      10,
    );
    for path in &stats.written {
      ui::print_kv("Wrote", &ui::path(&ui::rel_path(path)), 10);
    }
    return;
  }

  crate::outln!(
    "{} {}.{} ({}) hash={}",
    style.pass("compiled"),
    item.module_name,
    item.fn_name,
    item.circuit.field,
    stats.hash_hex
  );
  crate::outln!(
    "  circuit: wires={} gates={} public={} witnesses={} outputs={}",
    item.circuit.next_wire,
    item.circuit.gates.len(),
    item.circuit.public_inputs.len(),
    item.circuit.witnesses.len(),
    item.circuit.outputs.len()
  );
  crate::outln!(
    "  r1cs:    variables={} constraints={} public_wires={}",
    stats.r1cs_vars,
    stats.r1cs_constraints,
    stats.r1cs_public_wires
  );
  crate::outln!("  acir:    opcodes={}", stats.acir_opcodes);
  for path in &stats.written {
    crate::outln!("  wrote {}", path.display());
  }
}

fn write_compile_artifacts<R: serde::Serialize>(
  out_dir: &Path,
  item: &LoweredCircuit,
  acir: &Value,
  r1cs: &R,
) -> Result<Vec<PathBuf>, String> {
  let circuit_json =
    serde_json::to_string_pretty(&item.circuit).map_err(|e| format!("failed to serialize circuit JSON: {e}"))?;
  let acir_json = serde_json::to_string_pretty(acir).map_err(|e| format!("failed to serialize ACIR JSON: {e}"))?;
  let r1cs_json = serde_json::to_string_pretty(r1cs).map_err(|e| format!("failed to serialize R1CS JSON: {e}"))?;

  let circuit_path = out_dir.join(format!("{}.circuit.json", item.fn_name));
  let acir_path = out_dir.join(format!("{}.acir.json", item.fn_name));
  let r1cs_path = out_dir.join(format!("{}.r1cs.json", item.fn_name));

  let mut written = Vec::with_capacity(3);
  for (path, content) in [
    (circuit_path, circuit_json.as_bytes()),
    (acir_path, acir_json.as_bytes()),
    (r1cs_path, r1cs_json.as_bytes()),
  ] {
    write_file_checked(&path, content)?;
    written.push(path);
  }
  Ok(written)
}

fn run_compile(args: &CompileArgs, style: Style) -> ExitCode {
  let circuits = match load_circuits(&args.file, args.function.as_deref(), style) {
    Ok(c) => c,
    Err(code) => return code,
  };

  let mut json_entries = Vec::with_capacity(circuits.len());
  for item in &circuits {
    let acir = match export_acir_json(&item.circuit) {
      Ok(v) => v,
      Err(e) => {
        eprintln!("pact zk compile: `{}` ACIR export failed: {e}", item.fn_name);
        return ExitCode::FAILURE;
      },
    };
    let r1cs = match export_r1cs(&item.circuit) {
      Ok(r) => r,
      Err(e) => {
        eprintln!("pact zk compile: `{}` R1CS export failed: {e}", item.fn_name);
        return ExitCode::FAILURE;
      },
    };
    let hash_hex = encode_base16(&item.circuit.circuit_hash());
    let acir_opcodes = acir.get("opcodes").and_then(Value::as_array).map_or(0, Vec::len);
    let written = match &args.out {
      Some(out_dir) => match write_compile_artifacts(out_dir, item, &acir, &r1cs) {
        Ok(w) => w,
        Err(e) => {
          eprintln!("pact zk compile: {e}");
          return ExitCode::FAILURE;
        },
      },
      None => Vec::new(),
    };
    let stats = CompiledStats {
      hash_hex,
      r1cs_vars: r1cs.num_variables,
      r1cs_constraints: r1cs.constraints.len(),
      r1cs_public_wires: r1cs.public_wires.len(),
      acir_opcodes,
      written,
    };

    if args.json {
      let artifacts: Vec<String> = stats.written.iter().map(|p| p.to_string_lossy().into_owned()).collect();
      json_entries.push(json!({
        "module": item.module_name.to_string(),
        "function": item.fn_name,
        "field": item.circuit.field.to_string(),
        "hash": stats.hash_hex,
        "circuit": {
          "wires": item.circuit.next_wire,
          "gates": item.circuit.gates.len(),
          "public_inputs": item.circuit.public_inputs.len(),
          "witnesses": item.circuit.witnesses.len(),
          "outputs": item.circuit.outputs.len(),
        },
        "r1cs": {
          "variables": stats.r1cs_vars,
          "constraints": stats.r1cs_constraints,
          "public_wires": stats.r1cs_public_wires,
        },
        "acir": { "opcodes": stats.acir_opcodes },
        "artifacts": artifacts,
      }));
    } else {
      emit_compile_circuit(item, &stats, style);
    }
  }

  if args.json {
    crate::outln!("{}", json!({ "ok": true, "circuits": json_entries }));
  }
  ExitCode::SUCCESS
}

fn emit_setup_circuit(
  item: &LoweredCircuit,
  constraints: usize,
  public_input_count: usize,
  vk_hash: &str,
  paths: (&Path, &Path, &Path),
  style: Style,
) {
  let (pk_path, vk_path, verifier_path) = paths;
  if style.is_rich_tty() {
    ui::print_header(&format!("ZK Setup {}.{}", item.module_name, item.fn_name));
    ui::print_kv(
      "Circuit",
      &format!(
        "{} constraints, {public_input_count} public inputs",
        ui::number(&ui::format_int(u64::try_from(constraints).unwrap_or(0)))
      ),
      10,
    );
    ui::print_kv("VK hash", &ui::cyan(vk_hash), 10);
    ui::print_kv("PK", &ui::path(&ui::rel_path(pk_path)), 10);
    ui::print_kv("VK", &ui::path(&ui::rel_path(vk_path)), 10);
    ui::print_kv("Verifier", &ui::path(&ui::rel_path(verifier_path)), 10);
    crate::outln!(
      "{}",
      ui::success(&format!("setup {}.{}", item.module_name, item.fn_name))
    );
  } else {
    crate::outln!(
      "{} setup {}.{} (constraints={constraints}, public_inputs={public_input_count})",
      style.pass("ok"),
      item.module_name,
      item.fn_name,
    );
    crate::outln!("  vk-hash:  {vk_hash}");
    crate::outln!("  pk:       {}", pk_path.display());
    crate::outln!("  vk:       {}", vk_path.display());
    crate::outln!("  verifier: {}", verifier_path.display());
  }
}

fn run_setup(args: &SetupArgs, style: Style) -> ExitCode {
  let circuits = match load_circuits(&args.file, args.function.as_deref(), style) {
    Ok(c) => c,
    Err(code) => return code,
  };

  let mut rng = Getrandom03Rng::new();
  let mut json_entries = Vec::with_capacity(circuits.len());
  for item in &circuits {
    let r1cs = match export_r1cs(&item.circuit) {
      Ok(r) => r,
      Err(e) => {
        eprintln!("pact zk setup: `{}` R1CS export failed: {e}", item.fn_name);
        return ExitCode::FAILURE;
      },
    };
    let keys = match setup(&r1cs, &mut rng) {
      Ok(k) => k,
      Err(e) => {
        eprintln!("pact zk setup: `{}` Groth16 setup failed: {e}", item.fn_name);
        return ExitCode::FAILURE;
      },
    };

    let verifier_module_name = format!("{}-{}-verifier", item.module_name.name, item.fn_name);
    let verifier_body = match emit_pact_groth16_verifier(
      &verifier_module_name,
      "GOVERNANCE",
      &keys.vk_coords,
      keys.public_input_count,
    ) {
      Ok(code) => code,
      Err(e) => {
        eprintln!("pact zk setup: `{}` verifier codegen failed: {e}", item.fn_name);
        return ExitCode::FAILURE;
      },
    };
    let verifier_pact = format!(
      ";; WARNING: SINGLE-PARTY LOCAL SETUP — generated using local OS entropy rather\n\
       ;; than a multi-party trusted-setup ceremony. Conduct an MPC ceremony before\n\
       ;; deploying this verifier to production.\n\n{verifier_body}"
    );

    let pk_path = args.out.join(format!("{}.pk.bin", item.fn_name));
    let vk_path = args.out.join(format!("{}.vk.bin", item.fn_name));
    let vk_hash_path = args.out.join(format!("{}.vk-hash", item.fn_name));
    let verifier_path = args.out.join(format!("{}-verifier.pact", item.fn_name));

    let vk_hash_line = format!("{}\n", keys.vk_hash);
    for (path, data) in [
      (&pk_path, keys.pk.as_bytes()),
      (&vk_path, keys.vk.as_bytes()),
      (&vk_hash_path, vk_hash_line.as_bytes()),
      (&verifier_path, verifier_pact.as_bytes()),
    ] {
      if let Err(e) = write_file_checked(path, data) {
        eprintln!("pact zk setup: {e}");
        return ExitCode::FAILURE;
      }
    }

    if args.json {
      json_entries.push(json!({
        "module": item.module_name.to_string(),
        "function": item.fn_name,
        "constraints": r1cs.constraints.len(),
        "public_inputs": keys.public_input_count,
        "vk_hash": keys.vk_hash,
        "pk": pk_path.to_string_lossy(),
        "vk": vk_path.to_string_lossy(),
        "vk_hash_file": vk_hash_path.to_string_lossy(),
        "verifier": verifier_path.to_string_lossy(),
      }));
    } else {
      emit_setup_circuit(
        item,
        r1cs.constraints.len(),
        keys.public_input_count,
        &keys.vk_hash,
        (&pk_path, &vk_path, &verifier_path),
        style,
      );
    }
  }

  if args.json {
    crate::outln!("{}", json!({ "ok": true, "circuits": json_entries }));
  }
  ExitCode::SUCCESS
}

fn parse_input_map(spec: &str, label: &str) -> Result<BTreeMap<String, Integer>, String> {
  let trimmed = spec.trim();
  let raw_json = if trimmed.starts_with('{') {
    trimmed.to_owned()
  } else {
    let path = Path::new(trimmed);
    if path.is_file() {
      std::fs::read_to_string(path).map_err(|e| format!("{label} file `{}`: {e}", path.display()))?
    } else {
      trimmed.to_owned()
    }
  };
  let value: Value = serde_json::from_str(&raw_json).map_err(|e| format!("invalid {label} JSON (`{spec}`): {e}"))?;
  let Some(obj) = value.as_object() else {
    return Err(format!(
      "expected {label} JSON to be an object mapping input names to integers"
    ));
  };
  let mut out = BTreeMap::new();
  for (key, val) in obj {
    let int =
      json_value_to_integer(val).ok_or_else(|| format!("invalid integer value for {label} input `{key}`: {val}"))?;
    out.insert(key.clone(), int);
  }
  Ok(out)
}

fn json_value_to_integer(val: &Value) -> Option<Integer> {
  match val {
    Value::String(s) => Integer::parse(s.trim()),
    Value::Number(n) => {
      if let Some(i) = n.as_i64() {
        Some(Integer::from(i))
      } else if let Some(u) = n.as_u64() {
        Integer::parse(&u.to_string())
      } else {
        None
      }
    },
    Value::Bool(b) => Some(if *b { Integer::ONE } else { Integer::ZERO }),
    _ => None,
  }
}

fn run_prove(args: &ProveArgs, style: Style) -> ExitCode {
  let circuits = match load_circuits(&args.file, Some(&args.function), style) {
    Ok(c) => c,
    Err(code) => return code,
  };
  let Some(item) = circuits.first() else {
    eprintln!("pact zk prove: function `{}` not found", args.function);
    return ExitCode::FAILURE;
  };

  let pub_vals = match parse_input_map(&args.public, "public") {
    Ok(m) => m,
    Err(e) => {
      eprintln!("pact zk prove: {e}");
      return ExitCode::FAILURE;
    },
  };
  let priv_vals = match parse_input_map(&args.witness, "witness") {
    Ok(m) => m,
    Err(e) => {
      eprintln!("pact zk prove: {e}");
      return ExitCode::FAILURE;
    },
  };

  let pk_bytes = match std::fs::read(&args.pk) {
    Ok(b) => ProvingKeyBytes::from_bytes(b),
    Err(e) => {
      eprintln!("pact zk prove: {}: {e}", args.pk.display());
      return ExitCode::FAILURE;
    },
  };

  let (r1cs, witness) = match synthesize_r1cs_witness(&item.circuit, &pub_vals, &priv_vals) {
    Ok(pair) => pair,
    Err(e) => {
      eprintln!("pact zk prove: witness synthesis failed: {e}");
      return ExitCode::FAILURE;
    },
  };

  let mut rng = Getrandom03Rng::new();
  let bundle = match prove(&r1cs, &witness, &pk_bytes, &mut rng) {
    Ok(b) => b,
    Err(e) => {
      eprintln!("pact zk prove: {e}");
      return ExitCode::FAILURE;
    },
  };

  let payload = json!({
    "function": item.fn_name,
    "proof_bytes": bundle.proof_base64url,
    "proof_coords": bundle.proof_coords,
    "pact_literal": bundle.proof_coords.to_pact_literal(),
    "public_inputs": bundle.public_inputs,
  });

  let formatted = match serde_json::to_string_pretty(&payload) {
    Ok(s) => s,
    Err(e) => {
      eprintln!("pact zk prove: failed to serialize proof JSON: {e}");
      return ExitCode::FAILURE;
    },
  };

  if let Some(out_path) = &args.out {
    if let Err(e) = write_file_checked(out_path, format!("{formatted}\n").as_bytes()) {
      eprintln!("pact zk prove: {e}");
      return ExitCode::FAILURE;
    }
    if style.is_rich_tty() {
      crate::outln!(
        "{}",
        ui::success(&format!(
          "proved {}.{} -> {}",
          item.module_name,
          item.fn_name,
          ui::path(&ui::rel_path(out_path))
        ))
      );
    } else {
      crate::outln!(
        "{} proved {}.{} -> {}",
        style.pass("ok"),
        item.module_name,
        item.fn_name,
        out_path.display()
      );
    }
  } else {
    crate::outln!("{formatted}");
  }

  ExitCode::SUCCESS
}

fn decode_proof_bytes(val: &Value) -> Result<Vec<u8>, String> {
  match val {
    Value::String(s) => {
      let trimmed = s.trim();
      if let Some(hex) = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X")) {
        return decode_base16(hex.as_bytes()).map_err(|e| format!("invalid hex proof_bytes: {e}"));
      }
      if trimmed.len() == 256 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return decode_base16(trimmed.as_bytes()).map_err(|e| format!("invalid hex proof_bytes: {e}"));
      }
      decode_base64url(trimmed.as_bytes()).map_err(|e| format!("invalid base64url proof_bytes: {e}"))
    },
    Value::Array(arr) => {
      let mut out = Vec::with_capacity(arr.len());
      for item in arr {
        let Some(n) = item.as_u64().and_then(|v| u8::try_from(v).ok()) else {
          return Err("proof_bytes array entries must be integers in 0..=255".to_owned());
        };
        out.push(n);
      }
      Ok(out)
    },
    _ => Err("expected `proof_bytes` to be a base64url string, hex string, or byte array".to_owned()),
  }
}

fn run_verify(args: &VerifyArgs, style: Style) -> ExitCode {
  let vk_bytes = match std::fs::read(&args.vk) {
    Ok(b) => VerifyingKeyBytes::from_bytes(b),
    Err(e) => {
      eprintln!("pact zk verify: {}: {e}", args.vk.display());
      return ExitCode::FAILURE;
    },
  };
  let proof_text = match std::fs::read_to_string(&args.proof) {
    Ok(t) => t,
    Err(e) => {
      eprintln!("pact zk verify: {}: {e}", args.proof.display());
      return ExitCode::FAILURE;
    },
  };
  let proof_json: Value = match serde_json::from_str(&proof_text) {
    Ok(v) => v,
    Err(e) => {
      eprintln!("pact zk verify: {}: invalid JSON: {e}", args.proof.display());
      return ExitCode::FAILURE;
    },
  };

  let Some(raw_proof) = proof_json
    .get("proof_bytes")
    .or_else(|| proof_json.get("proof_base64url"))
    .or_else(|| proof_json.get("proof"))
  else {
    eprintln!("pact zk verify: proof JSON is missing `proof_bytes`");
    return ExitCode::FAILURE;
  };
  let proof_bytes = match decode_proof_bytes(raw_proof) {
    Ok(b) => Groth16ProofBytes::from_bytes(b),
    Err(e) => {
      eprintln!("pact zk verify: {e}");
      return ExitCode::FAILURE;
    },
  };

  let Some(raw_inputs) = proof_json.get("public_inputs").and_then(Value::as_array) else {
    eprintln!("pact zk verify: proof JSON is missing `public_inputs` array");
    return ExitCode::FAILURE;
  };
  let mut public_inputs = Vec::with_capacity(raw_inputs.len());
  for (idx, val) in raw_inputs.iter().enumerate() {
    let Some(int) = json_value_to_integer(val) else {
      eprintln!("pact zk verify: invalid public_inputs[{idx}]: {val}");
      return ExitCode::FAILURE;
    };
    public_inputs.push(int);
  }

  match verify_native(&vk_bytes, &proof_bytes, &public_inputs) {
    Ok(valid) => {
      let vk_hash = vk_bytes.vk_hash();
      if args.json {
        crate::outln!(
          "{}",
          json!({
            "valid": valid,
            "vk_hash": vk_hash,
            "public_inputs": public_inputs.len(),
          })
        );
      } else if style.is_rich_tty() {
        ui::print_header("ZK Verify");
        ui::print_kv(
          "Status",
          &if valid { ui::green("VALID") } else { ui::red("INVALID") },
          14,
        );
        ui::print_kv("VK hash", &ui::dim(&vk_hash), 14);
        ui::print_kv("Public inputs", &public_inputs.len().to_string(), 14);
      } else {
        let status = if valid {
          style.pass("VALID")
        } else {
          style.fail("INVALID")
        };
        crate::outln!("{status} (vk-hash={vk_hash}, public_inputs={})", public_inputs.len());
      }
      if valid { ExitCode::SUCCESS } else { ExitCode::FAILURE }
    },
    Err(e) => {
      eprintln!("pact zk verify: {e}");
      ExitCode::FAILURE
    },
  }
}

fn run_audit(args: &AuditArgs, style: Style) -> ExitCode {
  let circuits = match load_circuits(&args.file, args.function.as_deref(), style) {
    Ok(c) => c,
    Err(code) => return code,
  };

  if args.smtlib {
    return emit_audit_smtlib(&circuits, args.solver);
  }

  let solver_kind = match args.solver {
    AuditSolver::Auto => None,
    AuditSolver::Cvc5 => Some(SolverKind::Cvc5),
    AuditSolver::Z3 => Some(SolverKind::Z3),
  };

  let mut all_unique = true;
  let mut solver_failed = false;
  let mut json_results = Vec::with_capacity(circuits.len());

  for item in &circuits {
    let (mode_label, outcome) = match audit_circuit(&item.circuit, solver_kind) {
      Ok(outcome) => ("output uniqueness", outcome),
      Err(AuditError::TrivialConstantOutputs) if !item.circuit.witnesses.is_empty() => {
        match audit_witness_uniqueness(&item.circuit, solver_kind) {
          Ok(outcome) => ("witness uniqueness", outcome),
          Err(AuditError::Solver(msg)) => {
            eprintln!("pact zk audit: `{}` solver error: {msg}", item.fn_name);
            solver_failed = true;
            continue;
          },
          Err(e) => {
            eprintln!("pact zk audit: `{}` audit error: {e}", item.fn_name);
            all_unique = false;
            continue;
          },
        }
      },
      Err(AuditError::Solver(msg)) => {
        eprintln!("pact zk audit: `{}` solver error: {msg}", item.fn_name);
        solver_failed = true;
        continue;
      },
      Err(e) => {
        eprintln!("pact zk audit: `{}` audit error: {e}", item.fn_name);
        all_unique = false;
        continue;
      },
    };

    if args.json {
      if !matches!(outcome, AuditOutcome::Unique) {
        all_unique = false;
      }
      json_results.push(audit_outcome_to_json(item, mode_label, &outcome));
    } else if !print_audit_outcome(item, mode_label, &outcome, style) {
      all_unique = false;
    }
  }

  if args.json {
    crate::outln!(
      "{}",
      json!({
        "ok": all_unique && !solver_failed,
        "results": json_results,
      })
    );
  }

  if solver_failed {
    ExitCode::from(2)
  } else if all_unique {
    ExitCode::SUCCESS
  } else {
    ExitCode::FAILURE
  }
}

fn emit_audit_smtlib(circuits: &[LoweredCircuit], solver: AuditSolver) -> ExitCode {
  let use_native_ff = match solver {
    AuditSolver::Cvc5 => true,
    AuditSolver::Z3 => false,
    AuditSolver::Auto => probe_cvc5_cocoa(&SolverConfig::cvc5()),
  };
  for (idx, item) in circuits.iter().enumerate() {
    if circuits.len() > 1 {
      if idx > 0 {
        crate::outln!();
      }
      crate::outln!("; function: {}.{}", item.module_name, item.fn_name);
    }
    let smtlib = match emit_circuit_audit_smtlib(&item.circuit, use_native_ff) {
      Ok(script) => script,
      Err(AuditError::TrivialConstantOutputs) if !item.circuit.witnesses.is_empty() => {
        match circuit_to_witness_ff_system(&item.circuit)
          .and_then(|sys| try_emit_uniqueness_smtlib(&sys, use_native_ff))
        {
          Ok(script) => script,
          Err(e) => {
            eprintln!("pact zk audit: `{}` SMT-LIB2 emission failed: {e}", item.fn_name);
            return ExitCode::FAILURE;
          },
        }
      },
      Err(e) => {
        eprintln!("pact zk audit: `{}` SMT-LIB2 emission failed: {e}", item.fn_name);
        return ExitCode::FAILURE;
      },
    };
    crate::out!("{smtlib}");
  }
  ExitCode::SUCCESS
}

fn assignment_to_json(map: &BTreeMap<String, Integer>) -> Value {
  let mut obj = serde_json::Map::with_capacity(map.len());
  for (k, v) in map {
    obj.insert(k.clone(), Value::String(v.to_string()));
  }
  Value::Object(obj)
}

fn audit_outcome_to_json(item: &LoweredCircuit, mode_label: &str, outcome: &AuditOutcome) -> Value {
  match outcome {
    AuditOutcome::Unique => json!({
      "module": item.module_name.to_string(),
      "function": item.fn_name,
      "mode": mode_label,
      "status": "UNIQUE",
    }),
    AuditOutcome::Underconstrained {
      public_inputs,
      witness_a,
      witness_b,
      output_a,
      output_b,
    } => json!({
      "module": item.module_name.to_string(),
      "function": item.fn_name,
      "mode": mode_label,
      "status": "UNDERCONSTRAINED",
      "public_inputs": assignment_to_json(public_inputs),
      "witness_a": assignment_to_json(witness_a),
      "output_a": assignment_to_json(output_a),
      "witness_b": assignment_to_json(witness_b),
      "output_b": assignment_to_json(output_b),
    }),
    AuditOutcome::Unknown(reason) => json!({
      "module": item.module_name.to_string(),
      "function": item.fn_name,
      "mode": mode_label,
      "status": "UNKNOWN",
      "reason": reason,
    }),
  }
}

fn print_audit_outcome(item: &LoweredCircuit, mode_label: &str, outcome: &AuditOutcome, style: Style) -> bool {
  if style.is_rich_tty() {
    ui::print_header(&format!("ZK Audit {}.{}", item.module_name, item.fn_name));
    match outcome {
      AuditOutcome::Unique => {
        ui::print_kv("Result", &ui::green("UNIQUE"), 15);
        ui::print_kv("Mode", mode_label, 15);
        return true;
      },
      AuditOutcome::Underconstrained {
        public_inputs,
        witness_a,
        witness_b,
        output_a,
        output_b,
      } => {
        ui::print_kv("Result", &ui::red("UNDERCONSTRAINED"), 15);
        ui::print_kv("Mode", mode_label, 15);
        ui::print_kv("public_inputs", &ui::cyan(&format_assignment(public_inputs)), 15);
        ui::print_kv("witness_a", &ui::yellow(&format_assignment(witness_a)), 15);
        ui::print_kv("output_a", &format_assignment(output_a), 15);
        ui::print_kv("witness_b", &ui::yellow(&format_assignment(witness_b)), 15);
        ui::print_kv("output_b", &format_assignment(output_b), 15);
        return false;
      },
      AuditOutcome::Unknown(reason) => {
        ui::print_kv("Result", &ui::yellow("UNKNOWN"), 15);
        ui::print_kv("Mode", mode_label, 15);
        ui::print_kv("Reason", reason, 15);
        return false;
      },
    }
  }

  match outcome {
    AuditOutcome::Unique => {
      crate::outln!(
        "{}.{}: {} ({mode_label})",
        item.module_name,
        item.fn_name,
        style.pass("UNIQUE")
      );
      true
    },
    AuditOutcome::Underconstrained {
      public_inputs,
      witness_a,
      witness_b,
      output_a,
      output_b,
    } => {
      crate::outln!(
        "{}.{}: {} ({mode_label})",
        item.module_name,
        item.fn_name,
        style.fail("UNDERCONSTRAINED")
      );
      crate::outln!("  public_inputs: {}", format_assignment(public_inputs));
      crate::outln!("  witness_a:     {}", format_assignment(witness_a));
      crate::outln!("  output_a:      {}", format_assignment(output_a));
      crate::outln!("  witness_b:     {}", format_assignment(witness_b));
      crate::outln!("  output_b:      {}", format_assignment(output_b));
      false
    },
    AuditOutcome::Unknown(reason) => {
      crate::outln!(
        "{}.{}: {} ({mode_label}: {reason})",
        item.module_name,
        item.fn_name,
        style.warn("UNKNOWN")
      );
      false
    },
  }
}

fn format_assignment(map: &BTreeMap<String, Integer>) -> String {
  if map.is_empty() {
    return "{}".to_owned();
  }
  let parts: Vec<String> = map.iter().map(|(k, v)| format!("{k}={v}")).collect();
  format!("{{ {} }}", parts.join(", "))
}

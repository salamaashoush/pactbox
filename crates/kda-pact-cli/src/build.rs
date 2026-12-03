//! `pact build`: multi-target Pact compilation (`kadena`, `kadena-zk`,
//! `midnight`, `zk-circuit`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::Args;
use kda_pact_ir::{Module, ModuleData};
use kda_pact_packages::PackageHost;
use kda_pact_repl::check::{CheckOptions, Disk, Host, Severity, ZkStdlibMode, analyze_with_target};
use kda_pact_syntax::{Entry, Parse, parse};
use kda_pact_target::emit_kadena::emit_kadena_module;
use kda_pact_target::{
  Artifact, ArtifactContent, CompileContext, DIAG_TARGET_INCOMPATIBLE, DiagnosticSeverity, ModuleMeta, TargetBackend,
  TargetDiagnostic, TargetId, TargetRegistry,
};
use kda_pact_target_midnight::MidnightBackend;
use kda_pact_zk_ir::{FieldKind, export_acir_json, export_r1cs, lower_zk_module};
use kda_pact_zk_kadena::KadenaZkBackend;
use serde_json::json;

use crate::check::{format_target_diagnostic, human, project_default_target, target_diagnostic_to_json};
use crate::extended_check::{analyze_extended_parsed, parse_and_detect_extended};
use crate::style::Style;

#[derive(Args)]
pub(crate) struct BuildArgs {
  /// Pact source file (`.pact`) to compile.
  file: PathBuf,

  /// Compilation target (`kadena`, `kadena-zk`, `midnight`, `zk-circuit`).
  /// Defaults to `[project].target` in `pact.toml`, the module's `@model
  /// [(target ...)]`, or `kadena`.
  #[arg(long, value_name = "TARGET")]
  target: Option<String>,

  /// Output root directory for generated artifacts (defaults to `.`).
  #[arg(short, long, value_name = "DIR", default_value = ".")]
  out: PathBuf,

  /// Emit a machine-readable JSON build report.
  #[arg(long)]
  json: bool,
}

struct WrittenArtifact {
  relative: String,
  full: PathBuf,
  bytes: usize,
}

pub(crate) fn run(args: &BuildArgs, style: Style) -> ExitCode {
  let file_display = args.file.to_string_lossy().into_owned();
  let source = match std::fs::read_to_string(&args.file) {
    Ok(text) => text,
    Err(e) => {
      return fail_message(args.json, &file_display, None, &format!("{file_display}: {e}"));
    },
  };

  let packages = match crate::package::locked_here().map(|r| PackageHost::new(&r)).transpose() {
    Ok(p) => p,
    Err(e) => {
      eprintln!("pact build: packages: {e}");
      None
    },
  };
  let host: &dyn Host = packages.as_ref().map_or(&Disk, |p| p);
  let (resolved_target, parsed, checked) = match resolve_and_analyze(args, &file_display, &source, host, style) {
    Ok(triple) => triple,
    Err(code) => return code,
  };

  let modules = collect_lowered_modules(&checked);
  if modules.is_empty() {
    return fail_message(
      args.json,
      &file_display,
      Some(resolved_target.as_str()),
      &format!("{file_display}: no module definition found to build"),
    );
  }

  let mut options = BTreeMap::new();
  if resolved_target.as_str() != TargetId::KADENA {
    options.insert("prevalidated".to_owned(), "true".to_owned());
  }
  let ctx = CompileContext {
    options,
    optimize: true,
    emit_debug_info: true,
  };

  let mut all_artifacts: Vec<Artifact> = Vec::new();
  let mut backend_errors: Vec<TargetDiagnostic> = Vec::new();
  let mut module_names: Vec<String> = Vec::with_capacity(modules.len());
  for (module, meta) in &modules {
    module_names.push(module.name.to_string());
    match compile_module_for_target(resolved_target.as_str(), &source, &parsed, module, meta, &ctx) {
      Ok(artifacts) => all_artifacts.extend(artifacts),
      Err(errs) => backend_errors.extend(errs),
    }
  }
  if !backend_errors.is_empty() {
    return fail_diagnostics(
      args.json,
      &file_display,
      resolved_target.as_str(),
      &checked.analysis.diagnostics,
      &backend_errors,
      style,
    );
  }

  let written = match write_artifacts(&args.out, &all_artifacts) {
    Ok(w) => w,
    Err(e) => {
      return fail_message(args.json, &file_display, Some(resolved_target.as_str()), &e);
    },
  };

  emit_build_success(
    args.json,
    &file_display,
    &resolved_target,
    &module_names,
    &written,
    &checked,
    style,
  );
  ExitCode::SUCCESS
}

fn analyze_for_build(
  file_display: &str,
  source: &str,
  extended_parsed: &Parse,
  host: &dyn Host,
  target: &TargetId,
  uses_extended: bool,
) -> (Option<Parse>, kda_pact_repl::check::TargetAnalysis) {
  if target.as_str() != TargetId::KADENA || uses_extended {
    let checked = analyze_extended_parsed(file_display, source, extended_parsed, host, target, ZkStdlibMode::Auto);
    (None, checked)
  } else {
    let check_opts = CheckOptions::for_target(target.clone()).with_zk_stdlib_mode(ZkStdlibMode::Auto);
    let checked = analyze_with_target(file_display, source, host, None, &check_opts);
    let strict_parsed = parse(source, Entry::Program);
    (Some(strict_parsed), checked)
  }
}

fn resolve_and_analyze(
  args: &BuildArgs,
  file_display: &str,
  source: &str,
  host: &dyn Host,
  style: Style,
) -> Result<(TargetId, Parse, kda_pact_repl::check::TargetAnalysis), ExitCode> {
  let registry = TargetRegistry::with_builtins();
  let explicit_target = args
    .target
    .as_deref()
    .map(TargetId::new)
    .or_else(project_default_target);
  let initial_target = explicit_target.clone().unwrap_or_else(TargetId::kadena);
  let mut resolved_target = if let Some(profile) = registry.resolve(initial_target.as_str()) {
    profile.id.clone()
  } else {
    let diag = TargetDiagnostic::error(
      DIAG_TARGET_INCOMPATIBLE,
      format!("unknown target `{initial_target}` (expected one of: kadena, kadena-zk, midnight, zk-circuit)"),
    );
    return Err(fail_diagnostics(
      args.json,
      file_display,
      initial_target.as_str(),
      &[],
      &[diag],
      style,
    ));
  };

  let (extended_parsed, uses_extended) = parse_and_detect_extended(source, Entry::Program);
  let (mut strict_parsed, mut checked) = analyze_for_build(
    file_display,
    source,
    &extended_parsed,
    host,
    &resolved_target,
    uses_extended,
  );

  // If no target was passed on the CLI or in `pact.toml`, honor a module's
  // declared `@model [(target "...")]` when present.
  if explicit_target.is_none()
    && let Some(declared) = checked
      .module_meta
      .iter()
      .find_map(|(_, meta)| meta.targets.first().cloned())
    && declared != resolved_target
  {
    if let Some(profile) = registry.resolve(declared.as_str()) {
      resolved_target = profile.id.clone();
      (strict_parsed, checked) = analyze_for_build(
        file_display,
        source,
        &extended_parsed,
        host,
        &resolved_target,
        uses_extended,
      );
    } else {
      let diag = TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("unknown declared target `{declared}`"),
      );
      return Err(fail_diagnostics(
        args.json,
        file_display,
        declared.as_str(),
        &[],
        &[diag],
        style,
      ));
    }
  }
  let parsed = strict_parsed.unwrap_or(extended_parsed);

  let has_check_errors = checked
    .analysis
    .diagnostics
    .iter()
    .any(|d| d.severity == Severity::Error);
  let has_target_errors = checked
    .target_diagnostics
    .iter()
    .any(|d| d.severity == DiagnosticSeverity::Error);
  if has_check_errors || has_target_errors {
    return Err(fail_diagnostics(
      args.json,
      file_display,
      resolved_target.as_str(),
      &checked.analysis.diagnostics,
      &checked.target_diagnostics,
      style,
    ));
  }

  Ok((resolved_target, parsed, checked))
}

fn collect_lowered_modules(checked: &kda_pact_repl::check::TargetAnalysis) -> Vec<(Arc<Module>, ModuleMeta)> {
  let meta_by_module: BTreeMap<_, _> = checked.module_meta.iter().map(|(name, meta)| (name, meta)).collect();
  checked
    .analysis
    .modules
    .iter()
    .filter_map(|analyzed| match &analyzed.data {
      ModuleData::Module(module) => {
        let meta = meta_by_module.get(&module.name).copied().cloned().unwrap_or_default();
        Some((Arc::clone(module), meta))
      },
      ModuleData::Interface(_) => None,
    })
    .collect()
}

fn emit_build_success(
  as_json: bool,
  file_display: &str,
  resolved_target: &TargetId,
  module_names: &[String],
  written: &[WrittenArtifact],
  checked: &kda_pact_repl::check::TargetAnalysis,
  style: Style,
) {
  if !as_json {
    for d in &checked.analysis.diagnostics {
      if d.severity == Severity::Warning {
        eprintln!("{}", human(file_display, d, style));
      }
    }
    for d in &checked.target_diagnostics {
      if d.severity != DiagnosticSeverity::Error {
        eprintln!("{}", format_target_diagnostic(file_display, d, style));
      }
    }
  }

  if as_json {
    let artifacts_json: Vec<serde_json::Value> = written
      .iter()
      .map(|a| {
        json!({
          "path": a.relative,
          "output_path": a.full.to_string_lossy(),
          "bytes": a.bytes,
        })
      })
      .collect();
    let warnings_json: Vec<serde_json::Value> = checked
      .target_diagnostics
      .iter()
      .map(target_diagnostic_to_json)
      .collect();
    crate::outln!(
      "{}",
      json!({
        "ok": true,
        "file": file_display,
        "target": resolved_target.as_str(),
        "modules": module_names,
        "artifacts": artifacts_json,
        "diagnostics": warnings_json,
      })
    );
  } else {
    crate::outln!(
      "{} built {} for target `{}` ({} artifact{})",
      style.pass("ok"),
      module_names.join(", "),
      resolved_target,
      written.len(),
      if written.len() == 1 { "" } else { "s" }
    );
    for art in written {
      crate::outln!("  wrote {} ({} bytes)", art.full.display(), art.bytes);
    }
  }
}

fn compile_module_for_target(
  target: &str,
  source: &str,
  parsed: &Parse,
  module: &Module,
  meta: &ModuleMeta,
  ctx: &CompileContext,
) -> Result<Vec<Artifact>, Vec<TargetDiagnostic>> {
  match target {
    TargetId::KADENA => emit_kadena_module(source, parsed, module).map(|art| vec![art]),
    TargetId::KADENA_ZK => KadenaZkBackend::new().compile(module, meta, ctx),
    TargetId::MIDNIGHT => MidnightBackend::new().compile(module, meta, ctx),
    TargetId::ZK_CIRCUIT => compile_zk_circuit(module, meta),
    other => Err(vec![
      TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("no build backend registered for target `{other}`"),
      )
      .with_span(module.span.clone()),
    ]),
  }
}

fn compile_zk_circuit(module: &Module, meta: &ModuleMeta) -> Result<Vec<Artifact>, Vec<TargetDiagnostic>> {
  let circuits = lower_zk_module(module, meta, FieldKind::Bn254Fr)?;
  let diag = |msg: String| vec![TargetDiagnostic::error(DIAG_TARGET_INCOMPATIBLE, msg).with_span(module.span.clone())];
  let mut artifacts = Vec::with_capacity(circuits.len().saturating_mul(3));
  for (fn_name, circuit) in &circuits {
    let circuit_json = serde_json::to_string_pretty(circuit)
      .map_err(|err| diag(format!("failed to serialize CircuitIr for `{fn_name}`: {err}")))?;
    let r1cs = export_r1cs(circuit).map_err(|err| diag(format!("failed to export R1CS for `{fn_name}`: {err}")))?;
    let r1cs_json = serde_json::to_string_pretty(&r1cs)
      .map_err(|err| diag(format!("failed to serialize R1CS JSON for `{fn_name}`: {err}")))?;
    let acir =
      export_acir_json(circuit).map_err(|err| diag(format!("failed to export ACIR for `{fn_name}`: {err}")))?;
    let acir_json = serde_json::to_string_pretty(&acir)
      .map_err(|err| diag(format!("failed to serialize ACIR JSON for `{fn_name}`: {err}")))?;

    artifacts.push(Artifact::text(
      format!("artifacts/{fn_name}.circuit.json"),
      circuit_json,
    ));
    artifacts.push(Artifact::text(format!("artifacts/{fn_name}.r1cs.json"), r1cs_json));
    artifacts.push(Artifact::text(format!("artifacts/{fn_name}.acir.json"), acir_json));
  }
  Ok(artifacts)
}

fn write_artifacts(out_dir: &Path, artifacts: &[Artifact]) -> Result<Vec<WrittenArtifact>, String> {
  let mut written = Vec::with_capacity(artifacts.len());
  for artifact in artifacts {
    let dest = out_dir.join(&artifact.path);
    if let Some(parent) = dest.parent()
      && !parent.as_os_str().is_empty()
    {
      std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let bytes = match &artifact.content {
      ArtifactContent::Text(text) => {
        std::fs::write(&dest, text).map_err(|e| format!("{}: {e}", dest.display()))?;
        text.len()
      },
      ArtifactContent::Binary(data) => {
        std::fs::write(&dest, data).map_err(|e| format!("{}: {e}", dest.display()))?;
        data.len()
      },
    };
    written.push(WrittenArtifact {
      relative: artifact.path.clone(),
      full: dest,
      bytes,
    });
  }
  Ok(written)
}

fn fail_message(as_json: bool, file: &str, target: Option<&str>, message: &str) -> ExitCode {
  if as_json {
    crate::outln!(
      "{}",
      json!({
        "ok": false,
        "file": file,
        "target": target,
        "error": message,
        "artifacts": [],
        "diagnostics": [],
      })
    );
  } else {
    eprintln!("pact build: {message}");
  }
  ExitCode::FAILURE
}

fn fail_diagnostics(
  as_json: bool,
  file: &str,
  target: &str,
  check_diags: &[kda_pact_repl::check::Diagnostic],
  target_diags: &[TargetDiagnostic],
  style: Style,
) -> ExitCode {
  if as_json {
    let mut diags: Vec<serde_json::Value> = check_diags
      .iter()
      .map(|d| {
        json!({
          "severity": d.severity.as_str(),
          "message": d.message,
          "start": { "line": d.span.start.line + 1, "col": d.span.start.col + 1 },
          "end": { "line": d.span.end.line + 1, "col": d.span.end.col + 1 },
        })
      })
      .collect();
    diags.extend(target_diags.iter().map(target_diagnostic_to_json));
    crate::outln!(
      "{}",
      json!({
        "ok": false,
        "file": file,
        "target": target,
        "artifacts": [],
        "diagnostics": diags,
      })
    );
  } else {
    for d in check_diags {
      eprintln!("{}", human(file, d, style));
    }
    for d in target_diags {
      eprintln!("{}", format_target_diagnostic(file, d, style));
    }
  }
  ExitCode::FAILURE
}

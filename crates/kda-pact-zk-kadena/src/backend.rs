//! [`KadenaZkBackend`] implementing [`kda_pact_target::TargetBackend`] for the
//! `kadena-zk` (BN254 Groth16) compilation target.

use kda_pact_ir::Module;
use kda_pact_target::{
  Artifact, CompileContext, DIAG_TARGET_INCOMPATIBLE, DiagnosticSeverity, ModuleMeta, TargetBackend, TargetDiagnostic,
  TargetProfile, ZkSystem, analyze_taint, kadena_zk_profile, validate_module_for_target,
};
use kda_pact_zk_ir::{CircuitIr, FieldKind, export_acir_json, export_r1cs, lower_zk_module};

use crate::codegen::emit_pact_groth16_verifier;
use crate::prover::setup;
use crate::rng::{DeterministicTestRng, Getrandom03Rng};

/// Kadena BN254 Groth16 compilation backend.
///
/// Compiles `@model [(zk)]` functions in a Pact module into:
///
/// - `artifacts/<fn>.circuit.json` — deterministic `CircuitIr` JSON
/// - `artifacts/<fn>.acir.json` — deterministic ACIR JSON
/// - `artifacts/<fn>-verifier.pact` — hardened pure-Pact 5.4.1 BN254 Groth16 verifier
/// - `artifacts/<fn>.vk.bin` — canonical compressed verifying key (Chainweb Tier 2 format)
/// - `artifacts/<fn>.pk.bin` — compressed `ark-groth16` proving key
#[derive(Clone, Debug)]
pub struct KadenaZkBackend {
  profile: TargetProfile,
}

impl KadenaZkBackend {
  /// Creates a new [`KadenaZkBackend`] configured with [`kadena_zk_profile`].
  #[must_use]
  pub fn new() -> Self {
    Self {
      profile: kadena_zk_profile(),
    }
  }
}

impl Default for KadenaZkBackend {
  fn default() -> Self {
    Self::new()
  }
}

impl TargetBackend for KadenaZkBackend {
  fn profile(&self) -> &TargetProfile {
    &self.profile
  }

  fn compile(
    &self,
    module: &Module,
    meta: &ModuleMeta,
    ctx: &CompileContext,
  ) -> Result<Vec<Artifact>, Vec<TargetDiagnostic>> {
    let mut errors: Vec<TargetDiagnostic> = validate_module_for_target(module, meta, &self.profile)
      .into_iter()
      .filter(|d| d.severity == DiagnosticSeverity::Error)
      .collect();

    if let Some(sys) = meta.zk_system
      && sys == ZkSystem::MidnightPlonk
    {
      errors.push(
        TargetDiagnostic::error(
          DIAG_TARGET_INCOMPATIBLE,
          format!(
            "module `{}` declares `(zk-system \"{}\")` which targets BLS12-381 and is incompatible with `{}`",
            module.name, sys, self.profile.id
          ),
        )
        .with_span(module.span.clone()),
      );
    }

    errors.extend(
      analyze_taint(module, meta, &self.profile)
        .into_iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error),
    );

    if !errors.is_empty() {
      return Err(errors);
    }

    let circuits = lower_zk_module(module, meta, FieldKind::Bn254Fr)?;
    let governance = ctx.options.get("governance").map_or("GOVERNANCE", String::as_str);
    let deterministic_seed = ctx.options.get("setup-seed").map(String::as_str);

    let mut artifacts = Vec::with_capacity(circuits.len().saturating_mul(5));
    for (fn_name, circuit) in &circuits {
      let verifier_module_name = if circuits.len() == 1
        && let Some(override_name) = ctx.options.get("verifier-module")
      {
        override_name.clone()
      } else {
        format!("{}-{fn_name}-verifier", module.name.name)
      };
      let fn_artifacts = compile_circuit_artifacts(
        module,
        fn_name,
        circuit,
        &verifier_module_name,
        governance,
        deterministic_seed,
      )?;
      artifacts.extend(fn_artifacts);
    }

    Ok(artifacts)
  }
}

fn compile_circuit_artifacts(
  module: &Module,
  fn_name: &str,
  circuit: &CircuitIr,
  verifier_module_name: &str,
  governance: &str,
  deterministic_seed: Option<&str>,
) -> Result<Vec<Artifact>, Vec<TargetDiagnostic>> {
  let diag = |msg: String| vec![TargetDiagnostic::error(DIAG_TARGET_INCOMPATIBLE, msg).with_span(module.span.clone())];

  let circuit_json = serde_json::to_string_pretty(circuit)
    .map_err(|err| diag(format!("failed to serialize CircuitIr for `{fn_name}`: {err}")))?;
  let acir = export_acir_json(circuit).map_err(|err| diag(format!("failed to export ACIR for `{fn_name}`: {err}")))?;
  let acir_json = serde_json::to_string_pretty(&acir)
    .map_err(|err| diag(format!("failed to serialize ACIR JSON for `{fn_name}`: {err}")))?;
  let r1cs = export_r1cs(circuit).map_err(|err| diag(format!("failed to export R1CS for `{fn_name}`: {err}")))?;

  let keys = if let Some(seed_label) = deterministic_seed {
    let label = format!("{seed_label}:{}:{fn_name}", module.name);
    let mut rng = DeterministicTestRng::from_label(label.as_bytes());
    setup(&r1cs, &mut rng)
  } else {
    let mut rng = Getrandom03Rng::new();
    setup(&r1cs, &mut rng)
  }
  .map_err(|err| diag(format!("Groth16 setup failed for `{fn_name}`: {err}")))?;

  let verifier_body = emit_pact_groth16_verifier(
    verifier_module_name,
    governance,
    &keys.vk_coords,
    keys.public_input_count,
  )
  .map_err(|err| diag(format!("Pact verifier codegen failed for `{fn_name}`: {err}")))?;

  let setup_warning = if deterministic_seed.is_some() {
    ";; WARNING: DEVELOPMENT / TESTING ONLY — generated using a deterministic seeded\n\
     ;; single-party Groth16 trusted setup (toxic waste is reproducible from the seed).\n\
     ;; NEVER deploy this verifier to production without a multi-party MPC ceremony.\n\n"
  } else {
    ";; WARNING: SINGLE-PARTY LOCAL SETUP — generated using local OS entropy rather\n\
     ;; than a multi-party trusted-setup ceremony. Conduct an MPC ceremony before\n\
     ;; deploying this verifier to production.\n\n"
  };
  let verifier_pact = format!("{setup_warning}{verifier_body}");

  Ok(vec![
    Artifact::text(format!("artifacts/{fn_name}.circuit.json"), circuit_json),
    Artifact::text(format!("artifacts/{fn_name}.acir.json"), acir_json),
    Artifact::text(format!("artifacts/{fn_name}-verifier.pact"), verifier_pact),
    Artifact::binary(format!("artifacts/{fn_name}.vk.bin"), keys.vk.into_bytes()),
    Artifact::binary(format!("artifacts/{fn_name}.pk.bin"), keys.pk.into_bytes()),
  ])
}

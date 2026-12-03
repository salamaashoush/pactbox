//! [`MidnightBackend`] implementing [`TargetBackend`] for zero-JS Midnight
//! Network compilation.

use kda_pact_ir::Module;
use kda_pact_target::{
  Artifact, CompileContext, DIAG_TARGET_INCOMPATIBLE, ModuleMeta, TargetBackend, TargetDiagnostic, TargetProfile,
  midnight_profile,
};
use kda_pact_value::ModuleName;
use moonproof_runtime_ir::to_cbor_vec;

use crate::lower::{lower_to_moon_ir, lower_to_moon_ir_prevalidated, sanitize_ident};
use crate::manifest::{ContractManifest, emit_contract_info_json, emit_contract_manifest_json};

/// Direct Pact 5 → Moonproof IR v3 backend for Midnight Network.
///
/// Emits the canonical single-source-of-truth zero-JS managed contract bundle:
/// - `managed/<module>/compiler/contract.mpir`
/// - `managed/<module>/compiler/contract-info.json`
/// - `managed/<module>/compiler/contract-manifest.json`
///
/// Emits zero `.compact`, zero `.js`, and zero duplicate `.zkir` artifacts;
/// downstream ZKIR/prover/verifier artifacts are compiled directly from
/// `contract.mpir` by `moonproof-zkir-compiler`.
#[derive(Clone, Debug)]
pub struct MidnightBackend {
  profile: TargetProfile,
}

impl MidnightBackend {
  /// Creates a new [`MidnightBackend`] configured with [`midnight_profile`].
  #[must_use]
  pub fn new() -> Self {
    Self {
      profile: midnight_profile(),
    }
  }
}

impl Default for MidnightBackend {
  fn default() -> Self {
    Self::new()
  }
}

fn module_dir_name(name: &ModuleName) -> String {
  match &name.namespace {
    Some(ns) => format!("{}_{}", sanitize_ident(ns.0.as_ref()), sanitize_ident(&name.name)),
    None => sanitize_ident(&name.name),
  }
}

impl TargetBackend for MidnightBackend {
  fn profile(&self) -> &TargetProfile {
    &self.profile
  }

  fn compile(
    &self,
    module: &Module,
    meta: &ModuleMeta,
    ctx: &CompileContext,
  ) -> Result<Vec<Artifact>, Vec<TargetDiagnostic>> {
    let mut ir = if ctx.options.get("prevalidated").is_some_and(|v| v == "true") {
      lower_to_moon_ir_prevalidated(module, meta, &[])?
    } else {
      lower_to_moon_ir(module, meta)?
    };
    if ctx.options.get("strip-debug-info").is_some_and(|v| v == "true") {
      ir.debug_info = None;
    }

    let mod_dir = module_dir_name(&module.name);
    let prefix = format!("managed/{mod_dir}");

    // 1. Encode Moonproof IR v3 to canonical RFC 8949 CBOR
    let cbor_bytes = to_cbor_vec(&ir);

    // 2. Serialize compiler/contract-info.json
    let contract_info_json = emit_contract_info_json(&ir).map_err(|e| {
      vec![TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("failed to serialize contract-info.json: {e}"),
      )]
    })?;

    // 3. Build compiler/contract-manifest.json (v1 SHA-256) certifying emitted files
    let mut manifest = ContractManifest::new(&ir);
    manifest.add_file("compiler", "contract.mpir", &cbor_bytes);
    manifest.add_file("compiler", "contract-info.json", contract_info_json.as_bytes());

    let manifest_json = emit_contract_manifest_json(&manifest).map_err(|e| {
      vec![TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("failed to serialize contract-manifest.json: {e}"),
      )]
    })?;

    Ok(vec![
      Artifact::binary(format!("{prefix}/compiler/contract.mpir"), cbor_bytes),
      Artifact::text(format!("{prefix}/compiler/contract-info.json"), contract_info_json),
      Artifact::text(format!("{prefix}/compiler/contract-manifest.json"), manifest_json),
    ])
  }
}

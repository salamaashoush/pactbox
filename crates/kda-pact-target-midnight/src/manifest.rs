//! Zero-JS Moonproof/Midnight bundle metadata emitters:
//! - `compiler/contract-info.json`
//! - `compiler/contract-manifest.json` (`manifest-version: "1"`, SHA-256)

use std::collections::BTreeMap;

use moonproof_runtime_ir::{Argument, LedgerField, RuntimeIr, TypeDescriptor};
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue, json};
use sha2::{Digest, Sha256};

/// Canonical manifest schema version expected by `moonproof-contracts`'s
/// `parse_zk_artifact_manifest`.
pub const MANIFEST_VERSION: &str = "1";

/// Exported circuit signature inside `compiler/contract-info.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContractInfoCircuit {
  pub name: String,
  pub pure: bool,
  pub proof: bool,
  pub arguments: Vec<Argument>,
  #[serde(rename = "result-type")]
  pub result_type: TypeDescriptor,
}

/// Witness signature inside `compiler/contract-info.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContractInfoWitness {
  pub name: String,
  pub arguments: Vec<Argument>,
  #[serde(rename = "result type")]
  pub result_type: TypeDescriptor,
}

/// Typed representation of `compiler/contract-info.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContractInfo {
  #[serde(rename = "compiler-version")]
  pub compiler_version: String,
  #[serde(rename = "language-version")]
  pub language_version: String,
  #[serde(rename = "runtime-version")]
  pub runtime_version: String,
  pub circuits: Vec<ContractInfoCircuit>,
  pub witnesses: Vec<ContractInfoWitness>,
  pub contracts: Vec<TypeDescriptor>,
  pub ledger: Vec<LedgerField>,
}

impl ContractInfo {
  /// Extracts `compiler/contract-info.json` metadata directly from a [`RuntimeIr`].
  #[must_use]
  pub fn from_runtime_ir(ir: &RuntimeIr) -> Self {
    let circuits = ir
      .circuits
      .iter()
      .filter(|c| c.exported)
      .map(|c| ContractInfoCircuit {
        name: c.name.clone(),
        pure: c.pure,
        proof: c.proof,
        arguments: c.arguments.clone(),
        result_type: c.result_type.clone(),
      })
      .collect();

    let witnesses = ir
      .witnesses
      .iter()
      .map(|w| ContractInfoWitness {
        name: w.name.clone(),
        arguments: w.arguments.clone(),
        result_type: w.result_type.clone(),
      })
      .collect();

    Self {
      compiler_version: ir.compiler_version.clone(),
      language_version: ir.language_version.clone(),
      runtime_version: ir.runtime_version.clone(),
      circuits,
      witnesses,
      contracts: ir.contracts.clone(),
      ledger: ir.ledger.clone(),
    }
  }
}

/// One certified artifact entry in `compiler/contract-manifest.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestFileEntry {
  pub size: u64,
  pub hash: String,
}

impl ManifestFileEntry {
  /// Computes byte length and lowercase hex SHA-256 digest of `bytes`.
  #[must_use]
  pub fn from_bytes(bytes: &[u8]) -> Self {
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let hash = hex::encode(Sha256::digest(bytes));
    Self { size, hash }
  }
}

/// Structured builder for `compiler/contract-manifest.json` (`manifest-version: "1"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractManifest {
  pub compiler_version: String,
  pub language_version: String,
  pub runtime_version: String,
  /// Directories (`"compiler"`, `"zkir"`, ...) mapped to `filename -> entry`.
  pub directories: BTreeMap<String, BTreeMap<String, ManifestFileEntry>>,
}

impl ContractManifest {
  /// Creates an empty v1 manifest inheriting version strings from `ir`.
  #[must_use]
  pub fn new(ir: &RuntimeIr) -> Self {
    Self {
      compiler_version: ir.compiler_version.clone(),
      language_version: ir.language_version.clone(),
      runtime_version: ir.runtime_version.clone(),
      directories: BTreeMap::new(),
    }
  }

  /// Registers a certified file under `<dir>/<file_name>`.
  pub fn add_file(&mut self, dir: &str, file_name: &str, bytes: &[u8]) {
    self
      .directories
      .entry(dir.to_owned())
      .or_default()
      .insert(file_name.to_owned(), ManifestFileEntry::from_bytes(bytes));
  }

  /// Renders the manifest into the exact v1 JSON object layout validated by
  /// `moonproof-contracts::providers::zk_manifest::parse_zk_artifact_manifest`.
  #[must_use]
  pub fn to_json_value(&self) -> JsonValue {
    let mut root = JsonMap::new();
    root.insert(
      "manifest-version".to_owned(),
      JsonValue::String(MANIFEST_VERSION.to_owned()),
    );
    root.insert(
      "compiler-version".to_owned(),
      JsonValue::String(self.compiler_version.clone()),
    );
    root.insert(
      "language-version".to_owned(),
      JsonValue::String(self.language_version.clone()),
    );
    root.insert(
      "runtime-version".to_owned(),
      JsonValue::String(self.runtime_version.clone()),
    );

    for (dir_name, files) in &self.directories {
      let mut dir_obj = JsonMap::new();
      dir_obj.insert("type".to_owned(), JsonValue::String("directory".to_owned()));
      for (file_name, entry) in files {
        dir_obj.insert(
          file_name.clone(),
          json!({
            "type": "file",
            "size": entry.size,
            "hash": entry.hash,
          }),
        );
      }
      root.insert(dir_name.clone(), JsonValue::Object(dir_obj));
    }

    JsonValue::Object(root)
  }
}

/// Serializes `compiler/contract-info.json` from `ir`.
///
/// # Errors
///
/// Returns a [`serde_json::Error`] if JSON serialization fails.
pub fn emit_contract_info_json(ir: &RuntimeIr) -> Result<String, serde_json::Error> {
  let info = ContractInfo::from_runtime_ir(ir);
  serde_json::to_string_pretty(&info)
}

/// Serializes `compiler/contract-manifest.json` from `manifest`.
///
/// # Errors
///
/// Returns a [`serde_json::Error`] if JSON serialization fails.
pub fn emit_contract_manifest_json(manifest: &ContractManifest) -> Result<String, serde_json::Error> {
  serde_json::to_string_pretty(&manifest.to_json_value())
}

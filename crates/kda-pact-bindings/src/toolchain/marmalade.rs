//! Embedded Marmalade v2 + KIP package bundle for the browser/in-memory
//! toolchain (`Playground`). Keeps the exact same `nft` starter template
//! working identically in the browser playground (no TCP/git) as on the CLI
//! (`pact update`), while staying strictly behind the `toolchain` feature so
//! `@pact-toolbox/wasm` never links it.

use std::sync::{Arc, OnceLock};

use kda_pact_network::{LocalFile, LocalPackage, prelude};
use kda_pact_project::{Manifest, TargetModules};
use kda_pact_value::{Field, KeySetName, NamespaceName, Object, PactValue, Text};

/// Whether `manifest` declares a dependency on `marmalade-v2` (or installs it
/// in any local network's `packages` list).
#[must_use]
pub(crate) fn is_needed(manifest: &Manifest) -> bool {
  if manifest.dependencies.contains_key("marmalade-v2") || manifest.dependencies.contains_key("marmalade-kip") {
    return true;
  }
  manifest.networks.values().any(|net| match &net.kind {
    kda_pact_project::NetworkKind::Local(local) => local
      .packages
      .iter()
      .any(|p| p == "marmalade-v2" || p == "marmalade-kip"),
    kda_pact_project::NetworkKind::Remote(_) => false,
  })
}

/// Resolves `@marmalade-kip/...` and `@marmalade-v2/...` package loads in REPL
/// scripts from the embedded Marmalade v2 assets (tolerating a relative folder
/// prefix like `pact/@marmalade-v2/...` when the REPL resolves relative to the
/// calling `.repl` file).
#[must_use]
pub(crate) fn read_package_file(path: &str) -> Option<&'static str> {
  let path = path.find("@marmalade-").map_or(path, |idx| &path[idx..]);
  if let Some(rel) = path.strip_prefix("@marmalade-kip/") {
    return match rel {
      "token-policy-v2.pact" => Some(include_str!("../../assets/marmalade-v2/kip/token-policy-v2.pact")),
      "updatable-uri-policy-v1.pact" => Some(include_str!(
        "../../assets/marmalade-v2/kip/updatable-uri-policy-v1.pact"
      )),
      "poly-fungible-v3.pact" => Some(include_str!("../../assets/marmalade-v2/kip/poly-fungible-v3.pact")),
      _ => None,
    };
  }
  if let Some(rel) = path.strip_prefix("@marmalade-v2/") {
    return match rel {
      "ledger/ledger.interface.pact" => Some(include_str!("../../assets/marmalade-v2/ledger/ledger.interface.pact")),
      "ledger/ledger-v2.interface.pact" => Some(include_str!(
        "../../assets/marmalade-v2/ledger/ledger-v2.interface.pact"
      )),
      "policy-manager/sale.interface.pact" => Some(include_str!(
        "../../assets/marmalade-v2/policy-manager/sale.interface.pact"
      )),
      "policy-manager/policy-manager.pact" => Some(include_str!(
        "../../assets/marmalade-v2/policy-manager/policy-manager.pact"
      )),
      "policy-manager/manager-init.pact" => Some(include_str!(
        "../../assets/marmalade-v2/policy-manager/manager-init.pact"
      )),
      "ledger/ledger.pact" => Some(include_str!("../../assets/marmalade-v2/ledger/ledger.pact")),
      "marmalade-util/util-v1.pact" => Some(include_str!("../../assets/marmalade-v2/marmalade-util/util-v1.pact")),
      "concrete-policies/non-fungible-policy/non-fungible-policy-v1.pact" => Some(include_str!(
        "../../assets/marmalade-v2/concrete-policies/non-fungible-policy/non-fungible-policy-v1.pact"
      )),
      "concrete-policies/royalty-policy/royalty-policy-v1.pact" => Some(include_str!(
        "../../assets/marmalade-v2/concrete-policies/royalty-policy/royalty-policy-v1.pact"
      )),
      "concrete-policies/collection-policy/collection-policy-v1.pact" => Some(include_str!(
        "../../assets/marmalade-v2/concrete-policies/collection-policy/collection-policy-v1.pact"
      )),
      "concrete-policies/guard-policy/guard-policy-v1.pact" => Some(include_str!(
        "../../assets/marmalade-v2/concrete-policies/guard-policy/guard-policy-v1.pact"
      )),
      "concrete-policies/non-updatable-uri-policy/non-updatable-uri-policy-v1.pact" => Some(include_str!(
        "../../assets/marmalade-v2/concrete-policies/non-updatable-uri-policy/non-updatable-uri-policy-v1.pact"
      )),
      _ => None,
    };
  }
  None
}

fn data_obj(fields: &[(&str, PactValue)]) -> PactValue {
  PactValue::Object(Arc::new(Object::from_fields(
    fields.iter().map(|(k, v)| (Field(Text::from(*k)), v.clone())),
  )))
}

fn namespaced_file(namespace: &str, name: &str, source: &str, data: PactValue) -> LocalFile {
  let trimmed = source.trim_start();
  let code = if trimmed.starts_with("(namespace ") {
    source.to_owned()
  } else {
    format!("(namespace \"{namespace}\")\n{source}")
  };
  LocalFile {
    name: name.to_owned(),
    code,
    data,
  }
}

const MARMALADE_CONTRACTS: &[(&str, &str)] = &[
  (
    "@marmalade-v2/ledger/ledger.interface.pact",
    include_str!("../../assets/marmalade-v2/ledger/ledger.interface.pact"),
  ),
  (
    "@marmalade-v2/ledger/ledger-v2.interface.pact",
    include_str!("../../assets/marmalade-v2/ledger/ledger-v2.interface.pact"),
  ),
  (
    "@marmalade-v2/policy-manager/sale.interface.pact",
    include_str!("../../assets/marmalade-v2/policy-manager/sale.interface.pact"),
  ),
  (
    "@marmalade-v2/policy-manager/policy-manager.pact",
    include_str!("../../assets/marmalade-v2/policy-manager/policy-manager.pact"),
  ),
  (
    "@marmalade-v2/ledger/ledger.pact",
    include_str!("../../assets/marmalade-v2/ledger/ledger.pact"),
  ),
  (
    "@marmalade-v2/marmalade-util/util-v1.pact",
    include_str!("../../assets/marmalade-v2/marmalade-util/util-v1.pact"),
  ),
  (
    "@marmalade-v2/concrete-policies/non-fungible-policy/non-fungible-policy-v1.pact",
    include_str!("../../assets/marmalade-v2/concrete-policies/non-fungible-policy/non-fungible-policy-v1.pact"),
  ),
  (
    "@marmalade-v2/concrete-policies/royalty-policy/royalty-policy-v1.pact",
    include_str!("../../assets/marmalade-v2/concrete-policies/royalty-policy/royalty-policy-v1.pact"),
  ),
  (
    "@marmalade-v2/concrete-policies/collection-policy/collection-policy-v1.pact",
    include_str!("../../assets/marmalade-v2/concrete-policies/collection-policy/collection-policy-v1.pact"),
  ),
  (
    "@marmalade-v2/concrete-policies/guard-policy/guard-policy-v1.pact",
    include_str!("../../assets/marmalade-v2/concrete-policies/guard-policy/guard-policy-v1.pact"),
  ),
  (
    "@marmalade-v2/concrete-policies/non-updatable-uri-policy/non-updatable-uri-policy-v1.pact",
    include_str!(
      "../../assets/marmalade-v2/concrete-policies/non-updatable-uri-policy/non-updatable-uri-policy-v1.pact"
    ),
  ),
];

fn kip_package() -> LocalPackage {
  let kip_data = data_obj(&[
    ("ns", PactValue::String(Text::from("kip"))),
    ("upgrade", PactValue::Bool(false)),
  ]);
  LocalPackage {
    namespace: NamespaceName(Text::from("kip")),
    admin: None,
    root_keysets: Vec::new(),
    keysets: Vec::new(),
    files: vec![
      namespaced_file(
        "kip",
        "@marmalade-kip/token-policy-v2.pact",
        include_str!("../../assets/marmalade-v2/kip/token-policy-v2.pact"),
        kip_data.clone(),
      ),
      namespaced_file(
        "kip",
        "@marmalade-kip/updatable-uri-policy-v1.pact",
        include_str!("../../assets/marmalade-v2/kip/updatable-uri-policy-v1.pact"),
        kip_data.clone(),
      ),
      namespaced_file(
        "kip",
        "@marmalade-kip/poly-fungible-v3.pact",
        include_str!("../../assets/marmalade-v2/kip/poly-fungible-v3.pact"),
        kip_data,
      ),
    ],
    accounts: Vec::new(),
  }
}

fn marmalade_v2_package() -> LocalPackage {
  let base_data = data_obj(&[
    ("ns", PactValue::String(Text::from("marmalade-v2"))),
    ("upgrade", PactValue::Bool(false)),
  ]);
  let upgrade_v1_data = data_obj(&[
    ("ns", PactValue::String(Text::from("marmalade-v2"))),
    ("upgrade", PactValue::Bool(true)),
    ("upgrade_version_1", PactValue::Bool(true)),
  ]);

  let mut files: Vec<LocalFile> = MARMALADE_CONTRACTS
    .iter()
    .map(|(name, src)| namespaced_file("marmalade-v2", name, src, base_data.clone()))
    .collect();

  // Matches [[package.deploy]] in salamaashoush/marmalade v2.0.0-pact.1.
  files.push(namespaced_file(
    "marmalade-v2",
    "@marmalade-v2/policy-manager/manager-init.pact",
    include_str!("../../assets/marmalade-v2/policy-manager/manager-init.pact"),
    base_data,
  ));
  files.push(namespaced_file(
    "marmalade-v2",
    "@marmalade-v2/ledger/ledger.pact#upgrade-v1",
    include_str!("../../assets/marmalade-v2/ledger/ledger.pact"),
    upgrade_v1_data.clone(),
  ));
  files.push(namespaced_file(
    "marmalade-v2",
    "@marmalade-v2/concrete-policies/guard-policy/guard-policy-v1.pact#upgrade-v1",
    include_str!("../../assets/marmalade-v2/concrete-policies/guard-policy/guard-policy-v1.pact"),
    upgrade_v1_data,
  ));

  let admin_ks = KeySetName::parse("marmalade-v2.marmalade-contract-admin")
    .unwrap_or_else(|| unreachable!("valid qualified keyset name"));

  LocalPackage {
    namespace: NamespaceName(Text::from("marmalade-v2")),
    admin: None,
    root_keysets: Vec::new(),
    keysets: vec![admin_ks],
    files,
    accounts: Vec::new(),
  }
}

/// The `marmalade-kip` and `marmalade-v2` packages in install order, matching
/// `salamaashoush/marmalade` `v2.0.0-pact.1` (including `manager-init` and the
/// v1 schema upgrades for `ledger` and `guard-policy-v1`).
#[must_use]
pub(crate) fn packages() -> Vec<LocalPackage> {
  vec![kip_package(), marmalade_v2_package()]
}

/// Prelude packages, plus `marmalade-kip` and `marmalade-v2` when needed.
#[must_use]
pub(crate) fn network_packages(include_marmalade: bool) -> Vec<LocalPackage> {
  let mut pkgs = prelude();
  if include_marmalade {
    pkgs.extend(packages());
  }
  pkgs
}

/// Cached [`TargetModules`] for static checks, codegen, and deploy planning.
pub(crate) fn target_modules(include_marmalade: bool) -> Result<TargetModules, String> {
  static BASE: OnceLock<Result<TargetModules, String>> = OnceLock::new();
  static WITH_MARMALADE: OnceLock<Result<TargetModules, String>> = OnceLock::new();

  let cell = if include_marmalade { &WITH_MARMALADE } else { &BASE };
  cell
    .get_or_init(|| TargetModules::development(&network_packages(include_marmalade)))
    .clone()
}

#[cfg(test)]
mod tests {
  use kda_pact_repl::check::Host as _;

  use super::target_modules;

  #[test]
  fn embedded_marmalade_installs_into_target_modules() {
    let target = target_modules(true).expect("embedded marmalade must install cleanly");
    assert!(
      target
        .module(&kda_pact_value::ModuleName::parse("marmalade-v2.ledger").unwrap())
        .is_some(),
      "missing marmalade-v2.ledger"
    );
    assert!(
      target
        .module(&kda_pact_value::ModuleName::parse("marmalade-v2.collection-policy-v1").unwrap())
        .is_some(),
      "missing marmalade-v2.collection-policy-v1"
    );
  }
}

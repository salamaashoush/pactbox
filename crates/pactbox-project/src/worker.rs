//! A project as one test worker deploys it to a remote network: into a
//! principal namespace of a key the worker made, so workers running at once
//! never share contract state, with every keyset the project declares
//! guarded by that key.

use crate::manifest::{GasPayer, KeysetDecl, Manifest, NamespaceTarget, NetworkKind, Predicate, SignerSource};

/// The signer a test worker's key goes by.
pub const WORKER_SIGNER: &str = "test-worker";

/// The environment variable `Secrets::env` answers with a test worker's
/// secret key.
pub const WORKER_KEY_VAR: &str = "PACT_TEST_WORKER_SECRET_KEY";

/// Who pays for a worker's deploy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerGas {
  /// The worker's own `k:` account, funded beforehand.
  Own,
  /// The network's `gas-payer`, signing with its own key.
  Network,
}

/// `manifest` with its remote network `network` deploying as the worker
/// whose key is `public`: every keyset guarded by that key alone, the home
/// namespace a principal namespace of one of them, and every signer but the
/// network's gas payer (with [`WorkerGas::Network`]) signing with the
/// worker's key.
///
/// # Errors
///
/// No such network, a local one, or [`WorkerGas::Network`] on a network
/// without a gas payer.
pub fn worker_manifest(manifest: &Manifest, network: &str, public: &str, gas: WorkerGas) -> Result<Manifest, String> {
  let mut out = manifest.clone();
  let worker_keyset = || KeysetDecl {
    keys: vec![WORKER_SIGNER.to_owned()],
    pred: Predicate::KeysAll,
  };
  for decl in out.keysets.values_mut() {
    *decl = worker_keyset();
  }
  if out.keysets.is_empty() {
    out.keysets.insert(WORKER_SIGNER.to_owned(), worker_keyset());
  }
  let namespace_keyset = out.keysets.keys().next().cloned().unwrap_or_default();
  let net = out
    .networks
    .get_mut(network)
    .ok_or_else(|| format!("pact.toml has no network `{network}`"))?;
  if !matches!(net.kind, NetworkKind::Remote(_)) {
    return Err(format!(
      "network `{network}` is local; its tests fork it rather than deploy per worker"
    ));
  }
  if !matches!(net.namespace, NamespaceTarget::Principal { .. }) {
    net.namespace = NamespaceTarget::Principal {
      keyset: namespace_keyset,
    };
  }
  let worker_key = SignerSource::Env {
    var: WORKER_KEY_VAR.to_owned(),
    public: Some(public.to_owned()),
  };
  let payer_signer = match gas {
    WorkerGas::Own => {
      net.gas_payer = Some(GasPayer {
        account: format!("k:{public}"),
        signer: WORKER_SIGNER.to_owned(),
      });
      None
    },
    WorkerGas::Network => Some(
      net
        .gas_payer
        .as_ref()
        .ok_or_else(|| {
          format!("network `{network}` funds no test account and has no `gas-payer` to deploy each worker with")
        })?
        .signer
        .clone(),
    ),
  };
  for (name, source) in &mut net.signers {
    if payer_signer.as_deref() != Some(name.as_str()) {
      *source = worker_key.clone();
    }
  }
  net.signers.insert(WORKER_SIGNER.to_owned(), worker_key);
  Ok(out)
}

#[cfg(test)]
mod tests {
  use super::*;

  const MANIFEST: &str = r#"
[project]
name = "app"
namespace = "app"
contracts = ["pact/**/*.pact"]

[keysets.admin]
keys = ["deployer", "auditor"]
pred = "keys-any"

[networks.testnet]
url = "https://api.example.com"
network-id = "testnet06"
namespace = "free"
gas-payer = { account = "k:payer", signer = "deployer" }

[networks.testnet.signers]
deployer = { env = "DEPLOYER_SECRET_KEY" }
auditor = { env = "AUDITOR_SECRET_KEY" }

[networks.local]
chains = 2
namespace = "app"

[networks.local.signers]
deployer = { dev = "sender00" }
auditor = { dev = "sender01" }
"#;

  fn manifest() -> Manifest {
    Manifest::parse("pact.toml", MANIFEST).unwrap()
  }

  fn worker_source() -> SignerSource {
    SignerSource::Env {
      var: WORKER_KEY_VAR.to_owned(),
      public: Some("ab".to_owned()),
    }
  }

  #[test]
  fn a_funded_worker_signs_and_pays_for_everything() {
    let out = worker_manifest(&manifest(), "testnet", "ab", WorkerGas::Own).unwrap();
    let net = &out.networks["testnet"];
    assert!(net.signers.values().all(|s| *s == worker_source()));
    assert_eq!(
      net.gas_payer,
      Some(GasPayer {
        account: "k:ab".to_owned(),
        signer: WORKER_SIGNER.to_owned()
      })
    );
    assert_eq!(out.keysets["admin"].keys, [WORKER_SIGNER]);
    assert_eq!(out.keysets["admin"].pred, Predicate::KeysAll);
    assert_eq!(
      net.namespace,
      NamespaceTarget::Principal {
        keyset: "admin".to_owned()
      }
    );
  }

  #[test]
  fn the_network_gas_payer_keeps_its_own_key() {
    let out = worker_manifest(&manifest(), "testnet", "ab", WorkerGas::Network).unwrap();
    let net = &out.networks["testnet"];
    assert_eq!(
      net.signers["deployer"],
      SignerSource::Env {
        var: "DEPLOYER_SECRET_KEY".to_owned(),
        public: None
      }
    );
    assert_eq!(net.signers["auditor"], worker_source());
    assert_eq!(net.gas_payer.as_ref().map(|g| g.account.as_str()), Some("k:payer"));
    assert_eq!(out.keysets["admin"].keys, [WORKER_SIGNER]);
  }

  #[test]
  fn refuses_a_local_network() {
    assert!(worker_manifest(&manifest(), "local", "ab", WorkerGas::Own).is_err());
  }
}

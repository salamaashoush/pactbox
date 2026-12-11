//! What runs each chain's blocks on this node. On a 3.2.1 network every
//! chain is Pact's. On a network only the Chainweb Revolution branch
//! defines, a node runs the Minimal provider on Minimal chains, an EVM
//! provider on each EVM chain configured in `payloadProviders` (external
//! Engine API or embedded reth), and no provider elsewhere, whose headers
//! are followed without payloads.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};

use pactbox_chainweb_evm::{
  Address, EvmPayload, EvmProvider, EvmStore, ExecutionEngine, HttpEngineClient, JwtSecret, ValidationPolicy,
};
use pactbox_chainweb_payload::{MinimalPayload, PayloadHash};
use pactbox_chainweb_provider::{MinimalConfig, MinimalProvider, MinimalStore};
use pactbox_chainweb_store::{Store, StoreError};
use pactbox_chainweb_version::{ChainId, ChainwebVersion, ProviderKind};

/// The provider of a chain on this node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainProvider {
  Pact,
  Minimal,
  Evm,
  /// No provider: the chain's headers are followed, its payloads not.
  Disabled,
}

impl ChainProvider {
  /// The provider `chain` runs on `version` with no explicit
  /// `payloadProviders` configuration (Pact on 3.2.1 networks; Minimal on
  /// Revolution Minimal chains; Disabled elsewhere).
  #[must_use]
  pub fn of(version: &ChainwebVersion, chain: ChainId) -> Self {
    Self::of_with(version, chain, &PayloadProviders::default())
  }

  /// The provider `chain` runs on `version` given `providers`.
  #[must_use]
  pub fn of_with(version: &ChainwebVersion, chain: ChainId, providers: &PayloadProviders) -> Self {
    if !version.is_revolution() {
      return Self::Pact;
    }
    match version.provider(chain) {
      Some(ProviderKind::Minimal) => Self::Minimal,
      Some(ProviderKind::Evm { .. }) if providers.has_evm(chain) => Self::Evm,
      _ => Self::Disabled,
    }
  }

  /// What the chain's provider is, as the service and P2P APIs see it;
  /// `None` for no provider.
  #[must_use]
  pub fn kind(self, version: &ChainwebVersion, chain: ChainId) -> Option<ProviderKind> {
    match self {
      Self::Pact => Some(ProviderKind::Pact),
      Self::Minimal | Self::Evm => version.provider(chain),
      Self::Disabled => None,
    }
  }
}

/// Configuration for one EVM chain's payload provider (`chainweb.payloadProviders.chain-<c>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvmChainConfig {
  /// External Engine API URI (e.g. `http://localhost:8551`).
  /// `None` selects embedded reth when compiled with the `evm` feature.
  pub engine_uri: Option<String>,
  /// 32-byte HS256 JWT secret for an external Engine API endpoint.
  pub jwt_secret: JwtSecret,
  /// Optional miner address (`suggestedFeeRecipient` and reward withdrawal).
  pub miner_address: Option<Address>,
  /// Decision D4 validation policy for received EVM blocks.
  pub validation: ValidationPolicy,
  /// Optional HTTP JSON-RPC listen address when running embedded reth.
  pub http_rpc: Option<SocketAddr>,
  /// Optional devp2p listen port when running embedded reth (`None` uses isolated
  /// no-op networking; `Some(port)` enables real devp2p on `port`).
  pub devp2p_port: Option<u16>,
  /// Optional devp2p bootnode enodes when running embedded reth with devp2p.
  pub bootnodes: Vec<String>,
}

impl Default for EvmChainConfig {
  fn default() -> Self {
    Self {
      // Embedded reth is the default when built with the `evm` feature (D5);
      // external-only builds keep upstream's default URI.
      engine_uri: if cfg!(feature = "evm") {
        None
      } else {
        Some("http://localhost:8551".to_owned())
      },
      jwt_secret: JwtSecret::ZERO,
      miner_address: None,
      validation: ValidationPolicy::Strict,
      http_rpc: None,
      devp2p_port: None,
      bootnodes: Vec::new(),
    }
  }
}

/// Per-chain payload provider configuration for Revolution networks.
#[derive(Clone, Default)]
pub struct PayloadProviders {
  pub minimal: MinimalConfig,
  pub evm: BTreeMap<ChainId, EvmChainConfig>,
  /// Pre-constructed engines (for embedded reth or in-process tests), taking
  /// precedence over [`EvmChainConfig::engine_uri`].
  pub engines: BTreeMap<ChainId, Arc<dyn ExecutionEngine>>,
}

impl std::fmt::Debug for PayloadProviders {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("PayloadProviders")
      .field("minimal", &self.minimal)
      .field("evm", &self.evm)
      .field("engines", &self.engines.keys().collect::<Vec<_>>())
      .finish()
  }
}

impl PayloadProviders {
  #[must_use]
  pub fn has_evm(&self, chain: ChainId) -> bool {
    self.evm.contains_key(&chain) || self.engines.contains_key(&chain)
  }

  /// Resolves the [`ExecutionEngine`] for `chain`.
  pub(crate) fn engine_for(&self, chain: ChainId) -> Result<Arc<dyn ExecutionEngine>, String> {
    if let Some(engine) = self.engines.get(&chain) {
      return Ok(Arc::clone(engine));
    }
    let cfg = self
      .evm
      .get(&chain)
      .ok_or_else(|| format!("chain {chain} has no EVM provider configured"))?;
    let uri = cfg.engine_uri.as_deref().ok_or_else(|| {
      format!(
        "chain {chain} has no engineUri and no embedded reth engine (build with `--features evm` or set engineUri)"
      )
    })?;
    Ok(Arc::new(HttpEngineClient::new(uri, cfg.jwt_secret)))
  }

  /// Launches an embedded stock `reth` instance for every configured EVM chain
  /// whose `engine_uri` is `None` (not already supplied in `self.engines`),
  /// sharing one tokio/reth runtime across all chains under `<data>/evm/`.
  ///
  /// # Errors
  ///
  /// Returns an error if an embedded chain is requested without the `evm`
  /// feature compiled in, or if any embedded `reth` instance fails to start.
  pub fn start_embedded(&mut self, version: &ChainwebVersion, data_dir: &Path) -> Result<(), String> {
    let to_launch: Vec<(ChainId, EvmChainConfig)> = self
      .evm
      .iter()
      .filter(|(c, cfg)| cfg.engine_uri.is_none() && !self.engines.contains_key(c))
      .map(|(&c, cfg)| (c, cfg.clone()))
      .collect();
    if to_launch.is_empty() {
      return Ok(());
    }
    #[cfg(feature = "evm")]
    {
      use pactbox_chainweb_reth::{EmbeddedReth, EmbeddedRethConfig, EmbeddedRethRuntime, NetworkMode};
      use std::net::{IpAddr, Ipv4Addr};

      let runtime = EmbeddedRethRuntime::new().map_err(|e| e.to_string())?;
      for (chain, cfg) in to_launch {
        let mut rcfg = EmbeddedRethConfig::new(
          version.clone(),
          chain,
          data_dir.join("evm").join(format!("chain-{}", chain.0)),
        );
        rcfg.http_rpc = cfg.http_rpc;
        if let Some(port) = cfg.devp2p_port {
          rcfg.network = NetworkMode::DevP2p {
            listen_addr: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port,
            discovery_port: port,
            bootnodes: cfg.bootnodes,
            secret_key: None,
          };
        }
        let engine = EmbeddedReth::launch(runtime.clone(), rcfg).map_err(|e| e.to_string())?;
        if let Some(addr) = engine.http_rpc_addr() {
          tracing::info!(target: "evm", chain = chain.0, "embedded reth HTTP JSON-RPC at http://{addr}");
        } else {
          tracing::info!(target: "evm", chain = chain.0, "embedded reth started (in-process Engine API)");
        }
        self.engines.insert(chain, Arc::new(engine));
      }
      Ok(())
    }
    #[cfg(not(feature = "evm"))]
    {
      let _ = (version, data_dir);
      let chains: Vec<String> = to_launch.iter().map(|(c, _)| c.0.to_string()).collect();
      Err(format!(
        "EVM chain(s) {} configured for embedded reth (no engineUri), but pactbox-chainweb-node was built without `--features evm`",
        chains.join(", ")
      ))
    }
  }
}

/// The store's Minimal payloads, as the Minimal provider keeps them.
pub(crate) struct MinimalPayloads(pub Store);

impl MinimalStore for MinimalPayloads {
  type Error = StoreError;

  fn payload(&self, hash: &PayloadHash) -> Result<Option<MinimalPayload>, StoreError> {
    self.0.minimal_payload(hash)
  }

  fn insert(&mut self, payload: &MinimalPayload) -> Result<(), StoreError> {
    self.0.insert_minimal_payload(payload)
  }
}

/// The store's validated EVM payloads, as the EVM provider keeps them.
pub(crate) struct EvmPayloads(pub Store);

impl EvmStore for EvmPayloads {
  type Error = StoreError;

  fn payload(&self, hash: &PayloadHash) -> Result<Option<EvmPayload>, StoreError> {
    let Some(bytes) = self.0.evm_payload(hash)? else {
      return Ok(None);
    };
    EvmPayload::decode_rlp(&bytes)
      .map(Some)
      .map_err(|e| StoreError::Corrupt(format!("EVM payload {hash}: {e}")))
  }

  fn insert(&mut self, payload: &EvmPayload) -> Result<(), StoreError> {
    self
      .0
      .insert_evm_payload(&payload.payload_hash(), &payload.encode_rlp())
  }
}

/// An EVM chain's provider on this node.
pub(crate) type EvmChain = EvmProvider<Arc<dyn ExecutionEngine>, EvmPayloads>;

/// A chain Pact does not run.
pub(crate) enum Other {
  Minimal(Box<Mutex<MinimalProvider<MinimalPayloads>>>),
  Evm(Box<Mutex<EvmChain>>),
  Disabled,
}

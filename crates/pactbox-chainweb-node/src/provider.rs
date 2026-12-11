//! What runs each chain's blocks on this node: the version's provider
//! kind for the chain (every chain of a 3.2.1 version is Pact's)
//! intersected with the node's `payloadProviders`, resolved once at start
//! into a [`Resolved`] map every part of the node reads. A chain with no
//! provider is followed header-only.

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pactbox_chainweb_evm::{
  Address, EvmPayload, EvmProvider, EvmStore, ExecutionEngine, HttpEngineClient, JwtSecret, ValidationPolicy,
};
use pactbox_chainweb_mempool::Limits;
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
  /// configuration ([`PayloadProviders::default`]).
  #[must_use]
  pub fn of(version: &ChainwebVersion, chain: ChainId) -> Self {
    Self::of_with(version, chain, &PayloadProviders::default())
  }

  /// The provider `chain` runs on `version` given `providers`.
  #[must_use]
  pub fn of_with(version: &ChainwebVersion, chain: ChainId, providers: &PayloadProviders) -> Self {
    providers
      .resolve_chain(version, chain, &PactChainConfig::default())
      .kind()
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

/// A Pact chain's configuration: upstream's Pact provider keys the node
/// acts on, which on a 3.2.1 configuration are the top-level `chainweb`
/// keys of the same names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PactChainConfig {
  /// `gasLimitOfBlock` and `minGasPrice`.
  pub limits: Limits,
  /// `reintroTxs`.
  pub reintroduce: bool,
  /// `mempoolP2p.enabled`.
  pub mempool_p2p: bool,
  /// `enableLocalTimeout`, with the node's `localTimeout`.
  pub local_timeout: Option<Duration>,
}

impl Default for PactChainConfig {
  fn default() -> Self {
    Self {
      limits: Limits::default(),
      reintroduce: true,
      mempool_p2p: true,
      local_timeout: None,
    }
  }
}

/// A chain's provider on this node, with its configuration.
#[derive(Clone)]
pub enum Configured {
  Pact(PactChainConfig),
  Minimal(MinimalConfig),
  Evm(EvmChainConfig),
  Disabled,
}

impl Configured {
  #[must_use]
  pub fn kind(&self) -> ChainProvider {
    match self {
      Self::Pact(_) => ChainProvider::Pact,
      Self::Minimal(_) => ChainProvider::Minimal,
      Self::Evm(_) => ChainProvider::Evm,
      Self::Disabled => ChainProvider::Disabled,
    }
  }
}

impl std::fmt::Debug for Configured {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{:?}", self.kind())
  }
}

/// Every chain of the version and what runs it on this node.
#[derive(Clone, Debug, Default)]
pub struct Resolved(BTreeMap<ChainId, Configured>);

impl Resolved {
  /// What runs `chain`; a chain the version does not define has no
  /// provider.
  #[must_use]
  pub fn get(&self, chain: ChainId) -> &Configured {
    self.0.get(&chain).unwrap_or(&Configured::Disabled)
  }

  #[must_use]
  pub fn kind(&self, chain: ChainId) -> ChainProvider {
    self.get(chain).kind()
  }

  /// The chains whose provider is `kind`.
  pub fn chains(&self, kind: ChainProvider) -> impl Iterator<Item = ChainId> + '_ {
    self
      .0
      .iter()
      .filter(move |(_, c)| c.kind() == kind)
      .map(|(&chain, _)| chain)
  }

  /// Each chain's provider kind.
  #[must_use]
  pub fn kinds(&self) -> BTreeMap<ChainId, ChainProvider> {
    self.0.iter().map(|(&c, p)| (c, p.kind())).collect()
  }

  pub fn iter(&self) -> impl Iterator<Item = (ChainId, &Configured)> + '_ {
    self.0.iter().map(|(&c, p)| (c, p))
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

/// The node's provider configuration, chain by chain.
#[derive(Clone, Default)]
pub struct PayloadProviders {
  /// The Minimal provider of every Minimal chain without one in
  /// `minimal_chains`.
  pub minimal: MinimalConfig,
  pub minimal_chains: BTreeMap<ChainId, MinimalConfig>,
  pub evm: BTreeMap<ChainId, EvmChainConfig>,
  /// Pre-constructed engines (for embedded reth or in-process tests), taking
  /// precedence over [`EvmChainConfig::engine_uri`].
  pub engines: BTreeMap<ChainId, Arc<dyn ExecutionEngine>>,
  /// The Pact chains the node runs; `None` runs what the network's
  /// reference node runs without a `payloadProviders` configuration:
  /// chainweb-node 3.2.1 every chain, the Revolution branch none.
  pub pact: Option<BTreeMap<ChainId, PactChainConfig>>,
  /// Chains the node runs no provider for, whatever their kind.
  pub disabled: BTreeSet<ChainId>,
}

impl std::fmt::Debug for PayloadProviders {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("PayloadProviders")
      .field("minimal", &self.minimal)
      .field("minimal_chains", &self.minimal_chains)
      .field("evm", &self.evm)
      .field("pact", &self.pact)
      .field("disabled", &self.disabled)
      .field("engines", &self.engines.keys().collect::<Vec<_>>())
      .finish()
  }
}

impl PayloadProviders {
  #[must_use]
  pub fn has_evm(&self, chain: ChainId) -> bool {
    self.evm.contains_key(&chain) || self.engines.contains_key(&chain)
  }

  /// Every chain of `version` and its provider, a Pact chain without its
  /// own configuration taking `pact`.
  #[must_use]
  pub fn resolve(&self, version: &ChainwebVersion, pact: &PactChainConfig) -> Resolved {
    Resolved(
      version
        .graph
        .chains()
        .map(|c| (c, self.resolve_chain(version, c, pact)))
        .collect(),
    )
  }

  fn resolve_chain(&self, version: &ChainwebVersion, chain: ChainId, pact: &PactChainConfig) -> Configured {
    if self.disabled.contains(&chain) || !version.graph.contains(chain) {
      return Configured::Disabled;
    }
    match version.provider(chain) {
      Some(ProviderKind::Pact) => match &self.pact {
        Some(chains) => chains
          .get(&chain)
          .cloned()
          .map_or(Configured::Disabled, Configured::Pact),
        None if version.is_revolution() => Configured::Disabled,
        None => Configured::Pact(pact.clone()),
      },
      Some(ProviderKind::Minimal) => {
        Configured::Minimal(self.minimal_chains.get(&chain).unwrap_or(&self.minimal).clone())
      },
      Some(ProviderKind::Evm { .. }) if self.has_evm(chain) => {
        Configured::Evm(self.evm.get(&chain).cloned().unwrap_or_default())
      },
      Some(ProviderKind::Evm { .. }) | None => Configured::Disabled,
    }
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

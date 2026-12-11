//! Launching one or more embedded stock `reth` instances in a single process.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use alloy_primitives::{B256, Bytes};
use alloy_rpc_types_engine::{
  ExecutionPayloadEnvelopeV4, ExecutionPayloadV3, ForkchoiceState, ForkchoiceUpdated, PayloadAttributes, PayloadId,
  PayloadStatus,
};
use pactbox_chainweb_evm::{
  BlockNumberOrTag, ETH_TIMEOUT, EngineError, EvmHeader, ExecutionEngine, FCU_TIMEOUT, GET_PAYLOAD_TIMEOUT,
  NEW_PAYLOAD_TIMEOUT, RpcLog, chain_spec,
};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use reth_db::{ClientVersion, init_db, mdbx::DatabaseArguments};
use reth_ethereum::{
  chainspec::ChainSpec,
  node::{
    EthereumEngineValidatorBuilder, EthereumNode,
    builder::{NodeBuilder, components::NoopNetworkBuilder},
    core::{
      args::{DatadirArgs, EngineArgs, NetworkArgs, RpcServerArgs},
      dirs::{DataDirPath, MaybePlatformPath},
      node_config::NodeConfig,
    },
    node::EthereumAddOns,
  },
  rpc::builder::{RethRpcModule, RpcModuleSelection},
  tasks::{Runtime, RuntimeBuilder, RuntimeConfig, TokioConfig},
};

use crate::engine_api::{CapturingEngineApiBuilder, InProcessEngine, InProcessEth, RethEthBridge};
use crate::evm::KadenaExecutorBuilder;
use crate::payload::KadenaPayloadServiceBuilder;

/// Default MDBX virtual address-space cap per chain (64 GiB instead of reth's
/// 8 TiB default so five EVM chains comfortably coexist in one process).
pub const DEFAULT_MDBX_MAX_SIZE: usize = 64 * 1024 * 1024 * 1024;

/// Default cross-block state cache per chain in MiB (256 MiB instead of reth's
/// 4 GiB default, keeping five chains within ~1.25 GiB).
pub const DEFAULT_CROSS_BLOCK_CACHE_MB: usize = 256;

/// Default `eth_getProof` block window, matching the Chainweb Revolution
/// sandbox (`--rpc.eth-proof-window=1024`).
pub const DEFAULT_ETH_PROOF_WINDOW: u64 = 1024;

/// Errors starting an embedded `reth` instance.
#[derive(Debug)]
pub struct LaunchError(pub String);

impl fmt::Display for LaunchError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

impl std::error::Error for LaunchError {}

/// Shared tokio + `reth` task/rayon runtime used by every embedded EVM chain in
/// a process (five chains on `evm-development` / `evm-testnet` share one
/// runtime and one set of rayon pools).
#[derive(Clone)]
pub struct EmbeddedRethRuntime {
  _owned_tokio: Option<Arc<tokio::runtime::Runtime>>,
  tokio_handle: tokio::runtime::Handle,
  reth_runtime: Runtime,
}

impl fmt::Debug for EmbeddedRethRuntime {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("EmbeddedRethRuntime").finish_non_exhaustive()
  }
}

impl EmbeddedRethRuntime {
  /// Builds a dedicated multi-threaded tokio runtime and a shared `reth`
  /// [`Runtime`] over it.
  ///
  /// # Errors
  ///
  /// Returns an error if the tokio or reth thread pools fail to start.
  pub fn new() -> Result<Self, LaunchError> {
    let rt = tokio::runtime::Builder::new_multi_thread()
      .enable_all()
      .thread_name("pactbox-reth")
      .build()
      .map_err(|e| LaunchError(format!("tokio runtime: {e}")))?;
    let handle = rt.handle().clone();
    let reth_runtime = build_reth_runtime(handle.clone())?;
    Ok(Self {
      _owned_tokio: Some(Arc::new(rt)),
      tokio_handle: handle,
      reth_runtime,
    })
  }

  /// Wraps an existing tokio runtime handle with a shared `reth` [`Runtime`].
  ///
  /// # Errors
  ///
  /// Returns an error if the reth runtime fails to initialise.
  pub fn from_tokio_handle(handle: tokio::runtime::Handle) -> Result<Self, LaunchError> {
    let reth_runtime = build_reth_runtime(handle.clone())?;
    Ok(Self {
      _owned_tokio: None,
      tokio_handle: handle,
      reth_runtime,
    })
  }

  #[must_use]
  pub fn tokio_handle(&self) -> &tokio::runtime::Handle {
    &self.tokio_handle
  }
}

fn build_reth_runtime(handle: tokio::runtime::Handle) -> Result<Runtime, LaunchError> {
  let cfg = RuntimeConfig::default().with_tokio(TokioConfig::ExistingHandle(handle));
  RuntimeBuilder::new(cfg)
    .build()
    .map_err(|e| LaunchError(format!("reth runtime: {e}")))
}

/// P2P networking mode for an embedded `reth` chain.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum NetworkMode {
  /// Disabled (`NoopNetworkBuilder`), for isolated devnets and tests.
  #[default]
  Noop,
  /// Real devp2p listener (with optional bootnodes and key path) for peering
  /// with external `kadena-reth` / `reth` nodes.
  DevP2p {
    listen_addr: IpAddr,
    port: u16,
    discovery_port: u16,
    bootnodes: Vec<String>,
    secret_key: Option<PathBuf>,
  },
}

/// Configuration for one embedded `reth` EVM chain.
#[derive(Clone, Debug)]
pub struct EmbeddedRethConfig {
  pub version: ChainwebVersion,
  pub chain: ChainId,
  pub datadir: PathBuf,
  /// Optional HTTP JSON-RPC bind address (e.g. `127.0.0.1:8545`, or port `0`
  /// for an ephemeral OS-assigned port). `None` disables the HTTP server.
  pub http_rpc: Option<SocketAddr>,
  pub network: NetworkMode,
  pub mdbx_max_size: usize,
  pub cross_block_cache_size_mb: usize,
  pub eth_proof_window: u64,
}

impl EmbeddedRethConfig {
  /// Sensible per-chain defaults with capped MDBX/cache sizes and isolated
  /// networking (`NetworkMode::Noop`).
  #[must_use]
  pub fn new(version: ChainwebVersion, chain: ChainId, datadir: PathBuf) -> Self {
    Self {
      version,
      chain,
      datadir,
      http_rpc: None,
      network: NetworkMode::Noop,
      mdbx_max_size: DEFAULT_MDBX_MAX_SIZE,
      cross_block_cache_size_mb: DEFAULT_CROSS_BLOCK_CACHE_MB,
      eth_proof_window: DEFAULT_ETH_PROOF_WINDOW,
    }
  }
}

/// A live in-process stock `reth` node driving one Chainweb EVM chain.
pub struct EmbeddedReth {
  chain: ChainId,
  runtime: EmbeddedRethRuntime,
  engine: Arc<dyn InProcessEngine>,
  eth: Arc<dyn InProcessEth>,
  http_addr: Option<SocketAddr>,
  // Held to keep RPC server handles alive for the lifetime of this node.
  _rpc_handles: reth_ethereum::node::builder::rpc::RethRpcServerHandles,
}

impl fmt::Debug for EmbeddedReth {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("EmbeddedReth")
      .field("chain", &self.chain)
      .field("http_addr", &self.http_addr)
      .finish_non_exhaustive()
  }
}

impl EmbeddedReth {
  /// Launches an embedded `reth` node for `config.chain` on `runtime`.
  ///
  /// # Errors
  ///
  /// Invalid chain spec, database open failure, port bind failure, or node
  /// launch failure.
  pub fn launch(runtime: EmbeddedRethRuntime, config: EmbeddedRethConfig) -> Result<Self, LaunchError> {
    let span = tracing::info_span!("embedded_reth", chain = config.chain.0);
    let _enter = span.enter();
    let handle = runtime.tokio_handle.clone();
    // Run the async launch inside the shared tokio runtime. If called from a
    // tokio worker thread, use `block_in_place` so we never panic on nested
    // `block_on`.
    if tokio::runtime::Handle::try_current().is_ok() {
      tokio::task::block_in_place(|| handle.block_on(Self::launch_async(runtime, config)))
    } else {
      handle.block_on(Self::launch_async(runtime, config))
    }
  }

  /// Actual bound HTTP JSON-RPC address, if HTTP RPC was enabled.
  #[must_use]
  pub const fn http_rpc_addr(&self) -> Option<SocketAddr> {
    self.http_addr
  }

  /// Chainweb chain id this embedded engine serves.
  #[must_use]
  pub const fn chain(&self) -> ChainId {
    self.chain
  }

  async fn launch_async(runtime: EmbeddedRethRuntime, config: EmbeddedRethConfig) -> Result<Self, LaunchError> {
    let (mut node_config, eth_chain_id, db) = prepare_node(&config)?;
    let engine_slot: Arc<OnceLock<Arc<dyn InProcessEngine>>> = Arc::new(OnceLock::new());
    let capturing = CapturingEngineApiBuilder::<EthereumEngineValidatorBuilder>::new(Arc::clone(&engine_slot));

    let (eth, http_addr, rpc_handles) = match config.network {
      NetworkMode::Noop => {
        node_config = node_config.with_network(build_noop_network_args()?);
        let components = EthereumNode::components()
          .executor(KadenaExecutorBuilder)
          .payload(KadenaPayloadServiceBuilder)
          .network(NoopNetworkBuilder::<reth_ethereum::network::EthNetworkPrimitives>::default());
        let add_ons = EthereumAddOns::default().with_engine_api(capturing);
        let handle = NodeBuilder::new(node_config)
          .with_database(db)
          .with_launch_context(runtime.reth_runtime.clone())
          .with_types::<EthereumNode>()
          .with_components(components)
          .with_add_ons(add_ons)
          .launch()
          .await
          .map_err(|e| LaunchError(format!("launch embedded reth (chain {}): {e}", config.chain.0)))?;
        let eth_api = handle.node.rpc_registry.eth_api().clone();
        let filter_api = handle.node.rpc_registry.eth_handlers().filter.clone();
        let http_addr = handle.node.rpc_server_handles.rpc.http_local_addr();
        let rpc_handles = handle.node.rpc_server_handles.clone();
        let eth: Arc<dyn InProcessEth> = Arc::new(RethEthBridge::new(eth_chain_id, eth_api, filter_api));
        (eth, http_addr, rpc_handles)
      },
      NetworkMode::DevP2p {
        listen_addr,
        port,
        discovery_port,
        bootnodes,
        secret_key,
      } => {
        let net = build_devp2p_network_args(listen_addr, port, discovery_port, &bootnodes, secret_key)?;
        node_config = node_config.with_network(net);
        let components = EthereumNode::components()
          .executor(KadenaExecutorBuilder)
          .payload(KadenaPayloadServiceBuilder);
        let add_ons = EthereumAddOns::default().with_engine_api(capturing);
        let handle = NodeBuilder::new(node_config)
          .with_database(db)
          .with_launch_context(runtime.reth_runtime.clone())
          .with_types::<EthereumNode>()
          .with_components(components)
          .with_add_ons(add_ons)
          .launch()
          .await
          .map_err(|e| LaunchError(format!("launch embedded reth (chain {}): {e}", config.chain.0)))?;
        let eth_api = handle.node.rpc_registry.eth_api().clone();
        let filter_api = handle.node.rpc_registry.eth_handlers().filter.clone();
        let http_addr = handle.node.rpc_server_handles.rpc.http_local_addr();
        let rpc_handles = handle.node.rpc_server_handles.clone();
        let eth: Arc<dyn InProcessEth> = Arc::new(RethEthBridge::new(eth_chain_id, eth_api, filter_api));
        (eth, http_addr, rpc_handles)
      },
    };

    let engine = engine_slot.get().cloned().ok_or_else(|| {
      LaunchError(format!(
        "embedded reth did not build EngineApi for chain {}",
        config.chain.0
      ))
    })?;

    Ok(Self {
      chain: config.chain,
      runtime,
      engine,
      eth,
      http_addr,
      _rpc_handles: rpc_handles,
    })
  }

  /// Runs `fut` on the shared runtime for at most `limit`, the budget the
  /// HTTP client gives the same call, so a stalled engine cannot hold the
  /// provider's lock.
  fn block_on<F, T>(&self, limit: Duration, method: &str, fut: F) -> Result<T, EngineError>
  where
    F: std::future::Future<Output = Result<T, EngineError>>,
  {
    let bounded = async {
      tokio::time::timeout(limit, fut)
        .await
        .map_err(|_| EngineError::Transport(format!("{method} timed out after {limit:?}")))?
    };
    if tokio::runtime::Handle::try_current().is_ok() {
      tokio::task::block_in_place(|| self.runtime.tokio_handle.block_on(bounded))
    } else {
      self.runtime.tokio_handle.block_on(bounded)
    }
  }
}

impl ExecutionEngine for EmbeddedReth {
  fn chain_id(&self) -> Result<u64, EngineError> {
    Ok(self.eth.chain_id())
  }

  fn block_by_number(&self, block: BlockNumberOrTag) -> Result<Option<EvmHeader>, EngineError> {
    self.block_on(ETH_TIMEOUT, "eth_getBlockByNumber", self.eth.block_by_number(block))
  }

  fn syncing(&self) -> Result<bool, EngineError> {
    self.eth.syncing()
  }

  fn logs(&self, block_number: u64) -> Result<Vec<RpcLog>, EngineError> {
    self.block_on(ETH_TIMEOUT, "eth_getLogs", self.eth.logs(block_number))
  }

  fn forkchoice_updated_v3(
    &self,
    state: ForkchoiceState,
    attributes: Option<PayloadAttributes>,
  ) -> Result<ForkchoiceUpdated, EngineError> {
    self.block_on(
      FCU_TIMEOUT,
      "engine_forkchoiceUpdatedV3",
      self.engine.forkchoice_updated_v3(state, attributes),
    )
  }

  fn new_payload_v4(
    &self,
    payload: ExecutionPayloadV3,
    versioned_hashes: Vec<B256>,
    parent_beacon_block_root: B256,
    execution_requests: Vec<Bytes>,
  ) -> Result<PayloadStatus, EngineError> {
    self.block_on(
      NEW_PAYLOAD_TIMEOUT,
      "engine_newPayloadV4",
      self
        .engine
        .new_payload_v4(payload, versioned_hashes, parent_beacon_block_root, execution_requests),
    )
  }

  fn get_payload_v4(&self, id: PayloadId) -> Result<ExecutionPayloadEnvelopeV4, EngineError> {
    self.block_on(
      GET_PAYLOAD_TIMEOUT,
      "engine_getPayloadV4",
      self.engine.get_payload_v4(id),
    )
  }
}

fn prepare_node(
  config: &EmbeddedRethConfig,
) -> Result<(NodeConfig<ChainSpec>, u64, Arc<reth_db::DatabaseEnv>), LaunchError> {
  let genesis = chain_spec(&config.version, config.chain).ok_or_else(|| {
    LaunchError(format!(
      "no EVM chain spec for {} chain {}",
      config.version.name, config.chain.0
    ))
  })?;
  let spec = Arc::new(ChainSpec::from_genesis(genesis));
  let eth_chain_id = spec.chain().id();

  let db_dir = config.datadir.join("db");
  std::fs::create_dir_all(&db_dir).map_err(|e| LaunchError(format!("create reth db dir {}: {e}", db_dir.display())))?;

  let db_args = DatabaseArguments::new(ClientVersion::default()).with_geometry_max_size(Some(config.mdbx_max_size));
  let db = Arc::new(init_db(&db_dir, db_args).map_err(|e| LaunchError(format!("init reth db: {e}")))?);

  let datadir = DatadirArgs {
    datadir: MaybePlatformPath::<DataDirPath>::from(config.datadir.clone()),
    static_files_path: None,
    rocksdb_path: None,
    pprof_dumps_path: None,
  };
  let rpc = build_rpc_args(config);
  let engine_args = EngineArgs {
    persistence_threshold: 0,
    memory_block_buffer_target: Some(0),
    cross_block_cache_size: config.cross_block_cache_size_mb,
    always_process_payload_attributes_on_canonical_head: true,
    ..Default::default()
  };

  let mut node_config = NodeConfig::new(spec).with_datadir_args(datadir).with_rpc(rpc);
  node_config.engine = engine_args;
  Ok((node_config, eth_chain_id, db))
}

fn build_rpc_args(config: &EmbeddedRethConfig) -> RpcServerArgs {
  let (http, http_addr, http_port, http_api) = if let Some(addr) = config.http_rpc {
    (
      true,
      addr.ip(),
      addr.port(),
      Some(RpcModuleSelection::Selection(
        [
          RethRpcModule::Eth,
          RethRpcModule::Net,
          RethRpcModule::Web3,
          RethRpcModule::Debug,
          RethRpcModule::Txpool,
          RethRpcModule::Rpc,
          RethRpcModule::Reth,
        ]
        .into_iter()
        .collect(),
      )),
    )
  } else {
    let def = RpcServerArgs::default();
    (false, def.http_addr, def.http_port, def.http_api)
  };
  RpcServerArgs {
    disable_auth_server: true,
    ipcdisable: true,
    rpc_eth_proof_window: config.eth_proof_window,
    http,
    http_addr,
    http_port,
    http_api,
    ..Default::default()
  }
}

fn build_noop_network_args() -> Result<NetworkArgs, LaunchError> {
  Ok(NetworkArgs {
    discovery: reth_ethereum::node::core::args::DiscoveryArgs {
      disable_discovery: true,
      disable_dns_discovery: true,
      ..Default::default()
    },
    nat: "none".parse().map_err(|e| LaunchError(format!("nat: {e}")))?,
    addr: IpAddr::V4(Ipv4Addr::LOCALHOST),
    port: 0,
    ..Default::default()
  })
}

fn build_devp2p_network_args(
  listen_addr: IpAddr,
  port: u16,
  discovery_port: u16,
  bootnodes: &[String],
  secret_key: Option<PathBuf>,
) -> Result<NetworkArgs, LaunchError> {
  let parsed_bootnodes = if bootnodes.is_empty() {
    None
  } else {
    let mut parsed = Vec::with_capacity(bootnodes.len());
    for node in bootnodes {
      let peer = node
        .parse()
        .map_err(|e| LaunchError(format!("invalid devp2p bootnode {node:?}: {e}")))?;
      parsed.push(peer);
    }
    Some(parsed)
  };
  Ok(NetworkArgs {
    addr: listen_addr,
    port,
    discovery: reth_ethereum::node::core::args::DiscoveryArgs {
      port: discovery_port,
      disable_dns_discovery: true,
      ..Default::default()
    },
    nat: "none".parse().map_err(|e| LaunchError(format!("nat: {e}")))?,
    p2p_secret_key: secret_key,
    bootnodes: parsed_bootnodes,
    ..Default::default()
  })
}

//! `pact server --chains`: a network of chains served as a Chainweb node,
//! through Chainweb's service API (`pactbox-chainweb-rest`), the network its
//! backend. Blocks are mined on demand, as the mining schedule decides
//! from the transactions sent and the blocks sealed, or only when asked
//! through the mining client's `/make-blocks`.
//!
//! The network lives on the server's one thread, as the single-chain
//! server's evaluator does.

use std::path::PathBuf;
use std::sync::Arc;

use pactbox_chainweb_rest::Backend;
use pactbox_network::{
  Backend as StorageBackend, BlockTime, ChainGraph, ChainwebVersion, ExecSettings, Fees, ForkHeight, LocalPackage,
  Miner, Mining, MiningPolicy, NetworkConfig,
};
use pactbox_vm::NamespacePolicy;
use tokio::sync::Notify;

/// When blocks are mined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiningMode {
  /// As the mining schedule decides, starting with two rounds.
  OnDemand(MiningPolicy),
  /// Only when `/make-blocks` asks.
  Manual,
}

/// What `pact server --chains` serves.
#[derive(Clone, Debug)]
pub struct NodeConfig {
  pub port: u16,
  pub graph: ChainGraph,
  pub network_id: String,
  /// Start every chain with the development genesis; without it there is
  /// no `coin` to pay gas with, so commands run without fees under the
  /// simple namespace policy.
  pub genesis: bool,
  pub mining: MiningMode,
  pub miner: Miner,
  /// Installed after genesis, which they need: `prelude()` by default.
  pub packages: Vec<LocalPackage>,
  /// Index the network and serve the index beside the service API.
  pub indexer: Option<NodeIndex>,
  /// Serve the SSE `/header/updates` and `/block/updates` streams.
  pub header_stream: bool,
  /// Persist each chain's Pact state as SQLite in this directory; `None`
  /// keeps chains in memory (with lock-free parallel `/local`).
  pub persist_dir: Option<PathBuf>,
  /// Run `Chainweb33`, post-quantum signatures, from genesis, which no
  /// network has yet.
  pub post_quantum: bool,
}

/// An index of the network the server runs, served beside its service
/// API: the Kadena GraphQL API on `/graphql` and, with `rest`,
/// chainweb-data's endpoints.
#[derive(Clone, Debug)]
pub struct NodeIndex {
  /// The index's file, which must belong to this network or not exist.
  pub database: std::path::PathBuf,
  pub rest: bool,
}

impl NodeConfig {
  /// Default configuration for a Chainweb Revolution (`evm-development`)
  /// simulator devnet: 98 chains (20 Pact + 5 EVM + 73 Minimal), genesis
  /// enabled, on-demand mining.
  #[must_use]
  pub fn evm_development(port: u16) -> Self {
    let version = ChainwebVersion::evm_development();
    Self {
      port,
      graph: version.graph,
      network_id: version.name,
      genesis: true,
      mining: MiningMode::OnDemand(MiningPolicy::devnet()),
      miner: Miner::none(),
      packages: Vec::new(),
      indexer: None,
      header_stream: true,
      persist_dir: None,
      post_quantum: false,
    }
  }

  /// The network the node runs: Chainweb's settings and limits, blocks
  /// created at the system clock's time.
  #[must_use]
  pub fn network(&self) -> NetworkConfig {
    let settings = if self.genesis {
      ExecSettings::chainweb()
    } else {
      ExecSettings {
        namespace_policy: NamespacePolicy::Simple,
        fees: Fees::None,
        ..ExecSettings::chainweb()
      }
    };
    let version = match self.network_id.as_str() {
      "evm-development" => ChainwebVersion::evm_development(),
      "evm-testnet" => ChainwebVersion::evm_testnet(),
      _ => ChainwebVersion {
        name: self.network_id.clone(),
        ..ChainwebVersion::development_with(self.graph.clone())
      },
    };
    NetworkConfig {
      version: if self.post_quantum {
        version.with_chainweb33(ForkHeight::Genesis)
      } else {
        version
      },
      backend: self
        .persist_dir
        .clone()
        .map_or(StorageBackend::Memory, StorageBackend::Sqlite),
      settings,
      genesis: self.genesis,
      mining: match self.mining {
        MiningMode::OnDemand(policy) => Mining::OnDemand(policy),
        MiningMode::Manual => Mining::Manual,
      },
      block_time: BlockTime::WallClock,
      miner: self.miner.clone(),
      packages: self.packages.clone(),
      ..NetworkConfig::development()
    }
  }
}

/// Asks the network for the rounds its schedule wants, whenever it said
/// to and whenever blocks or transactions arrive (`blocks` is woken for
/// both), and wakes `/listen` after each time. A round that cannot be
/// mined ends it: the next would fail on the same heads.
pub(crate) async fn produce_loop(backend: Arc<dyn Backend>, blocks: Arc<Notify>) {
  loop {
    let b = Arc::clone(&backend);
    let next = match tokio::task::spawn_blocking(move || b.produce()).await.ok().flatten() {
      Some(Ok(next)) => next,
      Some(Err(e)) => {
        eprintln!("pact server: mining stopped: {e}");
        return;
      },
      None => return,
    };
    blocks.notify_waiters();
    let woken = blocks.notified();
    tokio::pin!(woken);
    woken.as_mut().enable();
    match next {
      Some(wait) => {
        let _ = tokio::time::timeout(wait, woken).await;
      },
      None => woken.await,
    }
  }
}

/// Opens the index `index` names and starts its writer over the link to
/// the server's thread; the routes over it, and the writer.
pub(crate) fn index(
  index: &NodeIndex,
  version: ChainwebVersion,
  link: pactbox_chainweb_indexer::BackendLink,
  woken: std::sync::mpsc::Receiver<()>,
  host: String,
  log: &Arc<pactbox_chainweb_rest::AccessLog>,
) -> Result<(axum::Router, pactbox_chainweb_indexer::Indexer), String> {
  use pactbox_chainweb_indexer::graphql::{self, Api};
  use pactbox_chainweb_indexer::{BackendSource, Config, Indexer, Reader, rest};
  let config = Config::new(index.database.clone(), version.clone());
  let writer = Indexer::start(config, BackendSource::new(link.clone(), woken)).map_err(|e| e.to_string())?;
  let reader = Arc::new(Reader::open(&index.database).map_err(|e| e.to_string())?);
  let api = Api::new(
    Arc::clone(&reader),
    Some(Arc::new(link)),
    version.clone(),
    writer.events(),
    host,
  );
  let mut routes = graphql::router(api.schema(), Arc::clone(log));
  if index.rest {
    routes = routes.merge(rest::router(reader, version, Arc::clone(log)));
  }
  Ok((routes, writer))
}

/// Mounts Ethereum JSON-RPC 2.0 endpoints for every EVM chain on a Revolution
/// devnet (`POST /evm/{chain}` and `POST /chainweb/0.0/{version}/chain/{chain}/eth`).
#[cfg(feature = "evm")]
pub(crate) fn evm_router(
  backend: Arc<pactbox_network::NetworkBackend>,
  version: ChainwebVersion,
  blocks: Arc<Notify>,
) -> axum::Router {
  use axum::Router;
  use axum::body::{Body, Bytes};
  use axum::extract::{Path, State};
  use axum::http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN, CONTENT_TYPE,
  };
  use axum::http::{HeaderValue, StatusCode};
  use axum::response::Response;
  use axum::routing::post;
  use pactbox_network::ChainId;

  #[derive(Clone)]
  struct EvmState {
    backend: Arc<pactbox_network::NetworkBackend>,
    version: ChainwebVersion,
    blocks: Arc<Notify>,
  }

  fn with_cors(mut resp: Response) -> Response {
    let headers = resp.headers_mut();
    headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    headers.insert(ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("POST, OPTIONS"));
    headers.insert(ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("content-type"));
    resp
  }

  fn plain(status: StatusCode, msg: impl Into<String>) -> Response {
    let mut resp = Response::new(Body::from(msg.into()));
    *resp.status_mut() = status;
    resp
      .headers_mut()
      .insert(CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    with_cors(resp)
  }

  async fn preflight() -> Response {
    let mut resp = Response::new(Body::empty());
    *resp.status_mut() = StatusCode::NO_CONTENT;
    with_cors(resp)
  }

  async fn dispatch(state: EvmState, chain_raw: String, body: Bytes) -> Response {
    const MAX_EVM_BODY: usize = 4 * 1024 * 1024;
    if body.len() > MAX_EVM_BODY {
      return plain(StatusCode::PAYLOAD_TOO_LARGE, "JSON-RPC body exceeds 4 MiB");
    }
    let Ok(cid_num) = chain_raw.parse::<u32>() else {
      return plain(StatusCode::BAD_REQUEST, format!("invalid chain id `{chain_raw}`"));
    };
    let cid = ChainId(cid_num);
    if !matches!(
      state.backend.provider(cid),
      Some(pactbox_network::ProviderKind::Evm { .. })
    ) {
      return plain(StatusCode::NOT_FOUND, format!("chain {cid} is not an EVM chain"));
    }
    let Ok(text) = String::from_utf8(body.to_vec()) else {
      return plain(StatusCode::BAD_REQUEST, "JSON-RPC body must be valid UTF-8");
    };
    let backend = Arc::clone(&state.backend);
    let blocks = Arc::clone(&state.blocks);
    match tokio::task::spawn_blocking(move || backend.evm_rpc(cid, text)).await {
      Ok(Ok(json)) => {
        blocks.notify_waiters();
        let mut resp = Response::new(Body::from(json));
        *resp.status_mut() = StatusCode::OK;
        resp
          .headers_mut()
          .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        with_cors(resp)
      },
      Ok(Err(e)) => plain(StatusCode::INTERNAL_SERVER_ERROR, e.0),
      Err(e) => plain(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
  }

  async fn handle_short(State(state): State<EvmState>, Path(chain): Path<String>, body: Bytes) -> Response {
    dispatch(state, chain, body).await
  }

  async fn handle_chainweb(
    State(state): State<EvmState>,
    Path((ver, chain)): Path<(String, String)>,
    body: Bytes,
  ) -> Response {
    if ver != state.version.name {
      return plain(StatusCode::NOT_FOUND, format!("unknown version `{ver}`"));
    }
    dispatch(state, chain, body).await
  }

  let state = EvmState {
    backend,
    version,
    blocks,
  };
  Router::new()
    .route("/evm/{chain}", post(handle_short).options(preflight))
    .route(
      "/chainweb/0.0/{version}/chain/{chain}/eth",
      post(handle_chainweb).options(preflight),
    )
    .with_state(state)
}

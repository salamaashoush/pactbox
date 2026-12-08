//! `pactbox-chainweb-indexer`: the index of a remote node's chain, kept by
//! following the node's REST API, served as the Kadena GraphQL API on
//! `/graphql` and, when asked, as chainweb-data's endpoints.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use pactbox_chainweb_indexer::graphql::{self, Api};
use pactbox_chainweb_indexer::{Config, Indexer, Reader, RemoteSource, RemoteState, rest};
use pactbox_chainweb_rest::AccessLog;
use pactbox_chainweb_version::ChainwebVersion;

#[derive(Parser)]
#[command(
  name = "pactbox-chainweb-indexer",
  about = "Index a Chainweb node's chain and serve it"
)]
struct Args {
  /// The network: mainnet01, testnet04, testnet06, development or
  /// recap-development.
  #[arg(long)]
  chainweb_version: String,
  /// The node's service API, such as `http://localhost:1848`.
  #[arg(long)]
  node: String,
  /// The index's file.
  #[arg(long)]
  indexer_database: PathBuf,
  /// The port to serve on.
  #[arg(long, default_value_t = 3000)]
  service_port: u16,
  /// The interface to serve on.
  #[arg(long, default_value_t = IpAddr::V4(Ipv4Addr::LOCALHOST))]
  service_interface: IpAddr,
  /// The lowest height indexed; by default the `pact5` fork's.
  #[arg(long)]
  indexer_floor: Option<u64>,
  /// Index full history starting from each chain's genesis height.
  #[arg(long)]
  from_genesis: bool,
  /// Serve chainweb-data's endpoints (`/txs/...`, `/stats`) too.
  #[arg(long)]
  enable_indexer_rest: bool,
}

fn main() -> ExitCode {
  let args = Args::parse();
  match run(&args) {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      eprintln!("pactbox-chainweb-indexer: {e}");
      ExitCode::FAILURE
    },
  }
}

fn run(args: &Args) -> Result<(), String> {
  let version = ChainwebVersion::by_name(&args.chainweb_version)
    .ok_or_else(|| format!("unknown network `{}`", args.chainweb_version))?;
  let chains = u32::try_from(version.graph.order()).unwrap_or(1).max(1);
  // A block is due on some chain every block delay over the chain count.
  let poll = Duration::from_micros(version.block_delay) / chains;
  let mut config = Config::new(args.indexer_database.clone(), version.clone());
  config.floor = args.indexer_floor;
  config.from_genesis = args.from_genesis;
  let source = RemoteSource::new(&args.node, &version.name, poll);
  let indexer = Indexer::start(config, source).map_err(|e| e.to_string())?;
  let metrics = indexer.metrics();
  let reader = Arc::new(Reader::open(&args.indexer_database).map_err(|e| e.to_string())?);
  let state = Arc::new(RemoteState::new(&args.node, &version.name));
  let log = Arc::new(AccessLog::Stdout);
  let api = Api::new(
    Arc::clone(&reader),
    Some(state),
    version.clone(),
    indexer.events(),
    args.node.clone(),
  );
  let mut router =
    graphql::router(api.schema(), Arc::clone(&log)).merge(pactbox_chainweb_indexer::metrics::router(metrics));
  if args.enable_indexer_rest {
    router = router.merge(rest::router(reader, version, log));
  }
  let address = SocketAddr::new(args.service_interface, args.service_port);
  tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .map_err(|e| e.to_string())?
    .block_on(async move {
      let listener = tokio::net::TcpListener::bind(address)
        .await
        .map_err(|e| format!("{address}: {e}"))?;
      eprintln!("pactbox-chainweb-indexer: serving on http://{address}/graphql");
      axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
        .await
        .map_err(|e| e.to_string())
    })?;
  drop(indexer);
  Ok(())
}

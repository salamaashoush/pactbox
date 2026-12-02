//! `pact send`, `pact local` and `pact poll`: one-off requests to a
//! network of the project, built and signed from request YAML by
//! `kda-pact-api` as `pact request` builds them, and sent through
//! `NodeApi`, the client deploys use.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Args;
use kda_chainweb_sync::NodeApi;
use kda_pact_api::{ApiRequest, Command, LocalOptions, Payload, PollResponse, RequestKeys};
use kda_pact_crypto::PactHash;
use kda_pact_network::ChainId;
use kda_pact_project::{NetworkKind, ProjectFiles};

use crate::deploy::{network, project};

#[derive(Args)]
pub(crate) struct SendArgs {
  /// The request YAML, as `pact request` reads it; its `publicMeta`
  /// names the chain and its `networkId` must be the network's.
  request: PathBuf,

  /// The network in pact.toml to send to; needed when it has more than one.
  #[arg(long, value_name = "NAME")]
  network: Option<String>,

  /// Target a running `pact devnet` instance (defaults to `default` when
  /// passed without a value); works even outside a `pact.toml` project.
  #[arg(long, value_name = "INSTANCE", num_args = 0..=1, default_missing_value = "default")]
  devnet: Option<String>,
}

#[derive(Args)]
pub(crate) struct LocalArgs {
  #[command(flatten)]
  send: SendArgs,

  /// Run the whole transaction, gas purchase included, as `/local`'s
  /// preflight does.
  #[arg(long)]
  preflight: bool,
}

#[derive(Args)]
pub(crate) struct PollArgs {
  /// Request keys to poll for.
  #[arg(required = true)]
  keys: Vec<String>,

  /// The chain the commands were sent to.
  #[arg(long)]
  chain: u32,

  /// The network in pact.toml; needed when it has more than one.
  #[arg(long, value_name = "NAME")]
  network: Option<String>,

  /// Target a running `pact devnet` instance (defaults to `default` when
  /// passed without a value); works even outside a `pact.toml` project.
  #[arg(long, value_name = "INSTANCE", num_args = 0..=1, default_missing_value = "default")]
  devnet: Option<String>,
}

/// The node of the chosen network (or active devnet) and the id its commands carry.
fn resolve_node(name: Option<&str>, devnet: Option<&str>) -> Result<(NodeApi, String), String> {
  if let Some(instance) = devnet
    && let Some(active) = crate::devnet::active_devnet(Some(instance))?
  {
    return Ok((NodeApi::new(&active.endpoint, &active.network_id), active.network_id));
  }
  match project() {
    Ok(files) => node(&files, name),
    Err(err) if name.is_none() => {
      if let Some(active) = crate::devnet::active_devnet(None)? {
        return Ok((NodeApi::new(&active.endpoint, &active.network_id), active.network_id));
      }
      Err(err)
    },
    Err(err) => Err(err),
  }
}

/// The node of the chosen network and the id its commands carry.
fn node(files: &ProjectFiles, name: Option<&str>) -> Result<(NodeApi, String), String> {
  let name = network(&files.manifest, name, false)?;
  let net = &files.manifest.networks[&name];
  let (url, id) = match &net.kind {
    NetworkKind::Remote(r) => (r.url.clone(), r.network_id.clone()),
    NetworkKind::Local(l) => {
      if l.port == 0
        && let Ok(Some(active)) = crate::devnet::active_devnet(None)
      {
        (active.endpoint, active.network_id)
      } else {
        (format!("http://127.0.0.1:{}", l.port), "development".to_owned())
      }
    },
  };
  Ok((NodeApi::new(&url, &id), id))
}

/// The signed command a request file describes, and the chain it names.
fn command(path: &Path, network_id: &str) -> Result<(Command, ChainId), String> {
  let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
  let dir = path.parent().unwrap_or(Path::new(""));
  let command = ApiRequest::from_yaml(&text)
    .and_then(|r| r.signed_command(dir, crate::request::now()))
    .map_err(|e| e.to_string())?;
  let payload = Payload::from_json(&command.cmd).map_err(|e| e.to_string())?;
  if payload.network_id.as_deref() != Some(network_id) {
    return Err(format!(
      "the request's networkId is {}, not the network's {network_id}",
      payload.network_id.as_deref().unwrap_or("absent")
    ));
  }
  let chain = payload
    .meta
    .chain_id
    .parse::<u32>()
    .map(ChainId)
    .map_err(|_| format!("the request's publicMeta names no chain ({:?})", payload.meta.chain_id))?;
  Ok((command, chain))
}

fn finish(result: Result<String, String>) -> ExitCode {
  match result {
    Ok(out) => {
      crate::outln!("{out}");
      ExitCode::SUCCESS
    },
    Err(e) => {
      eprintln!("pact: {e}");
      ExitCode::FAILURE
    },
  }
}

pub(crate) fn send(args: &SendArgs) -> ExitCode {
  finish(
    resolve_node(args.network.as_deref(), args.devnet.as_deref()).and_then(|(mut api, id)| {
      let (command, chain) = command(&args.request, &id)?;
      let request_keys = api.send(chain, &[command]).map_err(|e| e.to_string())?;
      Ok(RequestKeys { request_keys }.to_json())
    }),
  )
}

pub(crate) fn local(args: &LocalArgs) -> ExitCode {
  finish(
    resolve_node(args.send.network.as_deref(), args.send.devnet.as_deref()).and_then(|(mut api, id)| {
      let (command, chain) = command(&args.send.request, &id)?;
      let options = LocalOptions {
        preflight: args.preflight,
        ..LocalOptions::default()
      };
      Ok(
        api
          .local(chain, &command, options)
          .map_err(|e| e.to_string())?
          .to_json(),
      )
    }),
  )
}

pub(crate) fn poll(args: &PollArgs) -> ExitCode {
  finish(
    resolve_node(args.network.as_deref(), args.devnet.as_deref()).and_then(|(mut api, _)| {
      let keys = args
        .keys
        .iter()
        .map(|k| PactHash::parse(k).ok_or_else(|| format!("{k} is not a request key")))
        .collect::<Result<Vec<_>, _>>()?;
      let results = api.poll(ChainId(args.chain), &keys).map_err(|e| e.to_string())?;
      Ok(PollResponse { results }.to_json())
    }),
  )
}

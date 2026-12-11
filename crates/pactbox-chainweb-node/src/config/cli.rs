//! chainweb-node's command line flags over the configuration, under its
//! names.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use clap::Args;
use pactbox_chainweb_evm::{Address, JwtSecret, ValidationPolicy};
use pactbox_chainweb_pact::Miner;
use pactbox_chainweb_store::ForkPruning;
use pactbox_chainweb_sync::PeerInfo;
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::decode_base64url;
use pactbox_num::Decimal;

use super::log::{Color, Format, Handle, Level};
use super::{Config, Rule, interface};

/// Flags given on the command line, which win over the files.
#[derive(Args, Clone, Debug, Default)]
pub struct Overrides {
  /// A configuration file, YAML or JSON; may be repeated, later files
  /// laid over earlier ones.
  #[arg(long = "config-file", help_heading = "Configuration")]
  pub config_files: Vec<PathBuf>,
  /// Print the configuration and exit.
  #[arg(long, help_heading = "Configuration")]
  pub print_config: bool,

  /// The network: mainnet01, testnet04, testnet06, development,
  /// recap-development, or the Chainweb Revolution branch's
  /// evm-development or evm-testnet.
  #[arg(short = 'v', long = "chainweb-version", help_heading = "Configuration")]
  pub chainweb_version: Option<String>,
  /// Where the node keeps its store.
  #[arg(long = "database-directory", help_heading = "Configuration")]
  pub database_directory: Option<PathBuf>,

  /// The host name or address peers reach the node at, which it announces;
  /// without one the node asks its peers which host they see.
  #[arg(long = "p2p-hostname", help_heading = "P2P Networking")]
  pub p2p_hostname: Option<String>,
  #[arg(long, help_heading = "P2P Networking")]
  pub p2p_port: Option<u16>,
  /// The interface the P2P API listens on: `*`, `*6` or an address.
  #[arg(long, help_heading = "P2P Networking")]
  pub p2p_interface: Option<String>,
  #[arg(long, help_heading = "P2P Networking")]
  pub p2p_max_session_count: Option<usize>,
  /// The most peers the peer database grows to.
  #[arg(long = "p2p-max-peer-count", help_heading = "P2P Networking")]
  pub p2p_max_peer_count: Option<usize>,
  /// How long a P2P session lasts, in seconds.
  #[arg(long, help_heading = "P2P Networking")]
  pub p2p_session_timeout: Option<u64>,
  /// A known peer, `[<peer id>@]<host>:<port>`; may be repeated.
  #[arg(long = "known-peer-info", help_heading = "P2P Networking")]
  pub known_peers: Vec<String>,
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "true",
    overrides_with = "disable_ignore_bootstrap_nodes",
    help_heading = "P2P Networking"
  )]
  pub enable_ignore_bootstrap_nodes: Option<bool>,
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "false",
    overrides_with = "enable_ignore_bootstrap_nodes",
    help_heading = "P2P Networking"
  )]
  pub disable_ignore_bootstrap_nodes: Option<bool>,

  /// The service API's port.
  #[arg(long = "service-port", help_heading = "Service API")]
  pub service_port: Option<u16>,
  /// The interface the service API listens on: `*`, `*6` or an address.
  #[arg(long = "service-interface", help_heading = "Service API")]
  pub service_interface: Option<String>,

  /// Serve the mining API, priming blocks for the configured miners.
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "true",
    overrides_with = "disable_mining_coordination",
    help_heading = "Mining"
  )]
  pub enable_mining_coordination: Option<bool>,
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "false",
    overrides_with = "enable_mining_coordination",
    help_heading = "Mining"
  )]
  pub disable_mining_coordination: Option<bool>,
  /// A miner's public key, hex: the miner is `k:` and the key; may be
  /// repeated, each a miner.
  #[arg(long = "mining-public-key", help_heading = "Mining")]
  pub mining_public_keys: Vec<String>,
  /// Work handed out and not solved within five minutes, beyond which
  /// work requests are refused.
  #[arg(long, help_heading = "Mining")]
  pub mining_request_limit: Option<usize>,
  #[arg(long, help_heading = "Mining")]
  pub mining_update_stream_limit: Option<usize>,
  /// Seconds an update stream stays open.
  #[arg(long, help_heading = "Mining")]
  pub mining_update_stream_timeout: Option<u64>,
  /// Microseconds between refills of primed blocks.
  #[arg(long, help_heading = "Mining")]
  pub mining_payload_refresh_delay: Option<u64>,
  /// Hold back the vote for the next fork number.
  #[arg(long, help_heading = "Mining")]
  pub mining_target_fork_override: bool,
  /// Mine in the node, for testing networks: blocks for the node's own
  /// miner, as the in-node schedule wants them. Needs mining coordination.
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "true",
    overrides_with = "disable_node_mining",
    help_heading = "Mining"
  )]
  pub enable_node_mining: Option<bool>,
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "false",
    overrides_with = "enable_node_mining",
    help_heading = "Mining"
  )]
  pub disable_node_mining: Option<bool>,
  /// The in-node miner's public key, hex: the miner is `k:` and the key.
  #[arg(long, help_heading = "Mining")]
  pub node_mining_public_key: Option<String>,
  /// Microseconds the in-node miner waits for more transactions after
  /// the first.
  #[arg(long, help_heading = "Mining")]
  pub node_mining_batch_period: Option<u64>,
  /// Blocks the in-node miner adds after the one that takes a
  /// transaction in.
  #[arg(long, help_heading = "Mining")]
  pub node_mining_confirmations: Option<u64>,
  /// Microseconds between the in-node miner's rounds of confirmations.
  #[arg(long, help_heading = "Mining")]
  pub node_mining_confirmation_period: Option<u64>,
  /// Microseconds without blocks or transactions before the in-node
  /// miner adds a block on every chain anyway; 0 for never.
  #[arg(long, help_heading = "Mining")]
  pub node_mining_idle_period: Option<u64>,
  /// The least microseconds between two of the in-node miner's blocks of
  /// one round.
  #[arg(long, help_heading = "Mining")]
  pub node_mining_cooldown: Option<u64>,

  /// Serve the header and block update streams.
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "true",
    overrides_with = "no_header_stream",
    help_heading = "Service API"
  )]
  pub header_stream: Option<bool>,
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "false",
    overrides_with = "header_stream",
    help_heading = "Service API"
  )]
  pub no_header_stream: Option<bool>,
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "true",
    overrides_with = "disable_tx_reintro",
    help_heading = "Mempool & Consensus"
  )]
  pub enable_tx_reintro: Option<bool>,
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "false",
    overrides_with = "enable_tx_reintro",
    help_heading = "Mempool & Consensus"
  )]
  pub disable_tx_reintro: Option<bool>,
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "true",
    overrides_with = "disable_mempool_p2p",
    help_heading = "Mempool & Consensus"
  )]
  pub enable_mempool_p2p: Option<bool>,
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "false",
    overrides_with = "enable_mempool_p2p",
    help_heading = "Mempool & Consensus"
  )]
  pub disable_mempool_p2p: Option<bool>,
  #[arg(long, help_heading = "Mempool & Consensus")]
  pub mempool_p2p_max_session_count: Option<usize>,
  /// Seconds a mempool session lasts.
  #[arg(long, help_heading = "Mempool & Consensus")]
  pub mempool_p2p_session_timeout: Option<u64>,
  /// Seconds between mempool syncs with a peer.
  #[arg(long, help_heading = "Mempool & Consensus")]
  pub mempool_p2p_poll_interval: Option<u64>,
  #[arg(long, help_heading = "Mempool & Consensus")]
  pub block_gas_limit: Option<u64>,
  #[arg(long, help_heading = "Mempool & Consensus")]
  pub min_gas_price: Option<String>,
  /// The deepest reorganisation the node follows.
  #[arg(long, help_heading = "Mempool & Consensus")]
  pub reorg_limit: Option<u64>,
  /// `True` or `False`: limit how long a `/local` call runs.
  #[arg(long, value_parser = haskell_bool, help_heading = "Service API")]
  pub enable_local_timeout: Option<bool>,
  /// Microseconds a `/local` call may run once limited.
  #[arg(long, allow_negative_numbers = true, help_heading = "Service API")]
  pub local_timeout: Option<i64>,

  /// Prune stale forks at start: none, headers, headers-checked or full.
  #[arg(long, help_heading = "Mempool & Consensus")]
  pub prune_chain_database: Option<ForkPruning>,

  /// Serve the backup API.
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "true",
    overrides_with = "disable_backup_api",
    help_heading = "Backup & Indexer"
  )]
  pub enable_backup_api: Option<bool>,
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "false",
    overrides_with = "enable_backup_api",
    help_heading = "Backup & Indexer"
  )]
  pub disable_backup_api: Option<bool>,
  /// Where backups go; by default `backups` in the database directory.
  #[arg(long, help_heading = "Backup & Indexer")]
  pub backup_directory: Option<PathBuf>,

  /// Index the chain and serve the Kadena GraphQL API on `/graphql`.
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "true",
    overrides_with = "disable_indexer",
    help_heading = "Backup & Indexer"
  )]
  pub enable_indexer: Option<bool>,
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "false",
    overrides_with = "enable_indexer",
    help_heading = "Backup & Indexer"
  )]
  pub disable_indexer: Option<bool>,
  /// The index; by default `index.sqlite` in the database directory.
  #[arg(long, help_heading = "Backup & Indexer")]
  pub indexer_database: Option<PathBuf>,
  /// The lowest height indexed; by default the `pact5` fork's.
  #[arg(long, help_heading = "Backup & Indexer")]
  pub indexer_floor: Option<u64>,
  /// Serve chainweb-data's endpoints (`/txs/...`, `/stats`) from the index.
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "true",
    overrides_with = "disable_indexer_rest",
    help_heading = "Backup & Indexer"
  )]
  pub enable_indexer_rest: Option<bool>,
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "false",
    overrides_with = "enable_indexer_rest",
    help_heading = "Backup & Indexer"
  )]
  pub disable_indexer_rest: Option<bool>,

  /// Minimal payload provider default redeem chain.
  #[arg(long, help_heading = "Payload Providers")]
  pub default_redeem_chain: Option<u32>,
  /// Minimal payload provider default redeem account (base64url).
  #[arg(long, help_heading = "Payload Providers")]
  pub default_redeem_account: Option<String>,
  /// Enable EVM payload providers (embedded reth by default) on all EVM chains
  /// of the selected network.
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "true",
    overrides_with = "disable_evm",
    help_heading = "Payload Providers"
  )]
  pub enable_evm: Option<bool>,
  /// Disable all EVM payload providers at runtime (follow EVM headers only).
  #[arg(
    long,
    num_args = 0,
    default_missing_value = "false",
    overrides_with = "enable_evm",
    help_heading = "Payload Providers"
  )]
  pub disable_evm: Option<bool>,
  /// External EVM Engine API URI for a chain: `<chain>=<uri>` (repeatable;
  /// empty URI selects embedded reth).
  #[arg(long = "evm-engine", help_heading = "Payload Providers")]
  pub evm_engines: Vec<String>,
  /// EVM Engine API JWT secret: `<hex>` (all EVM chains) or `<chain>=<hex>` (repeatable).
  #[arg(long = "evm-jwt-secret", help_heading = "Payload Providers")]
  pub evm_jwt_secrets: Vec<String>,
  /// EVM miner address: `<0xaddr>` (all EVM chains) or `<chain>=<0xaddr>` (repeatable).
  #[arg(long = "evm-miner-address", help_heading = "Payload Providers")]
  pub evm_miner_addresses: Vec<String>,
  /// D4 validation policy for EVM chains: `strict` (default) or `compat`.
  #[arg(long, help_heading = "Payload Providers")]
  pub evm_validation: Option<String>,
  /// HTTP JSON-RPC listen address for an embedded reth chain: `<chain>=<ip:port>` (repeatable).
  #[arg(long = "evm-http-rpc", help_heading = "Payload Providers")]
  pub evm_http_rpcs: Vec<String>,
  /// devp2p listen port for an embedded reth chain: `<chain>=<port>` (repeatable).
  #[arg(long = "evm-devp2p-port", help_heading = "Payload Providers")]
  pub evm_devp2p_ports: Vec<String>,
  /// devp2p bootnode enode for an embedded reth chain: `<chain>=<enode>` (repeatable).
  #[arg(long = "evm-bootnode", help_heading = "Payload Providers")]
  pub evm_bootnodes: Vec<String>,
  #[command(flatten)]
  pub disabled_chains: DisabledChains,

  /// quiet, error, warn, info or debug.
  #[arg(long, help_heading = "Logging")]
  pub log_level: Option<Level>,
  /// stdout, stderr or file:<path>.
  #[arg(long, help_heading = "Logging")]
  pub log_handle: Option<Handle>,
  /// text or json.
  #[arg(long, help_heading = "Logging")]
  pub log_format: Option<Format>,
  /// Color override populated from the global `--color` flag.
  #[arg(skip)]
  pub color: Option<Color>,
  /// `component:<component>:<level>`: the component's messages above the
  /// level are dropped; may be repeated.
  #[arg(long = "log-filter-rule", help_heading = "Logging")]
  pub log_filter_rules: Vec<Rule>,
  /// The level of components no rule names.
  #[arg(long, help_heading = "Logging")]
  pub log_filter_default: Option<Level>,
}

fn put<T: Clone>(slot: &mut T, value: Option<&T>) {
  if let Some(v) = value {
    *slot = v.clone();
  }
}

/// A `Bool` as chainweb-node's `option auto` flags read one: Haskell's
/// `read`, so `True` or `False`.
fn haskell_bool(text: &str) -> Result<bool, String> {
  match text.trim() {
    "True" => Ok(true),
    "False" => Ok(false),
    _ => Err(format!("cannot parse value `{text}'")),
  }
}

/// The last of an `--enable-` and `--disable-` pair given, or of an
/// `--<flag>` and `--no-<flag>` pair.
fn flag(enable: Option<bool>, disable: Option<bool>) -> Option<bool> {
  enable.or(disable)
}

impl Overrides {
  /// Lays the flags over `config`.
  ///
  /// # Errors
  ///
  /// A flag whose value does not read.
  pub fn apply(&self, config: &mut Config) -> Result<(), String> {
    put(&mut config.version, self.chainweb_version.as_ref());
    if let Some(d) = &self.database_directory {
      config.database_directory = Some(d.clone());
    }
    let p2p = &mut config.p2p;
    if let Some(h) = &self.p2p_hostname {
      p2p.hostname = (h != "0.0.0.0").then(|| h.clone());
    }
    put(&mut p2p.port, self.p2p_port.as_ref());
    if let Some(i) = &self.p2p_interface {
      p2p.interface = interface(i)?;
    }
    put(&mut p2p.max_session_count, self.p2p_max_session_count.as_ref());
    put(&mut p2p.max_peer_count, self.p2p_max_peer_count.as_ref());
    if let Some(t) = self.p2p_session_timeout {
      p2p.session_timeout = std::time::Duration::from_secs(t);
    }
    let mut peers = self
      .known_peers
      .iter()
      .map(|p| PeerInfo::parse(p).ok_or_else(|| format!("not [<peer id>@]<host>:<port>: {p}")))
      .collect::<Result<Vec<_>, _>>()?;
    peers.append(&mut p2p.peers);
    p2p.peers = peers;
    put(
      &mut p2p.ignore_bootstrap_nodes,
      flag(self.enable_ignore_bootstrap_nodes, self.disable_ignore_bootstrap_nodes).as_ref(),
    );
    put(&mut config.service.port, self.service_port.as_ref());
    if let Some(i) = &self.service_interface {
      config.service.interface = interface(i)?;
    }
    self.apply_mining(config);
    self.apply_rest(config)
  }

  fn apply_mining(&self, config: &mut Config) {
    let mining = &mut config.mining;
    put(
      &mut mining.enabled,
      flag(self.enable_mining_coordination, self.disable_mining_coordination).as_ref(),
    );
    let mut miners: Vec<Miner> = self
      .mining_public_keys
      .iter()
      .map(|k| Miner::new(format!("k:{k}"), [k.clone()]))
      .collect();
    miners.append(&mut mining.miners);
    mining.miners = miners;
    put(&mut mining.limit, self.mining_request_limit.as_ref());
    put(
      &mut mining.update_stream_limit,
      self.mining_update_stream_limit.as_ref(),
    );
    if let Some(t) = self.mining_update_stream_timeout {
      mining.update_stream_timeout = std::time::Duration::from_secs(t);
    }
    if let Some(d) = self.mining_payload_refresh_delay {
      mining.payload_refresh_delay = std::time::Duration::from_micros(d);
    }
    mining.target_fork_override |= self.mining_target_fork_override;
    let node = &mut mining.node;
    put(
      &mut node.enabled,
      flag(self.enable_node_mining, self.disable_node_mining).as_ref(),
    );
    if let Some(k) = &self.node_mining_public_key {
      node.miner = Miner::new(format!("k:{k}"), [k.clone()]);
    }
    let micros = |slot: &mut Duration, value: Option<u64>| {
      if let Some(v) = value {
        *slot = Duration::from_micros(v);
      }
    };
    let policy = &mut node.policy;
    micros(&mut policy.batch_period, self.node_mining_batch_period);
    put(&mut policy.confirmations, self.node_mining_confirmations.as_ref());
    micros(&mut policy.confirmation_period, self.node_mining_confirmation_period);
    micros(&mut policy.idle_period, self.node_mining_idle_period);
    micros(&mut policy.cooldown, self.node_mining_cooldown);
  }

  fn apply_rest(&self, config: &mut Config) -> Result<(), String> {
    put(
      &mut config.header_stream,
      flag(self.header_stream, self.no_header_stream).as_ref(),
    );
    put(
      &mut config.reintroduce,
      flag(self.enable_tx_reintro, self.disable_tx_reintro).as_ref(),
    );
    let mp = &mut config.mempool_p2p;
    put(
      &mut mp.enabled,
      flag(self.enable_mempool_p2p, self.disable_mempool_p2p).as_ref(),
    );
    put(&mut mp.max_session_count, self.mempool_p2p_max_session_count.as_ref());
    if let Some(t) = self.mempool_p2p_session_timeout {
      mp.session_timeout = std::time::Duration::from_secs(t);
    }
    if let Some(t) = self.mempool_p2p_poll_interval {
      mp.poll_interval = std::time::Duration::from_secs(t);
    }
    put(&mut config.block_gas_limit, self.block_gas_limit.as_ref());
    if let Some(p) = &self.min_gas_price {
      config.min_gas_price = Decimal::read_haskell(p).ok_or_else(|| format!("--min-gas-price {p}: not a number"))?;
    }
    put(&mut config.reorg_limit, self.reorg_limit.as_ref());
    put(&mut config.local_timeout.enabled, self.enable_local_timeout.as_ref());
    put(&mut config.local_timeout.micros, self.local_timeout.as_ref());
    put(&mut config.prune, self.prune_chain_database.as_ref());
    put(
      &mut config.backup.api,
      flag(self.enable_backup_api, self.disable_backup_api).as_ref(),
    );
    if let Some(d) = &self.backup_directory {
      config.backup.directory = Some(d.clone());
    }
    let ix = &mut config.indexer;
    put(
      &mut ix.enabled,
      flag(self.enable_indexer, self.disable_indexer).as_ref(),
    );
    if let Some(d) = &self.indexer_database {
      ix.database = Some(d.clone());
    }
    if let Some(f) = self.indexer_floor {
      ix.floor = Some(f);
    }
    put(
      &mut ix.rest,
      flag(self.enable_indexer_rest, self.disable_indexer_rest).as_ref(),
    );
    let log = &mut config.logging;
    put(&mut log.level, self.log_level.as_ref());
    put(&mut log.handle, self.log_handle.as_ref());
    put(&mut log.format, self.log_format.as_ref());
    put(&mut log.color, self.color.as_ref());
    put(&mut log.default, self.log_filter_default.as_ref());
    let mut rules = self.log_filter_rules.clone();
    rules.append(&mut log.rules);
    log.rules = rules;
    self.apply_providers(config)
  }

  fn apply_providers(&self, config: &mut Config) -> Result<(), String> {
    let version = pactbox_chainweb_version::ChainwebVersion::by_name(&config.version);
    let pp = &mut config.payload_providers;
    pp.disabled.extend(self.disabled_chains.0.iter().copied());
    if let Some(c) = self.default_redeem_chain {
      pp.minimal.redeem_chain = ChainId(c);
    }
    if let Some(a) = &self.default_redeem_account {
      pp.minimal.redeem_account =
        decode_base64url(a.as_bytes()).map_err(|e| format!("--default-redeem-account: {e}"))?;
    }
    match flag(self.enable_evm, self.disable_evm) {
      Some(true) => {
        let ver = version.ok_or_else(|| format!("--enable-evm: unknown network `{}`", config.version))?;
        for chain in ver.graph.chains() {
          if matches!(
            ver.provider(chain),
            Some(pactbox_chainweb_version::ProviderKind::Evm { .. })
          ) {
            pp.evm.entry(chain).or_default();
          }
        }
      },
      Some(false) => {
        pp.evm.clear();
      },
      None => {},
    }
    for spec in &self.evm_engines {
      let (cid, uri) = spec
        .split_once('=')
        .ok_or_else(|| format!("--evm-engine `{spec}`: expected <chain>=<uri>"))?;
      let chain = ChainId(
        cid
          .parse::<u32>()
          .map_err(|_| format!("--evm-engine `{spec}`: bad chain id"))?,
      );
      let entry = pp.evm.entry(chain).or_default();
      entry.engine_uri = if uri.is_empty() { None } else { Some(uri.to_owned()) };
    }
    for spec in &self.evm_jwt_secrets {
      if let Some((cid, hex)) = spec.split_once('=') {
        let chain = ChainId(
          cid
            .parse::<u32>()
            .map_err(|_| format!("--evm-jwt-secret `{spec}`: bad chain id"))?,
        );
        let secret = JwtSecret::parse(hex).map_err(|e| format!("--evm-jwt-secret `{spec}`: {e}"))?;
        pp.evm.entry(chain).or_default().jwt_secret = secret;
      } else {
        let secret = JwtSecret::parse(spec).map_err(|e| format!("--evm-jwt-secret: {e}"))?;
        for entry in pp.evm.values_mut() {
          entry.jwt_secret = secret;
        }
      }
    }
    for spec in &self.evm_miner_addresses {
      if let Some((cid, hex)) = spec.split_once('=') {
        let chain = ChainId(
          cid
            .parse::<u32>()
            .map_err(|_| format!("--evm-miner-address `{spec}`: bad chain id"))?,
        );
        let addr = Address::from_str(hex).map_err(|e| format!("--evm-miner-address `{spec}`: {e}"))?;
        pp.evm.entry(chain).or_default().miner_address = Some(addr);
      } else {
        let addr = Address::from_str(spec).map_err(|e| format!("--evm-miner-address: {e}"))?;
        for entry in pp.evm.values_mut() {
          entry.miner_address = Some(addr);
        }
      }
    }
    if let Some(policy) = &self.evm_validation {
      let parsed = match policy.as_str() {
        "strict" => ValidationPolicy::Strict,
        "compat" => ValidationPolicy::UpstreamCompat,
        other => return Err(format!("--evm-validation `{other}`: expected `strict` or `compat`")),
      };
      for entry in pp.evm.values_mut() {
        entry.validation = parsed;
      }
    }
    self.apply_embedded_evm(pp)
  }

  fn apply_embedded_evm(&self, pp: &mut crate::config::PayloadProvidersConfig) -> Result<(), String> {
    for spec in &self.evm_http_rpcs {
      let (chain, addr) = parse_chain_spec(spec, "--evm-http-rpc", "<chain>=<ip:port>")?;
      let parsed = addr.parse().map_err(|e| format!("--evm-http-rpc `{spec}`: {e}"))?;
      pp.evm.entry(chain).or_default().http_rpc = Some(parsed);
    }
    for spec in &self.evm_devp2p_ports {
      let (chain, port) = parse_chain_spec(spec, "--evm-devp2p-port", "<chain>=<port>")?;
      let parsed = port
        .parse::<u16>()
        .map_err(|e| format!("--evm-devp2p-port `{spec}`: {e}"))?;
      pp.evm.entry(chain).or_default().devp2p_port = Some(parsed);
    }
    for spec in &self.evm_bootnodes {
      let (chain, enode) = parse_chain_spec(spec, "--evm-bootnode", "<chain>=<enode>")?;
      pp.evm.entry(chain).or_default().bootnodes.push(enode.to_owned());
    }
    Ok(())
  }
}

/// chainweb-node's `--disable-chain-<c>`, one flag for each chain of every
/// known network, shown in help for chain 0 only.
#[derive(Clone, Debug, Default)]
pub struct DisabledChains(pub BTreeSet<ChainId>);

fn disable_flag(chain: u32) -> String {
  format!("disable-chain-{chain}")
}

impl clap::FromArgMatches for DisabledChains {
  fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
    let mut out = Self::default();
    out.update_from_arg_matches(matches)?;
    Ok(out)
  }

  fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
    for chain in super::known_chains() {
      if matches.try_get_one::<bool>(&disable_flag(chain)).ok().flatten() == Some(&true) {
        self.0.insert(ChainId(chain));
      }
    }
    Ok(())
  }
}

impl clap::Args for DisabledChains {
  fn augment_args(cmd: clap::Command) -> clap::Command {
    cmd.args(super::known_chains().map(|chain| {
      clap::Arg::new(disable_flag(chain))
        .long(disable_flag(chain))
        .action(clap::ArgAction::SetTrue)
        .help("disabled the payload provider for this chain")
        .help_heading("Payload Providers")
        .hide(chain != 0)
    }))
  }

  fn augment_args_for_update(cmd: clap::Command) -> clap::Command {
    Self::augment_args(cmd)
  }
}

fn parse_chain_spec<'a>(spec: &'a str, flag: &str, shape: &str) -> Result<(ChainId, &'a str), String> {
  let (cid, val) = spec
    .split_once('=')
    .ok_or_else(|| format!("{flag} `{spec}`: expected {shape}"))?;
  let chain = ChainId(
    cid
      .parse::<u32>()
      .map_err(|_| format!("{flag} `{spec}`: bad chain id"))?,
  );
  Ok((chain, val))
}

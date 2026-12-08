//! Human-TTY banners and operational summaries for `pactbox-chainweb-node`.
//!
//! All output here is gated by [`should_show_ui`] so pipes, CI, coding agents,
//! `--quiet`, `--log-level quiet`, and `--log-format json` remain completely
//! free of decorative chrome and ANSI escape sequences.

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use pactbox_chainweb_node::config::{Config, Format, Level};
use pactbox_chainweb_node::{ChainProvider, outln, ui};
use pactbox_chainweb_store::{Compacted, ForkPruning, Retention};
use pactbox_chainweb_version::ChainwebVersion;

/// Returns `true` when rich human-TTY banners and summaries should be printed.
pub(crate) fn should_show_ui(config: &Config) -> bool {
  ui::is_rich_tty() && !ui::is_quiet() && config.logging.format == Format::Text && config.logging.level != Level::Quiet
}

/// Shadow mode metadata shown in the startup banner.
pub(crate) struct ShadowSummary<'a> {
  pub reference: &'a str,
  pub every: u64,
  pub polls: usize,
  pub locals: usize,
}

/// Parameters for the `run` / `mine_alone` / `shadow` startup banner.
pub(crate) struct NodeBanner<'a> {
  pub version: &'a ChainwebVersion,
  pub config: &'a Config,
  pub data: &'a Path,
  pub service_addr: SocketAddr,
  pub p2p_addr: SocketAddr,
  pub peer_id: &'a str,
  pub announced: Option<&'a str>,
  pub standalone: bool,
  pub shadow: Option<ShadowSummary<'a>>,
}

/// Prints the styled startup banner for a running Chainweb node.
pub(crate) fn print_node_banner(banner: &NodeBanner<'_>) {
  if !should_show_ui(banner.config) {
    return;
  }
  let chains = banner.version.graph.order();
  let chain_word = if chains == 1 { "chain" } else { "chains" };
  let badge = if banner.shadow.is_some() {
    ui::badge_info("shadow")
  } else if banner.standalone {
    ui::badge_ok("mining")
  } else {
    ui::badge_ok("running")
  };
  ui::print_header(&format!(
    "Chainweb Node  {} {}  {badge}",
    ui::cyan(&banner.version.name),
    ui::dim(&format!("· {chains} {chain_word}")),
  ));

  let rows = node_banner_rows(banner);
  ui::print_kv_rows(&rows);
  outln!("");
}

fn node_banner_rows(banner: &NodeBanner<'_>) -> Vec<(&'static str, String)> {
  let service_url = format!("http://{}", banner.service_addr);
  let metrics_url = format!("{service_url}/metrics");
  let mut rows: Vec<(&'static str, String)> = vec![
    ("Endpoint", ui::url(&service_url)),
    (
      "P2P",
      format_p2p(banner.p2p_addr, banner.peer_id, banner.announced, banner.standalone),
    ),
    ("Database", ui::path(&ui::rel_path(banner.data))),
    (
      "Mining",
      format_mining(banner.config, banner.version, banner.standalone),
    ),
    ("Payload providers", format_providers(banner.version, banner.config)),
    ("Metrics", ui::url(&metrics_url)),
  ];

  if banner.config.indexer.enabled {
    let gql_url = format!("{service_url}/graphql");
    let value = if banner.config.indexer.rest {
      format!("{}  {}", ui::url(&gql_url), ui::dim("(+ REST)"))
    } else {
      ui::url(&gql_url)
    };
    rows.push(("Indexer", value));
  }

  if banner.config.backup.api {
    let backup_dir = banner
      .config
      .backup
      .directory
      .clone()
      .unwrap_or_else(|| banner.data.join("backups"));
    rows.push((
      "Backup API",
      format!("{}  {}", ui::badge_ok("enabled"), ui::path(&ui::rel_path(&backup_dir))),
    ));
  }

  if let Some(sh) = &banner.shadow {
    rows.push((
      "Shadow",
      format!(
        "{}  {}",
        ui::url(sh.reference),
        ui::dim(&format!(
          "every {}s · {} polls · {} locals",
          sh.every, sh.polls, sh.locals
        ))
      ),
    ));
  }

  rows
}

/// Prints the startup summary for `follow`.
pub(crate) fn print_follow_banner(
  version: &ChainwebVersion,
  config: &Config,
  data: &Path,
  start_desc: &str,
  max_height: Option<u64>,
  peer_count: usize,
  http_peers: bool,
) {
  if !should_show_ui(config) {
    return;
  }
  let chains = version.graph.order();
  let chain_word = if chains == 1 { "chain" } else { "chains" };
  ui::print_header(&format!(
    "Chainweb Follow  {} {}  {}",
    ui::cyan(&version.name),
    ui::dim(&format!("· {chains} {chain_word}")),
    ui::badge_info("sync"),
  ));
  let target = max_height.map_or_else(
    || ui::dim("continuous"),
    |h| format!("height {}", ui::number(&ui::format_int(h))),
  );
  let proto = if http_peers { "HTTP" } else { "HTTPS" };
  let peer_label = format!(
    "{} {}",
    ui::number(&ui::format_int(peer_count as u64)),
    ui::dim(&format!("known · {proto}"))
  );
  ui::print_kv_rows(&[
    ("Database", ui::path(&ui::rel_path(data))),
    ("Start", start_desc.to_owned()),
    ("Target", target),
    ("Peers", peer_label),
  ]);
  outln!("");
}

/// Prints the completion summary once `follow_cuts` finishes.
pub(crate) fn print_follow_done(
  config: &Config,
  elapsed: Duration,
  headers: u64,
  payloads: u64,
  sent: u64,
  refused: u64,
  headers_per_sec: &str,
) {
  if !should_show_ui(config) {
    return;
  }
  outln!(
    "\n{}",
    ui::success(&format!("Follow complete in {}", ui::format_duration(elapsed)))
  );
  ui::print_kv_rows(&[
    (
      "Stored",
      format!(
        "{} headers {} {} payloads {}",
        ui::number(&ui::format_int(headers)),
        ui::dim("·"),
        ui::number(&ui::format_int(payloads)),
        ui::dim(&format!("({headers_per_sec} headers/s)")),
      ),
    ),
    (
      "Requests",
      format!(
        "{} sent {}",
        ui::number(&ui::format_int(sent)),
        ui::dim(&format!("({} refused)", ui::format_int(refused))),
      ),
    ),
  ]);
}

/// Prints the startup and completion summary for `compact`.
pub(crate) fn print_compact_banner(version: &ChainwebVersion, config: &Config, data: &Path, retention: Retention) {
  if !should_show_ui(config) {
    return;
  }
  let chains = version.graph.order();
  let chain_word = if chains == 1 { "chain" } else { "chains" };
  ui::print_header(&format!(
    "Chainweb Compact  {} {}",
    ui::cyan(&version.name),
    ui::dim(&format!("· {chains} {chain_word}")),
  ));
  let mut scopes = Vec::new();
  if retention.pact {
    scopes.push("pact");
  }
  if retention.blocks {
    scopes.push("blocks");
  }
  if retention.transaction_index {
    scopes.push("tx-index");
  }
  let scope = if scopes.is_empty() {
    ui::dim("none")
  } else {
    scopes.join(", ")
  };
  ui::print_kv_rows(&[
    ("Database", ui::path(&ui::rel_path(data))),
    (
      "Depth",
      format!("{} {}", ui::number(&ui::format_int(retention.depth)), ui::dim("blocks")),
    ),
    ("Scope", scope),
  ]);
}

/// Prints the outcome of `compact`.
pub(crate) fn print_compact_result(config: &Config, retention: Retention, result: Option<&Compacted>) {
  if !should_show_ui(config) {
    return;
  }
  match result {
    None => {
      outln!(
        "\n{}",
        ui::info(&format!(
          "Not enough history to compact {} blocks deep",
          ui::format_int(retention.depth)
        ))
      );
    },
    Some(c) => {
      outln!(
        "\n{}",
        ui::success(&format!(
          "Compacted to height {}",
          ui::number(&ui::format_int(c.target))
        ))
      );
      let mut table = ui::Table::new(&["Store", "Dropped"]).right_align(1);
      table.row(["Pact rows", &ui::number(&ui::format_int(c.rows))]);
      table.row(["Payloads", &ui::number(&ui::format_int(c.payloads))]);
      table.row(["Headers", &ui::number(&ui::format_int(c.headers))]);
      table.row(["Tx index", &ui::number(&ui::format_int(c.transactions))]);
      table.print();
    },
  }
}

/// Prints a one-line summary after startup fork pruning.
pub(crate) fn print_prune_summary(config: &Config, mode: ForkPruning, dropped: u64) {
  if !should_show_ui(config) {
    return;
  }
  if dropped > 0 {
    outln!(
      "{}",
      ui::success(&format!(
        "Pruned {} stale block headers ({mode})",
        ui::number(&ui::format_int(dropped))
      ))
    );
  } else {
    outln!("{}", ui::info(&format!("No stale block headers to prune ({mode})")));
  }
}

/// Prints the completion line when `shadow` finishes with zero divergences.
pub(crate) fn print_shadow_done(config: &Config, max_height: u64, totals: &str) {
  if !should_show_ui(config) {
    return;
  }
  outln!(
    "\n{}",
    ui::success(&format!(
      "Shadow verified up to height {} {}",
      ui::number(&ui::format_int(max_height)),
      ui::dim(&format!("({totals})")),
    ))
  );
}

fn format_p2p(addr: SocketAddr, peer_id: &str, announced: Option<&str>, standalone: bool) -> String {
  let p2p_url = format!("https://{addr}");
  let short_id = ui::short_hex(peer_id, 8, 6);
  let mut meta = vec![format!("peer {short_id}")];
  if let Some(host) = announced {
    meta.push(host.to_owned());
  } else if standalone {
    meta.push("standalone".to_owned());
  }
  format!("{}  {}", ui::url(&p2p_url), ui::dim(&meta.join(" · ")))
}

fn format_mining(config: &Config, version: &ChainwebVersion, standalone: bool) -> String {
  let m = &config.mining;
  if !m.enabled {
    return ui::dim("disabled");
  }
  let mut details = Vec::new();
  if m.node.enabled {
    details.push("in-node".to_owned());
  }
  if standalone {
    details.push("standalone".to_owned());
  }
  let miner_count = m.miners.len() + usize::from(m.node.enabled && !m.node.miner.account.is_empty());
  if miner_count > 0 {
    let word = if miner_count == 1 { "miner" } else { "miners" };
    details.push(format!("{miner_count} {word}"));
  } else if version.is_revolution() {
    details.push("revolution".to_owned());
  }
  if details.is_empty() {
    ui::badge_ok("enabled")
  } else {
    format!("{}  {}", ui::badge_ok("enabled"), ui::dim(&details.join(" · ")))
  }
}

fn format_providers(version: &ChainwebVersion, config: &Config) -> String {
  let runtime = config.payload_providers.to_runtime();
  let mut pact = Vec::new();
  let mut minimal = Vec::new();
  let mut evm_embedded = Vec::new();
  let mut evm_external = Vec::new();
  let mut disabled = Vec::new();

  for chain in version.graph.chains() {
    match ChainProvider::of_with(version, chain, &runtime) {
      ChainProvider::Pact => pact.push(chain.0),
      ChainProvider::Minimal => minimal.push(chain.0),
      ChainProvider::Evm => {
        let external = config
          .payload_providers
          .evm
          .get(&chain)
          .is_some_and(|c| c.engine_uri.is_some());
        if external {
          evm_external.push(chain.0);
        } else {
          evm_embedded.push(chain.0);
        }
      },
      ChainProvider::Disabled => disabled.push(chain.0),
    }
  }

  let mut parts = Vec::new();
  if !pact.is_empty() {
    parts.push(format!(
      "{} {}",
      ui::cyan("Pact"),
      ui::dim(&format!("({})", ui::collapse_chains(&pact)))
    ));
  }
  if !minimal.is_empty() {
    parts.push(format!(
      "{} {}",
      ui::cyan("Minimal"),
      ui::dim(&format!("({})", ui::collapse_chains(&minimal)))
    ));
  }
  if !evm_embedded.is_empty() {
    parts.push(format!(
      "{} {}",
      ui::cyan("EVM"),
      ui::dim(&format!("({} · embedded reth)", ui::collapse_chains(&evm_embedded)))
    ));
  }
  if !evm_external.is_empty() {
    parts.push(format!(
      "{} {}",
      ui::cyan("EVM"),
      ui::dim(&format!("({} · external)", ui::collapse_chains(&evm_external)))
    ));
  }
  if !disabled.is_empty() {
    parts.push(ui::dim(&format!("headers-only ({})", ui::collapse_chains(&disabled))));
  }
  parts.join(&ui::dim(" · "))
}

#[cfg(test)]
mod tests {
  use super::*;
  use pactbox_chainweb_node::EvmChainConfig;
  use pactbox_chainweb_version::ChainId;

  #[test]
  fn provider_summary_formats_pact_and_revolution_networks() {
    console::set_colors_enabled(false);

    let cfg = Config::chainweb();
    let mainnet = ChainwebVersion::mainnet01();
    assert_eq!(format_providers(&mainnet, &cfg), "Pact (0–19)");

    let mut evm_cfg = Config::chainweb();
    let evm_dev = ChainwebVersion::evm_development();
    assert_eq!(
      format_providers(&evm_dev, &evm_cfg),
      "Minimal (25–97) · headers-only (0–24)"
    );

    evm_cfg.payload_providers.evm.insert(
      ChainId(20),
      EvmChainConfig {
        engine_uri: Some("http://127.0.0.1:8551".to_owned()),
        ..EvmChainConfig::default()
      },
    );
    evm_cfg.payload_providers.evm.insert(
      ChainId(21),
      EvmChainConfig {
        engine_uri: None,
        ..EvmChainConfig::default()
      },
    );
    assert_eq!(
      format_providers(&evm_dev, &evm_cfg),
      "Minimal (25–97) · EVM (21 · embedded reth) · EVM (20 · external) · headers-only (0–19, 22–24)"
    );
  }

  #[test]
  fn mining_summary_handles_disabled_and_enabled_modes() {
    console::set_colors_enabled(false);

    let mut cfg = Config::chainweb();
    let dev = ChainwebVersion::development();
    assert_eq!(format_mining(&cfg, &dev, false), "disabled");

    cfg.mining.enabled = true;
    cfg.mining.node.enabled = true;
    assert_eq!(format_mining(&cfg, &dev, true), " enabled   in-node · standalone");
  }

  #[test]
  fn node_banner_rows_include_core_and_optional_services() {
    console::set_colors_enabled(false);
    let mut cfg = Config::chainweb();
    cfg.indexer.enabled = true;
    cfg.indexer.rest = true;
    cfg.backup.api = true;
    let version = ChainwebVersion::development();
    let banner = NodeBanner {
      version: &version,
      config: &cfg,
      data: Path::new("/var/lib/chainweb"),
      service_addr: SocketAddr::from(([127, 0, 0, 1], 1848)),
      p2p_addr: SocketAddr::from(([127, 0, 0, 1], 1789)),
      peer_id: "177ee714d1103ae991994ee1b20f58ca",
      announced: Some("node.example.com:1789"),
      standalone: false,
      shadow: Some(ShadowSummary {
        reference: "http://127.0.0.1:2848",
        every: 10,
        polls: 4,
        locals: 1,
      }),
    };
    let rows = node_banner_rows(&banner);
    let keys: Vec<&str> = rows.iter().map(|(k, _)| *k).collect();
    assert_eq!(
      keys,
      vec![
        "Endpoint",
        "P2P",
        "Database",
        "Mining",
        "Payload providers",
        "Metrics",
        "Indexer",
        "Backup API",
        "Shadow",
      ]
    );
    assert_eq!(rows[0].1, "http://127.0.0.1:1848");
    assert_eq!(rows[5].1, "http://127.0.0.1:1848/metrics");
    assert!(rows[6].1.contains("/graphql"));
    assert!(rows[6].1.contains("+ REST"));
    assert!(rows[8].1.contains("http://127.0.0.1:2848"));
  }
}

//! The configuration as chainweb-node reads and prints it: its defaults
//! print as chainweb-node 3.2.1 prints them, files lay over them in turn,
//! flags over the files, keys chainweb-node does not have are reported,
//! a key the node does not act on is refused unless at its default, and
//! the P2P API's `GET /config` answers as chainweb-node 3.2.1 does.

#[cfg(test)]
mod tests {
  use std::net::{IpAddr, Ipv4Addr};
  use std::time::Duration;

  use clap::Parser;
  use pactbox_chainweb_node::config::{Config, Handle, Level, Loaded, LocalTimeout, Overrides};
  use pactbox_chainweb_store::ForkPruning;
  use tracing::Level as TracingLevel;

  const DEFAULTS: &str = include_str!("../src/config/defaults.yaml");

  #[derive(Parser)]
  struct Cli {
    #[command(flatten)]
    overrides: Overrides,
  }

  fn read(files: &[&str]) -> Result<Loaded, String> {
    let files: Vec<(String, String)> = files
      .iter()
      .enumerate()
      .map(|(i, t)| (format!("file{i}.yaml"), (*t).to_owned()))
      .collect();
    Loaded::read(&files)
  }

  /// chainweb-node's print, with the node's own keys (the in-node miner's
  /// schedule and the indexer) where they sort.
  #[test]
  fn the_defaults_print_as_chainweb_node_prints_them() {
    let loaded = read(&[]).expect("the defaults");
    let printed = DEFAULTS.split_once('\n').expect("a comment line").1;
    let node_mining = "    nodeMining:\n      enabled: false\n";
    assert!(printed.contains(node_mining));
    let printed = printed.replace(
      node_mining,
      "    nodeMining:\n      batchPeriod: 50000\n      confirmationPeriod: 1000000\n      confirmations: 5\n      \
       cooldown: 50000\n      enabled: false\n      idlePeriod: 10000000\n",
    );
    let header_stream = "  headerStream: false\n";
    let printed = printed.replace(
      header_stream,
      "  headerStream: false\n  indexer:\n    database: null\n    enabled: false\n    floor: null\n    rest: \
       false\n  localTimeout: 2000000\n",
    );
    assert_eq!(loaded.print(), printed);
    let c = &loaded.config;
    assert_eq!(c, &Config::chainweb());
    assert_eq!(c.version, "mainnet01");
    assert_eq!(c.service.port, 1848);
    assert_eq!(c.service.interface, IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    assert_eq!((c.p2p.port, c.p2p.hostname.as_deref()), (1789, None));
    assert_eq!((c.p2p.max_session_count, c.p2p.max_peer_count), (10, 50));
    assert_eq!(c.mining.limit, 1200);
    assert_eq!(c.mining.payload_refresh_delay, Duration::from_secs(15));
    assert_eq!(
      (c.throttling.global, c.throttling.put_peer, c.throttling.mempool),
      (50, 11, 20)
    );
    assert_eq!((c.block_gas_limit, c.reorg_limit), (150_000, 480));
    assert_eq!(c.mempool_p2p.poll_interval, Duration::from_secs(30));
    assert_eq!(c.logging.level, Level::Info);
    assert_eq!(
      c.local_timeout,
      LocalTimeout {
        enabled: false,
        micros: 2_000_000
      }
    );
    assert_eq!(c.local_timeout.limit(), None);
  }

  /// chainweb-node 3.2.1's `enableLocalTimeout` (`--enable-local-timeout`,
  /// read with Haskell's `read`), and the `localTimeout` in microseconds
  /// chainweb-node adds after it (`--local-timeout`, an `Int64`, which
  /// `timeout` takes as no limit when negative). `GET /config` answers as
  /// 3.2.1, without `localTimeout`.
  #[test]
  fn the_local_timeout_is_enabled_and_set() {
    let loaded = read(&["chainweb:\n  enableLocalTimeout: true\n"]).expect("supported");
    assert_eq!(loaded.config.local_timeout.limit(), Some(Duration::from_secs(2)));
    let published = loaded.published();
    assert!(published.contains("\"enableLocalTimeout\":true"), "{published}");
    assert!(!published.contains("\"localTimeout\""), "{published}");
    let loaded = read(&["chainweb:\n  localTimeout: 500000\n"]).expect("supported");
    assert_eq!(loaded.config.local_timeout.limit(), None);
    let loaded = read(&["chainweb:\n  enableLocalTimeout: true\n  localTimeout: 500000\n"]).expect("supported");
    assert_eq!(loaded.config.local_timeout.limit(), Some(Duration::from_millis(500)));
    let again = read(&[&loaded.print()]).expect("the printed configuration reads back");
    assert_eq!(again.config, loaded.config);
    assert!(read(&["chainweb:\n  localTimeout: 1.5\n"]).is_err());

    let flags = |args: &[&str]| {
      let mut config = Config::chainweb();
      let cli = Cli::try_parse_from(std::iter::once("node").chain(args.iter().copied())).map_err(|e| e.kind())?;
      cli.overrides.apply(&mut config).expect("the flags apply");
      Ok::<_, clap::error::ErrorKind>(config.local_timeout.limit())
    };
    assert_eq!(
      flags(&["--enable-local-timeout", "True"]),
      Ok(Some(Duration::from_secs(2)))
    );
    assert_eq!(
      flags(&["--enable-local-timeout", "True", "--local-timeout", "3000000"]),
      Ok(Some(Duration::from_secs(3)))
    );
    assert_eq!(
      flags(&["--enable-local-timeout", "True", "--local-timeout", "0"]),
      Ok(Some(Duration::ZERO))
    );
    assert_eq!(
      flags(&["--enable-local-timeout", "True", "--local-timeout", "-1"]),
      Ok(None)
    );
    assert_eq!(
      flags(&["--enable-local-timeout", "False", "--local-timeout", "1"]),
      Ok(None)
    );
    assert_eq!(
      flags(&["--enable-local-timeout", "true"]),
      Err(clap::error::ErrorKind::ValueValidation)
    );
    assert_eq!(
      flags(&["--enable-local-timeout"]),
      Err(clap::error::ErrorKind::InvalidValue)
    );
  }

  #[test]
  fn files_lay_over_each_other_and_flags_over_them() {
    let first = "
chainweb:
  chainwebVersion: development
  p2p:
    peer:
      hostaddress:
        hostname: node.example.com
        port: 1790
    peers:
    - id: null
      address:
        hostname: a.example.com
        port: 1789
  mining:
    coordination:
      enabled: true
      limit: 10
      miners:
      - account: k:aa
        predicate: keys-all
        public-keys: [aa]
  cuts:
    pruneChainDatabase: true
  minGasPrice: 2.0e-8
  throttling:
    global: 100.0
logging:
  logger:
    log_level: debug
  backend:
    handle: file:/tmp/node.log
    format: json
  filter:
    default: warn
    rules:
    - key: component
      value: pact
      level: debug
";
    let second = r#"{"chainweb": {"p2p": {"peers": [{"id": null, "address": {"hostname": "b.example.com", "port": 1789}}]}, "gasLimitOfBlock": 180000}, "databaseDirectory": "/var/db"}"#;
    let loaded = read(&[first, second]).expect("both read");
    let c = &loaded.config;
    assert_eq!(c.version, "development");
    assert_eq!(c.p2p.hostname.as_deref(), Some("node.example.com"));
    assert_eq!(c.p2p.port, 1790);
    let peers: Vec<String> = c.p2p.peers.iter().map(ToString::to_string).collect();
    assert_eq!(peers, ["b.example.com:1789", "a.example.com:1789"]);
    assert!(c.mining.enabled);
    assert_eq!(c.mining.limit, 10);
    assert_eq!(c.mining.miners[0].account, "k:aa");
    assert_eq!(c.prune, ForkPruning::Headers);
    assert_eq!(c.min_gas_price.normalize().to_string(), "0.00000002");
    assert_eq!(c.throttling.global, 100);
    assert_eq!(c.block_gas_limit, 180_000);
    assert_eq!(c.database_directory.as_deref(), Some(std::path::Path::new("/var/db")));
    assert_eq!(c.logging.handle, Handle::File("/tmp/node.log".into()));
    // The threshold holds every component; a rule holds its own to it.
    let targets = c.logging.targets();
    assert!(targets.would_enable("pact", &TracingLevel::DEBUG));
    assert!(!targets.would_enable("cut", &TracingLevel::INFO));
    assert!(targets.would_enable("cut", &TracingLevel::WARN));

    let cli = Cli::parse_from([
      "node",
      "--p2p-port",
      "1791",
      "--known-peer-info",
      "c.example.com:1789",
      "--disable-mining-coordination",
      "--mining-public-key",
      "bb",
      "--log-level",
      "warn",
      "--log-filter-rule",
      "component:cut:debug",
      "--prune-chain-database",
      "full",
      "--enable-backup-api",
      "--min-gas-price",
      "1.0e-7",
    ]);
    let mut config = c.clone();
    cli.overrides.apply(&mut config).expect("the flags apply");
    assert_eq!(config.p2p.port, 1791);
    assert_eq!(config.p2p.peers.len(), 3);
    assert!(!config.mining.enabled);
    assert_eq!(config.mining.miners[0].account, "k:bb");
    assert_eq!(config.logging.level, Level::Warn);
    assert!(!config.logging.targets().would_enable("cut", &TracingLevel::INFO));
    assert_eq!(config.prune, ForkPruning::Full);
    assert!(config.backup.api);
    assert_eq!(config.min_gas_price.normalize().to_string(), "0.0000001");
  }

  #[test]
  fn the_last_of_a_flag_pair_wins_and_node_mining_has_flags() {
    let cli = Cli::parse_from(["node", "--disable-tx-reintro", "--enable-tx-reintro"]);
    let mut config = Config::chainweb();
    cli.overrides.apply(&mut config).expect("the flags apply");
    assert!(config.reintroduce);
    let cli = Cli::parse_from([
      "node",
      "--enable-node-mining",
      "--node-mining-public-key",
      "cc",
      "--node-mining-confirmations",
      "2",
      "--node-mining-idle-period",
      "0",
    ]);
    let mut config = Config::chainweb();
    cli.overrides.apply(&mut config).expect("the flags apply");
    let node = &config.mining.node;
    assert!(node.enabled);
    assert_eq!(node.miner.account, "k:cc");
    assert_eq!(
      (node.policy.confirmations, node.policy.idle_period),
      (2, Duration::ZERO)
    );
    assert_eq!(node.policy.batch_period, Duration::from_millis(50));
    let cli = Cli::parse_from(["node", "--header-stream"]);
    let mut config = Config::chainweb();
    cli.overrides.apply(&mut config).expect("the flags apply");
    assert!(config.header_stream);
    let cli = Cli::parse_from(["node", "--header-stream", "--no-header-stream"]);
    cli.overrides.apply(&mut config).expect("the flags apply");
    assert!(!config.header_stream);
    let cli = Cli::parse_from([
      "node",
      "--enable-indexer",
      "--indexer-floor",
      "7",
      "--indexer-database",
      "/tmp/x.sqlite",
      "--enable-indexer-rest",
      "--disable-indexer-rest",
    ]);
    cli.overrides.apply(&mut config).expect("the flags apply");
    let ix = &config.indexer;
    assert!(ix.enabled && !ix.rest);
    assert_eq!(ix.floor, Some(7));
    assert_eq!(ix.database.as_deref(), Some(std::path::Path::new("/tmp/x.sqlite")));
    let loaded = read(&["chainweb:\n  indexer:\n    enabled: true\n    rest: true\n    floor: 3\n"]).expect("read");
    assert!(loaded.config.indexer.enabled && loaded.config.indexer.rest);
    assert_eq!(loaded.config.indexer.floor, Some(3));
    assert!(
      !loaded.published().contains("indexer"),
      "GET /config leaves the node's own keys out"
    );
  }

  /// The recorded node ran with `--enable-private`, which this node
  /// refuses since it does not implement it; otherwise the configuration
  /// is the recording's (`pactbox-chainweb-fixtures`'s README).
  #[test]
  fn get_config_answers_as_chainweb_node_does() {
    let recorded = std::fs::read_to_string(pactbox_chainweb_fixtures::path("development-service/config.json"))
      .expect("the recording");
    let mut loaded = read(&["chainweb:\n  backup:\n    api:\n      enabled: true\n"]).expect("read");
    let cli = Cli::parse_from([
      "node",
      "--chainweb-version",
      "development",
      "--database-directory",
      "/db",
      "--enable-mining-coordination",
      "--mining-public-key",
      "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca",
      "--service-port",
      "1848",
      "--service-interface",
      "0.0.0.0",
      "--p2p-port",
      "1789",
      "--log-level",
      "warn",
      "--header-stream",
    ]);
    cli.overrides.apply(&mut loaded.config).expect("the flags apply");
    assert_eq!(
      loaded.published(),
      recorded.trim_end().replace("\"private\":true", "\"private\":false")
    );
  }

  #[test]
  fn printing_writes_what_was_configured() {
    let mut loaded = read(&["chainweb:\n  reorgLimit: 100\n"]).expect("read");
    let cli = Cli::parse_from(["node", "--service-port", "1849", "--p2p-hostname", "me.example.com"]);
    cli.overrides.apply(&mut loaded.config).expect("the flags apply");
    let printed = loaded.print();
    assert!(printed.contains("  reorgLimit: 100\n"), "{printed}");
    assert!(printed.contains("    port: 1849\n"), "{printed}");
    assert!(printed.contains("        hostname: me.example.com\n"), "{printed}");
    let again = read(&[&printed]).expect("the printed configuration reads back");
    assert_eq!(again.config, loaded.config);
  }

  #[test]
  fn unknown_keys_are_reported_and_unsupported_ones_refused() {
    let loaded = read(&["chainweb:\n  noSuchKey: 1\n  p2p:\n    color: red\nextra: true\n"]).expect("read");
    assert_eq!(loaded.unknown, ["chainweb.noSuchKey", "chainweb.p2p.color", "extra"]);
    // At chainweb-node's default an unsupported key is what the node does.
    read(&["chainweb:\n  onlySyncPact: false\n  pactQueueSize: 2000\n"]).expect("defaults are fine");
    let refused = read(&["chainweb:\n  onlySyncPact: true\n  p2p:\n    private: true\n"]).expect_err("refused");
    assert!(refused.contains("chainweb.onlySyncPact"), "{refused}");
    assert!(refused.contains("chainweb.p2p.private"), "{refused}");
    let refused = read(&["logging:\n  filter:\n    rules:\n    - key: chain\n      value: '0'\n      level: debug\n"])
      .expect_err("refused");
    assert!(refused.contains("only the key component"), "{refused}");
    let refused = read(&["chainweb:\n  serviceApi:\n    port: many\n"]).expect_err("refused");
    assert!(refused.contains("chainweb.serviceApi.port"), "{refused}");
  }

  #[test]
  fn revolution_payload_providers_parse_layer_validate_and_mask() {
    use pactbox_chainweb_evm::{JwtSecret, ValidationPolicy};
    use pactbox_chainweb_node::config::PayloadProvidersConfig;
    use pactbox_chainweb_version::{ChainId, ChainwebVersion};
    use pactbox_value::json::Json;

    let yaml = include_str!("../../pactbox-chainweb-fixtures/revolution/config/payload-providers.yaml");
    let loaded = read(&[yaml]).expect("sandbox payload-providers.yaml parses");
    assert!(loaded.unknown.is_empty(), "{:?}", loaded.unknown);
    let pp = &loaded.config.payload_providers;
    assert_eq!(pp.minimal.redeem_chain, ChainId(0));
    assert_eq!(pp.minimal.redeem_account, b"0xd42d71cdc2A0a78fE7fBE7236c19925f62C442bA");
    assert_eq!(pp.evm.len(), 5);
    let c20 = &pp.evm[&ChainId(20)];
    assert_eq!(c20.engine_uri.as_deref(), Some("http://rev-evm-20:8551/"));
    assert_eq!(
      c20.jwt_secret.to_hex(),
      "10b45e8907ab12dd750f688733e73cf433afadfd2f270e5b75a6b8fff22dd352"
    );
    assert!(c20.miner_address.is_some());
    assert_eq!(c20.validation, ValidationPolicy::Strict);

    // Validates on evm-development, refuses on mainnet01.
    pp.validate(&ChainwebVersion::evm_development()).expect("valid");
    let wrong = pp
      .validate(&ChainwebVersion::mainnet01())
      .expect_err("refused on mainnet");
    assert!(wrong.contains("Wrong payload provider type configuration"), "{wrong}");

    // Layering `chain-21: null` disables chain 21 (fixing upstream's bug).
    let layered = read(&[yaml, "chainweb:\n  payloadProviders:\n    chain-21: null\n"]).expect("layered");
    assert_eq!(layered.config.payload_providers.evm.len(), 4);
    assert!(!layered.config.payload_providers.evm.contains_key(&ChainId(21)));

    // Print round-trips cleanly; 3.2.1 `published()` omits payloadProviders.
    let again = read(&[&loaded.print()]).expect("printed config reads back");
    assert_eq!(again.config.payload_providers, loaded.config.payload_providers);
    assert!(!loaded.published().contains("payloadProviders"));

    // Masking hides secrets and miner addresses.
    let mut tree = Json::parse(&format!(
      "{{\"default\":{{\"redeemAccount\":\"abc\",\"redeemChain\":0}},\"chain-20\":{{\"type\":\"evm\",\"engineJwtSecret\":\"{}\",\"minerAddress\":\"0x0000000000000000000000000000000000000001\"}}}}",
      c20.jwt_secret.to_hex()
    ))
    .expect("json");
    PayloadProvidersConfig::mask_json(&mut tree);
    assert_eq!(
      tree
        .get("default")
        .and_then(|d| d.get("redeemAccount"))
        .and_then(Json::as_str),
      Some("")
    );
    assert_eq!(
      tree
        .get("chain-20")
        .and_then(|c| c.get("engineJwtSecret"))
        .and_then(Json::as_str),
      Some(JwtSecret::ZERO.to_hex().as_str())
    );
    assert_eq!(
      tree.get("chain-20").and_then(|c| c.get("minerAddress")),
      Some(&Json::Null)
    );

    // CLI overrides apply cleanly.
    let mut cfg = Config::chainweb();
    let cli = Cli::parse_from([
      "node",
      "--evm-engine",
      "20=http://127.0.0.1:18720",
      "--evm-jwt-secret",
      "10b45e8907ab12dd750f688733e73cf433afadfd2f270e5b75a6b8fff22dd352",
      "--evm-miner-address",
      "0xd42d71cdc2A0a78fE7fBE7236c19925f62C442bA",
      "--evm-validation",
      "compat",
    ]);
    cli.overrides.apply(&mut cfg).expect("cli applies");
    assert_eq!(
      cfg.payload_providers.evm[&ChainId(20)].engine_uri.as_deref(),
      Some("http://127.0.0.1:18720")
    );
    assert_eq!(
      cfg.payload_providers.evm[&ChainId(20)].validation,
      ValidationPolicy::UpstreamCompat
    );
  }

  #[test]
  fn enable_and_disable_evm_configure_all_evm_chains_at_runtime() {
    use pactbox_chainweb_evm::ValidationPolicy;
    use pactbox_chainweb_version::ChainId;

    let mut cfg = Config::chainweb();
    let cli = Cli::parse_from([
      "node",
      "--chainweb-version",
      "evm-development",
      "--enable-evm",
      "--evm-engine",
      "20=http://127.0.0.1:18720",
      "--evm-validation",
      "compat",
    ]);
    cli.overrides.apply(&mut cfg).expect("enable-evm applies");
    assert_eq!(cfg.payload_providers.evm.len(), 5);
    assert_eq!(
      cfg.payload_providers.evm[&ChainId(20)].engine_uri.as_deref(),
      Some("http://127.0.0.1:18720")
    );
    // Remaining chains default to embedded reth (`None`) when built with `evm`.
    for c in 21..=24 {
      let entry = &cfg.payload_providers.evm[&ChainId(c)];
      assert_eq!(entry.validation, ValidationPolicy::UpstreamCompat);
      if cfg!(feature = "evm") {
        assert_eq!(entry.engine_uri, None);
      }
    }

    let disable = Cli::parse_from(["node", "--disable-evm"]);
    disable.overrides.apply(&mut cfg).expect("disable-evm applies");
    assert!(cfg.payload_providers.evm.is_empty());
  }

  /// Every chain's provider kind on `version` as `loaded` resolves it.
  fn kinds(
    loaded: &Loaded,
    version: &pactbox_chainweb_version::ChainwebVersion,
  ) -> std::collections::BTreeMap<u32, pactbox_chainweb_node::ChainProvider> {
    let c = &loaded.config;
    c.providers(version)
      .resolve(version, &c.pact_defaults())
      .kinds()
      .into_iter()
      .map(|(chain, kind)| (chain.0, kind))
      .collect()
  }

  /// With no `payloadProviders` every chain the version defines runs,
  /// except an EVM chain, which needs an engine: a 3.2.1 network runs
  /// Pact everywhere, evm-development Pact on 0 to 19 as well as Minimal.
  #[test]
  fn by_default_every_chain_runs_but_evm_chains_without_an_engine() {
    use pactbox_chainweb_node::ChainProvider::{Disabled, Minimal, Pact};
    use pactbox_chainweb_version::ChainwebVersion;

    let loaded = read(&[]).expect("the defaults");
    let mainnet = kinds(&loaded, &ChainwebVersion::mainnet01());
    assert!(mainnet.values().all(|k| *k == Pact), "{mainnet:?}");
    let dev = kinds(&loaded, &ChainwebVersion::evm_development());
    for (chain, kind) in &dev {
      let expected = match chain {
        0..=19 => Pact,
        20..=24 => Disabled,
        _ => Minimal,
      };
      assert_eq!(*kind, expected, "chain {chain}");
    }
    // evm-testnet has no Pact genesis payload to start from.
    let testnet = kinds(&loaded, &ChainwebVersion::evm_testnet());
    assert_eq!(testnet[&0], Disabled);
    assert_eq!(testnet[&25], Minimal);
  }

  /// PR #52's range keys, in a file and laid over in a later one: within
  /// one object the first key in key order names a chain, a later file
  /// replaces an earlier one's entry on the chains it names, `null`
  /// disables any kind, and `--disable-chain-<c>` wins over every file.
  #[test]
  fn range_keyed_providers_layer_as_upstream_lays_them() {
    use pactbox_chainweb_node::ChainProvider::{Disabled, Evm, Minimal, Pact};
    use pactbox_chainweb_node::config::ProviderEntry;
    use pactbox_chainweb_version::{ChainId, ChainwebVersion};

    let dev = ChainwebVersion::evm_development();
    let first = "chainweb:\n  payloadProviders:\n    '0-19':\n      type: pact\n      gasLimitOfBlock: 300000\n    20-24:\n      type: evm\n      engineUri: http://127.0.0.1:8551\n    25-:\n      type: minimal\n      redeemChain: 3\n";
    let loaded = read(&[first]).expect("ranges parse");
    let k = kinds(&loaded, &dev);
    assert_eq!(
      (k[&0], k[&19], k[&20], k[&24], k[&25], k[&97]),
      (Pact, Pact, Evm, Evm, Minimal, Minimal)
    );
    let runtime = loaded.config.providers(&dev);
    let pact = runtime.pact.as_ref().expect("Pact chains");
    assert_eq!(pact[&ChainId(7)].limits.block_gas_limit, 300_000);
    assert_eq!(runtime.minimal_chains[&ChainId(30)].redeem_chain, ChainId(3));

    // A later file: chain 5 and every EVM chain disabled, 20 given back
    // an engine, chain 7's gas limit from the top-level key.
    let second = "chainweb:\n  gasLimitOfBlock: 180000\n  payloadProviders:\n    '5': null\n    20-24: null\n    '7':\n      type: pact\n    chain-20:\n      type: evm\n      engineUri: http://127.0.0.1:9551\n";
    let layered = read(&[first, second]).expect("layered");
    let k = kinds(&layered, &dev);
    assert_eq!((k[&4], k[&5], k[&6]), (Pact, Disabled, Pact));
    assert_eq!((k[&20], k[&21], k[&24]), (Evm, Disabled, Disabled));
    let runtime = layered.config.providers(&dev);
    let pact = runtime.pact.as_ref().expect("Pact chains");
    assert_eq!(pact[&ChainId(7)].limits.block_gas_limit, 180_000);
    assert_eq!(pact[&ChainId(6)].limits.block_gas_limit, 300_000);
    assert_eq!(
      runtime.evm[&ChainId(20)].engine_uri.as_deref(),
      Some("http://127.0.0.1:9551")
    );
    // The earlier `0-19` lost 5 and 7 to the later file.
    let ranges: Vec<String> = layered
      .config
      .payload_providers
      .ranges
      .iter()
      .map(|(r, _)| r.to_string())
      .collect();
    assert!(ranges.contains(&"-4,6,8-19".to_owned()), "{ranges:?}");

    // `--disable-chain-<c>` wins over the files, whatever the kind.
    let mut cfg = layered.config.clone();
    let cli = Cli::parse_from(["node", "--disable-chain-6", "--disable-chain-20", "--disable-chain-30"]);
    cli.overrides.apply(&mut cfg).expect("flags apply");
    let disabled = cfg.providers(&dev).resolve(&dev, &cfg.pact_defaults());
    for chain in [6, 20, 30] {
      assert_eq!(disabled.kind(ChainId(chain)), Disabled, "chain {chain}");
    }
    assert_eq!(disabled.kind(ChainId(8)), Pact);

    // Within one object the first matching key in key order wins: `*`
    // sorts before `0-19`.
    let overlap = read(&["chainweb:\n  payloadProviders:\n    '*':\n      type: minimal\n    '25-':\n      type: minimal\n      redeemChain: 9\n"])
      .expect("overlapping ranges parse");
    assert!(matches!(
      overlap.config.payload_providers.entry(ChainId(30)),
      Some(ProviderEntry::Minimal(m)) if m.redeem_chain == ChainId(0)
    ));

    // The printed configuration reads back to the same providers.
    let again = read(&[&layered.print()]).expect("printed config reads back");
    assert_eq!(kinds(&again, &dev), kinds(&layered, &dev));
  }

  /// A provider of another kind than the version's for a chain is
  /// refused with chainweb-node's message, as are an unknown type and a
  /// key that is no chain range.
  #[test]
  fn a_provider_of_the_wrong_kind_is_refused_as_upstream_refuses_it() {
    use pactbox_chainweb_version::ChainwebVersion;

    let dev = ChainwebVersion::evm_development();
    let star = read(&["chainweb:\n  payloadProviders:\n    '*':\n      type: pact\n"]).expect("parses");
    let wrong = star.config.payload_providers.validate(&dev).expect_err("refused");
    assert_eq!(
      wrong,
      "Wrong payload provider type configuration for chain 20. Expected EvmProvider 1789 but found Pact"
    );
    let minimal = read(&["chainweb:\n  payloadProviders:\n    '0':\n      type: minimal\n"]).expect("parses");
    assert_eq!(
      minimal.config.payload_providers.validate(&dev).expect_err("refused"),
      "Wrong payload provider type configuration for chain 0. Expected PactProvider but found Minimal"
    );
    let unknown = read(&["chainweb:\n  payloadProviders:\n    '*':\n      type: cosmos\n"]).expect_err("refused");
    assert!(unknown.contains("Unknown provider type"), "{unknown}");
    let key = read(&["chainweb:\n  payloadProviders:\n    'some-chains':\n      type: pact\n"]).expect_err("refused");
    assert!(key.contains("failed to parse chain key"), "{key}");
    let unsupported =
      read(&["chainweb:\n  payloadProviders:\n    '0':\n      type: pact\n      allowReadsInLocal: true\n"])
        .expect_err("refused");
    assert!(
      unsupported.contains("allowReadsInLocal: not supported"),
      "{unsupported}"
    );
    // Pact everywhere is fine on a 3.2.1 network.
    star
      .config
      .payload_providers
      .validate(&ChainwebVersion::mainnet01())
      .expect("valid on mainnet");
  }

  /// On a 3.2.1 configuration the top-level Pact keys are every Pact
  /// chain's, and an entry overrides them for its chains alone.
  #[test]
  fn top_level_pact_keys_are_every_pact_chains_defaults() {
    use pactbox_chainweb_version::{ChainId, ChainwebVersion};

    let mainnet = ChainwebVersion::mainnet01();
    let loaded = read(&["chainweb:\n  gasLimitOfBlock: 200000\n  reintroTxs: false\n  payloadProviders:\n    chain-3:\n      type: pact\n      gasLimitOfBlock: 120000\n      reintroTxs: true\n"])
      .expect("parses");
    loaded.config.payload_providers.validate(&mainnet).expect("valid");
    let runtime = loaded.config.providers(&mainnet);
    let pact = runtime.pact.as_ref().expect("Pact chains");
    assert_eq!(pact.len(), 20);
    assert_eq!(pact[&ChainId(0)].limits.block_gas_limit, 200_000);
    assert!(!pact[&ChainId(0)].reintroduce);
    assert_eq!(pact[&ChainId(3)].limits.block_gas_limit, 120_000);
    assert!(pact[&ChainId(3)].reintroduce);
  }
}

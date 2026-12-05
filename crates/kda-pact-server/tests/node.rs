//! `pact server --chains`: a network of chains served as a Chainweb node,
//! driven only over HTTP, as tooling written for a node drives one.

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
  use std::sync::Arc;
  use std::time::Duration;

  use kda_pact_api::Command;
  use kda_pact_crypto::decode_base16;
  use kda_pact_network::genesis::{ACCOUNTS, Account};
  use kda_pact_network::{ChainGraph, ChainId, Miner, MiningPolicy, Tx, cap};
  use kda_pact_num::Decimal;
  use kda_pact_server::{MiningMode, NodeConfig, Server};
  use kda_pact_value::json::Json;
  use kda_pact_value::{DefPactId, Field, Object, PactValue};

  use crate::common::{Reply, post, request};

  async fn start(graph: ChainGraph, mining: MiningMode) -> u16 {
    let config = NodeConfig {
      port: 0,
      graph,
      network_id: "development".to_owned(),
      genesis: true,
      mining,
      miner: Miner::none(),
      packages: kda_pact_network::prelude(),
      indexer: None,
      header_stream: true,
      persist_dir: None,
      post_quantum: false,
    };
    let server = Server::bind_node(&config).await.unwrap();
    let port = server.local_addr().unwrap().port();
    tokio::spawn(server.run());
    port
  }

  /// Every block a batch is owed sealed within its `/send`: three
  /// confirmations reach every chain of the twenty-chain graph, so a
  /// proof can be asked for at once.
  const AT_ONCE: MiningMode = MiningMode::OnDemand(MiningPolicy {
    confirmations: 3,
    ..MiningPolicy::immediate()
  });

  fn pact(chain: u32, endpoint: &str) -> String {
    format!("/chainweb/0.0/development/chain/{chain}/pact/api/v1/{endpoint}")
  }

  fn now() -> i64 {
    i64::try_from(
      std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs(),
    )
    .unwrap()
  }

  fn secret(a: Account) -> [u8; 32] {
    decode_base16(a.secret_key.as_bytes()).unwrap().try_into().unwrap()
  }

  fn string(s: &str) -> PactValue {
    PactValue::String(s.into())
  }

  fn dec(s: &str) -> Decimal {
    Decimal::parse(s).unwrap()
  }

  /// A command for `chain`, created now, with a nonce of its own.
  fn command(tx: &Tx, chain: u32, nonce: &str) -> Command {
    let payload = tx.payload("development", ChainId(chain), now(), nonce);
    tx.command(&payload)
  }

  /// `code` paid for and signed by `payer`, unscoped.
  fn paid(code: &str, payer: Account) -> Tx {
    Tx::exec(code)
      .sender(payer.name)
      .signed_by(payer.public_key, secret(payer), Vec::new())
  }

  fn batch(cmds: &[&Command]) -> String {
    let cmds: Vec<String> = cmds.iter().map(|c| c.to_json()).collect();
    format!("{{\"cmds\":[{}]}}", cmds.join(","))
  }

  fn json(r: &Reply) -> Json {
    Json::parse(&r.body).unwrap_or_else(|| panic!("{} {}", r.status, r.body))
  }

  async fn send(port: u16, chain: u32, c: &Command) -> Reply {
    post(port, &pact(chain, "send"), &batch(&[c])).await
  }

  async fn listen(port: u16, chain: u32, c: &Command) -> Json {
    let r = post(port, &pact(chain, "listen"), &format!("{{\"listen\":\"{}\"}}", c.hash)).await;
    assert_eq!(r.status, 200, "{}", r.body);
    json(&r)
  }

  fn data(result: &Json) -> &Json {
    let r = result.get("result").unwrap();
    assert_eq!(
      r.get("status").and_then(Json::as_str),
      Some("success"),
      "{}",
      result.to_text()
    );
    r.get("data").unwrap()
  }

  fn gas(result: &Json) -> Decimal {
    match result.get("gas") {
      Some(Json::Number(n)) => dec(n),
      _ => panic!("no gas: {}", result.to_text()),
    }
  }

  async fn balance(port: u16, chain: u32, account: &str) -> Decimal {
    let c = command(
      &paid(&format!("(coin.get-balance \"{account}\")"), ACCOUNTS[9]),
      chain,
      &format!("balance-{account}"),
    );
    let r = post(port, &pact(chain, "local"), &c.to_json()).await;
    assert_eq!(r.status, 200, "{}", r.body);
    match data(&json(&r)) {
      Json::Number(n) => dec(n),
      j => match j.get("decimal").and_then(Json::as_str) {
        Some(d) => dec(d),
        None => panic!("not a balance: {}", j.to_text()),
      },
    }
  }

  /// `start` plus `delta` less `gas` at the default price.
  fn after(start: &Decimal, delta: &str, gas: &[Decimal]) -> Decimal {
    let price = dec("0.00000001");
    let mut d = start.add(&dec(delta));
    for g in gas {
      d = d.sub(&g.mul(&price));
    }
    d.normalize()
  }

  /// Moves `amount` from `sender00` on `source` to `sender01` on
  /// `target` over HTTP: the first step, its poll, the proof, the second
  /// step paid for by `sender01`, and both balances.
  async fn transfer(port: u16, source: u32, target: u32, amount: &str) {
    let [from, to, ..] = ACCOUNTS;
    let from_before = balance(port, source, from.name).await;
    let to_before = balance(port, target, to.name).await;
    let ks = PactValue::Object(Arc::new(Object::from_fields([(
      Field("ks".into()),
      PactValue::List(Arc::new([string(to.public_key)])),
    )])));
    let step0 = Tx::exec(format!(
      "(coin.transfer-crosschain \"{}\" \"{}\" (read-keyset \"ks\") \"{target}\" {amount})",
      from.name, to.name
    ))
    .data(ks)
    .sender(from.name)
    .signed_by(
      from.public_key,
      secret(from),
      vec![
        cap(
          "coin.TRANSFER_XCHAIN",
          vec![
            string(from.name),
            string(to.name),
            PactValue::Decimal(dec(amount)),
            string(&target.to_string()),
          ],
        )
        .unwrap(),
        cap("coin.GAS", Vec::new()).unwrap(),
      ],
    );
    let step0 = command(&step0, source, &format!("x-{source}-{target}"));
    let sent = send(port, source, &step0).await;
    assert_eq!(
      (sent.status, sent.body.clone()),
      (200, format!("{{\"requestKeys\":[\"{}\"]}}", step0.hash))
    );
    let polled = post(
      port,
      &pact(source, "poll"),
      &format!("{{\"requestKeys\":[\"{}\"]}}", step0.hash),
    )
    .await;
    let polled = json(&polled);
    let first = polled.get(&step0.hash.to_text()).expect("polled");
    data(first);
    let meta = first.get("metaData").expect("block metadata");
    assert!(meta.get("blockHash").is_some() && meta.get("blockHeight").is_some());
    let pact_id = first
      .get("continuation")
      .and_then(|c| c.get("pactId"))
      .and_then(Json::as_str)
      .unwrap()
      .to_owned();

    let spv = post(
      port,
      &format!("/chainweb/0.0/development/chain/{source}/pact/spv"),
      &format!("{{\"requestKey\":\"{}\",\"targetChainId\":\"{target}\"}}", step0.hash),
    )
    .await;
    assert_eq!(spv.status, 200, "{}", spv.body);
    assert_eq!(spv.header("content-type"), Some("application/json;charset=utf-8"));
    let proof = Json::parse(&spv.body)
      .and_then(|j| j.as_str().map(str::to_owned))
      .unwrap();

    let step1 = Tx::cont(DefPactId(pact_id.as_str().into()), 1)
      .proof(proof)
      .sender(to.name)
      .signed_by(to.public_key, secret(to), Vec::new());
    let step1 = command(&step1, target, &format!("y-{source}-{target}"));
    assert_eq!(send(port, target, &step1).await.status, 200);
    let second = listen(port, target, &step1).await;
    assert_eq!(data(&second).as_str(), Some("Write succeeded"));

    assert_eq!(
      balance(port, source, from.name).await.normalize(),
      after(&from_before, &format!("-{amount}"), &[gas(first)])
    );
    assert_eq!(
      balance(port, target, to.name).await.normalize(),
      after(&to_before, amount, &[gas(&second)])
    );
  }

  #[tokio::test]
  async fn a_cross_chain_transfer_over_http_on_three_chains() {
    let port = start(ChainGraph::triangle(), AT_ONCE).await;
    transfer(port, 0, 1, "1.5").await;
  }

  #[tokio::test]
  async fn a_cross_chain_transfer_over_http_on_twenty_chains() {
    let port = start(ChainGraph::twenty(), AT_ONCE).await;
    transfer(port, 0, 1, "2.0").await;
    transfer(port, 19, 7, "0.25").await;
  }

  #[tokio::test]
  async fn info_health_and_cut() {
    let port = start(ChainGraph::triangle(), AT_ONCE).await;
    let health = request(port, "GET", "/health-check", &[], "").await;
    assert_eq!((health.status, health.body.as_str()), (200, "Health check OK.\n"));
    assert_eq!(health.header("content-type"), Some("text/plain;charset=utf-8"));

    let info = request(port, "GET", "/info", &[], "").await;
    let info = json(&info);
    assert_eq!(info.get("nodeVersion").and_then(Json::as_str), Some("development"));
    assert_eq!(info.get("nodeNumberOfChains").map(Json::to_text).as_deref(), Some("3"));
    assert_eq!(
      info.get("nodeChains").map(Json::to_text).as_deref(),
      Some("[\"0\",\"1\",\"2\"]")
    );
    assert_eq!(
      info.get("nodeGraphHistory").map(Json::to_text).as_deref(),
      Some("[[0,[[0,[1,2]],[1,[0,2]],[2,[0,1]]]]]")
    );

    let cut = request(port, "GET", "/chainweb/0.0/development/cut", &[], "").await;
    assert_eq!(cut.status, 200);
    let cut = json(&cut);
    let hashes = cut.get("hashes").unwrap();
    let head0 = hashes.get("0").unwrap();
    let height = head0.get("height").map(Json::to_text).unwrap();
    assert_eq!(head0.get("hash").and_then(Json::as_str).map(str::len), Some(43));
    assert_eq!(cut.get("instance").and_then(Json::as_str), Some("development"));
    assert_eq!(cut.get("origin"), Some(&Json::Null));
    assert_eq!(
      cut.get("height").map(Json::to_text),
      Some((height.parse::<u64>().unwrap() * 3).to_string())
    );
  }

  /// Chain 0's head: its hash and height.
  async fn head(port: u16) -> (String, String) {
    let cut = json(&request(port, "GET", "/chainweb/0.0/development/cut", &[], "").await);
    let head = cut.get("hashes").and_then(|h| h.get("0")).unwrap();
    (
      head.get("hash").and_then(Json::as_str).unwrap().to_owned(),
      head.get("height").map(Json::to_text).unwrap(),
    )
  }

  #[tokio::test]
  async fn header_routes() {
    let port = start(ChainGraph::triangle(), AT_ONCE).await;
    let (hash, height) = head(port).await;
    let headers = "/chainweb/0.0/development/chain/0/header";
    let page = request(port, "GET", &format!("{headers}?limit=1"), &[], "").await;
    let page = json(&page);
    assert_eq!(page.get("limit").map(Json::to_text).as_deref(), Some("1"));
    assert!(
      page
        .get("next")
        .and_then(Json::as_str)
        .is_some_and(|n| n.starts_with("inclusive:")),
      "{}",
      page.to_text()
    );
    let object = [("Accept", "application/json;blockheader-encoding=object")];
    let one = request(port, "GET", &format!("{headers}/{hash}"), &object, "").await;
    assert_eq!(one.status, 200, "{}", one.body);
    assert_eq!(
      one.header("content-type"),
      Some("application/json;blockheader-encoding=object")
    );
    let one = json(&one);
    assert_eq!(one.get("hash").and_then(Json::as_str), Some(hash.as_str()));
    assert_eq!(one.get("chainwebVersion").and_then(Json::as_str), Some("development"));
    assert_eq!(one.get("height").map(Json::to_text), Some(height.clone()));
    let binary = request(port, "GET", &format!("{headers}/{hash}"), &[], "").await;
    // Two adjacent parents on the triangle: 318 bytes less one pair of 36.
    let encoded = binary.body.trim_matches('"');
    assert_eq!(
      kda_pact_crypto::decode_base64url(encoded.as_bytes()).map(|b| b.len()),
      Ok(282)
    );
    let octets = request(
      port,
      "GET",
      &format!("{headers}/{hash}"),
      &[("Accept", "application/octet-stream")],
      "",
    )
    .await;
    assert_eq!(octets.header("content-type"), Some("application/octet-stream"));
    let missing = request(
      port,
      "GET",
      &format!("{headers}/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
      &[],
      "",
    )
    .await;
    assert_eq!(
      (missing.status, missing.body.as_str()),
      (
        404,
        r#"{"key":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","reason":"key not found"}"#
      )
    );
    let branch = request(
      port,
      "POST",
      &format!("{headers}/branch"),
      &[("Content-Type", "application/json")],
      &format!(r#"{{"lower":[],"upper":["{hash}"]}}"#),
    )
    .await;
    let branch = json(&branch);
    assert_eq!(
      branch.get("limit").map(Json::to_text),
      Some((height.parse::<u64>().unwrap() + 1).to_string())
    );
    assert_eq!(branch.get("next"), Some(&Json::Null));
  }

  #[tokio::test]
  async fn unknown_paths_and_bad_requests() {
    let port = start(ChainGraph::triangle(), AT_ONCE).await;
    assert_eq!(
      request(port, "GET", "/chainweb/0.0/mainnet01/cut", &[], "")
        .await
        .status,
      404
    );
    assert_eq!(post(port, &pact(3, "send"), "{}").await.status, 404);
    assert_eq!(request(port, "GET", &pact(0, "send"), &[], "").await.status, 405);
    let empty = post(
      port,
      &pact(0, "poll"),
      r#"{"requestKeys":["AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"]}"#,
    )
    .await;
    assert_eq!((empty.status, empty.body.as_str()), (200, "{}"));
    let bad_key = post(
      port,
      "/chainweb/0.0/development/chain/0/pact/spv",
      r#"{"requestKey":"AAAA","targetChainId":"1"}"#,
    )
    .await;
    assert_eq!(
      (bad_key.status, bad_key.body.as_str()),
      (400, "Request Key AAAA has incorrect hash of length 3")
    );
    let unknown = post(
      port,
      "/chainweb/0.0/development/chain/0/pact/spv",
      r#"{"requestKey":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","targetChainId":"1"}"#,
    )
    .await;
    assert_eq!(
      (unknown.status, unknown.body.as_str()),
      (
        400,
        "Transaction hash not found: \"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\""
      )
    );
  }

  #[tokio::test]
  async fn commands_are_validated_as_chainwebs_mempool_does() {
    let port = start(ChainGraph::triangle(), AT_ONCE).await;
    let payer = ACCOUNTS[3];
    let rejected = |r: &Reply, c: &Command, why: &str| {
      assert_eq!(
        (r.status, r.body.clone()),
        (
          400,
          format!(
            "One or more transactions were invalid: Transaction \"{}\" at index 0 failed with: {why}",
            c.hash
          )
        )
      );
      assert_eq!(r.header("content-type"), Some("text/plain;charset=utf-8"));
    };

    let wrong_chain = command(&paid("1", payer), 1, "wrong-chain");
    rejected(
      &send(port, 0, &wrong_chain).await,
      &wrong_chain,
      "Transaction metadata (chain id, chainweb version) conflicts with this endpoint",
    );
    let other_network = {
      let tx = paid("1", payer);
      tx.command(&tx.payload("mainnet01", ChainId(0), now(), "other"))
    };
    rejected(
      &send(port, 0, &other_network).await,
      &other_network,
      "Transaction metadata (chain id, chainweb version) conflicts with this endpoint",
    );
    let expired = {
      let tx = paid("1", payer).ttl(60);
      tx.command(&tx.payload("development", ChainId(0), now() - 3600, "expired"))
    };
    rejected(
      &send(port, 0, &expired).await,
      &expired,
      "Transaction time-to-live is expired",
    );
    let future = {
      let tx = paid("1", payer);
      tx.command(&tx.payload("development", ChainId(0), now() + 3600, "future"))
    };
    rejected(
      &send(port, 0, &future).await,
      &future,
      "Transaction creation time too far in the future",
    );
    let cheap = command(&paid("1", payer).gas_price(dec("0.000000001")), 0, "cheap");
    rejected(
      &send(port, 0, &cheap).await,
      &cheap,
      "Transaction gas price (0.000000001) is below minimum gas price (0.00000001)",
    );
    let big = command(&paid("1", payer).gas_limit(150_001), 0, "big");
    rejected(
      &send(port, 0, &big).await,
      &big,
      "Transaction gas limit exceeds block gas limit (ParsedInteger 150000)",
    );
    let mut unsigned = command(&paid("1", payer), 0, "unsigned");
    unsigned.sigs.clear();
    rejected(
      &send(port, 0, &unsigned).await,
      &unsigned,
      "Invalid transaction sigs: The number of signers and signatures do not match. Number of signers: 1. Number of signatures: 0.",
    );
    let broke = command(
      &Tx::exec("1")
        .sender("nobody")
        .signed_by(payer.public_key, secret(payer), Vec::new()),
      0,
      "broke",
    );
    let r = send(port, 0, &broke).await;
    assert!(
      r.body.contains(&format!(
        "failed with: Attempt to buy gas failed with: \"{}\" Failed to buy gas: ",
        broke.hash
      )),
      "{}",
      r.body
    );

    let ok = command(&paid("(+ 1 2)", payer), 0, "ok");
    assert_eq!(send(port, 0, &ok).await.status, 200);
    rejected(&send(port, 0, &ok).await, &ok, "Transaction already exists on chain");
    let result = listen(port, 0, &ok).await;
    assert_eq!(data(&result).to_text(), "{\"int\":3}");
    let events = result.get("events").and_then(Json::as_array).unwrap();
    assert_eq!(events.len(), 1, "the fee's TRANSFER to the miner");
    assert_eq!(events[0].get("name").and_then(Json::as_str), Some("TRANSFER"));
  }

  #[tokio::test]
  async fn local_runs_as_chainwebs() {
    let port = start(ChainGraph::triangle(), AT_ONCE).await;
    let payer = ACCOUNTS[4];
    let c = command(&paid("(+ 1 2)", payer), 0, "local");
    let legacy = post(port, &pact(0, "local"), &c.to_json()).await;
    assert_eq!(legacy.status, 200, "{}", legacy.body);
    let legacy = json(&legacy);
    assert_eq!(data(&legacy).to_text(), "{\"int\":3}");
    assert!(legacy.get("events").is_none(), "no gas is bought: {}", legacy.to_text());
    let meta = legacy.get("metaData").unwrap();
    assert_eq!(
      meta
        .get("publicMeta")
        .and_then(|m| m.get("sender"))
        .and_then(Json::as_str),
      Some(payer.name)
    );

    let preflight = post(port, &format!("{}?preflight=true", pact(0, "local")), &c.to_json()).await;
    assert_eq!(preflight.status, 200, "{}", preflight.body);
    let preflight = json(&preflight);
    assert_eq!(
      preflight.get("preflightWarnings").map(Json::to_text).as_deref(),
      Some("[]")
    );
    let result = preflight.get("preflightResult").unwrap();
    assert_eq!(data(result).to_text(), "{\"int\":3}");
    assert_eq!(
      result.get("events").and_then(Json::as_array).map(<[Json]>::len),
      Some(1)
    );
    assert!(gas(result) > gas(&legacy), "buying gas costs gas");

    let wrong = command(&paid("1", payer), 1, "wrong");
    let failed = post(port, &format!("{}?preflight=true", pact(0, "local")), &wrong.to_json()).await;
    assert_eq!(
      (failed.status, failed.body.as_str()),
      (400, "Metadata validation failed: [\"Chain id mismatch\"]")
    );

    let mut unsigned = command(&paid("(+ 1 2)", payer), 0, "unsigned");
    unsigned.sigs.clear();
    let refused = post(port, &pact(0, "local"), &unsigned.to_json()).await;
    assert_eq!(
      (refused.status, refused.body.as_str()),
      (
        400,
        "Metadata validation failed: [\"The number of signers and signatures do not match. Number of signers: 1. Number of signatures: 0.\"]"
      )
    );
    let unverified = post(
      port,
      &format!("{}?signatureVerification=false", pact(0, "local")),
      &unsigned.to_json(),
    )
    .await;
    assert_eq!(unverified.status, 200, "{}", unverified.body);
    let rewound = post(port, &format!("{}?rewindDepth=-1", pact(0, "local")), &c.to_json()).await;
    assert_eq!(
      (rewound.status, rewound.body.as_str()),
      (
        400,
        "Error parsing query parameter rewindDepth failed: could not parse: `-1' (input does not start with a digit)"
      )
    );
    let bad = post(port, &format!("{}?preflight=maybe", pact(0, "local")), &c.to_json()).await;
    assert_eq!(
      (bad.status, bad.body.as_str()),
      (
        400,
        "Error parsing query parameter preflight failed: could not parse: `maybe'"
      )
    );
  }

  /// `/local?rewindDepth=n` runs on the block `n` below the head, as
  /// Chainweb's `local with depth` test has it: a transfer is seen at depth
  /// 0 once mined and not below, the metadata carries the height of the
  /// block run on, and a depth past genesis runs on genesis. The block
  /// being built is never part of it.
  #[tokio::test]
  async fn local_rewinds_to_earlier_blocks() {
    let port = start(ChainGraph::triangle(), MiningMode::Manual).await;
    let [from, to] = [ACCOUNTS[8], ACCOUNTS[2]];
    let details = command(
      &paid(&format!("(coin.get-balance \"{}\")", from.name), from),
      0,
      "details",
    );
    let local = |depth: u64, preflight: bool| {
      let path = format!(
        "{}?rewindDepth={depth}{}",
        pact(0, "local"),
        if preflight { "&preflight=true" } else { "" }
      );
      let body = details.to_json();
      async move {
        let r = post(port, &path, &body).await;
        assert_eq!(r.status, 200, "{}", r.body);
        let r = json(&r);
        let r = if preflight {
          r.get("preflightResult").unwrap().clone()
        } else {
          r
        };
        let balance = match data(&r) {
          Json::Number(n) => dec(n),
          j => dec(j.get("decimal").and_then(Json::as_str).unwrap()),
        };
        let height = r.get("metaData").and_then(|m| m.get("blockHeight")).map(Json::to_text);
        (balance, height.unwrap())
      }
    };
    let (start_balance, start_height) = local(0, false).await;
    let start: u64 = start_height.parse().unwrap();
    // A rewound read never goes below the first block after genesis.
    let at = |depth: u64| (start + 1).saturating_sub(depth).max(1).to_string();

    let transfer = Tx::exec(format!("(coin.transfer \"{}\" \"{}\" 100.0)", from.name, to.name))
      .sender(from.name)
      .signed_by(
        from.public_key,
        secret(from),
        vec![
          cap("coin.GAS", Vec::new()).unwrap(),
          cap(
            "coin.TRANSFER",
            vec![string(from.name), string(to.name), PactValue::Decimal(dec("100.0"))],
          )
          .unwrap(),
        ],
      );
    let transfer = command(&transfer, 0, "rewind");
    assert_eq!(send(port, 0, &transfer).await.status, 200);
    assert_eq!(local(0, false).await, (start_balance.clone(), at(1)));
    assert_eq!(post(port, "/make-blocks", r#"{"0":1}"#).await.status, 200);

    let (now, height) = local(0, false).await;
    assert!(now < start_balance, "{now} after the transfer");
    assert_eq!(height, at(0));
    assert_eq!(local(1, false).await, (start_balance.clone(), at(1)));
    for depth in 2..=start + 1 {
      assert_eq!(local(depth, false).await, (start_balance.clone(), at(depth)));
    }
    assert_eq!(local(u64::MAX, false).await, (start_balance.clone(), "1".to_owned()));
    let (bought, height) = local(1, true).await;
    assert!(
      bought < start_balance && bought > now,
      "{bought}: only the gas is bought"
    );
    assert_eq!(height, at(1));
    assert_eq!(local(0, false).await, (now, at(0)));
  }

  #[tokio::test]
  async fn manual_mining_waits_for_make_blocks() {
    let port = start(ChainGraph::pair(), MiningMode::Manual).await;
    let c = command(&paid("(+ 1 2)", ACCOUNTS[5]), 1, "manual");
    assert_eq!(send(port, 1, &c).await.status, 200);
    let poll = format!("{{\"requestKeys\":[\"{}\"]}}", c.hash);
    assert_eq!(post(port, &pact(1, "poll"), &poll).await.body, "{}");
    let waiting = tokio::spawn(async move { listen(port, 1, &c).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!waiting.is_finished());
    let mined = post(port, "/make-blocks", r#"{"0":1,"1":1}"#).await;
    assert_eq!(mined.status, 200);
    let result = waiting.await.unwrap();
    assert_eq!(data(&result).to_text(), "{\"int\":3}");
    assert!(
      post(port, &pact(1, "poll"), &poll)
        .await
        .body
        .contains("\"blockHeight\"")
    );
    let deep = post(port, &format!("{}?confirmationDepth=5", pact(1, "poll")), &poll).await;
    assert_eq!(deep.body, "{}");
  }

  /// On devnet's schedule a batch is sealed once the batch period ends,
  /// after its `/send` has answered, and its confirmations follow a
  /// second apart.
  #[tokio::test]
  async fn on_demand_mining_seals_blocks_by_itself() {
    let port = start(ChainGraph::pair(), MiningMode::OnDemand(MiningPolicy::devnet())).await;
    let c = command(&paid("(+ 1 2)", ACCOUNTS[6]), 0, "on-demand");
    assert_eq!(send(port, 0, &c).await.status, 200);
    let poll = format!("{{\"requestKeys\":[\"{}\"]}}", c.hash);
    assert_eq!(post(port, &pact(0, "poll"), &poll).await.body, "{}");
    let result = tokio::time::timeout(Duration::from_secs(10), listen(port, 0, &c))
      .await
      .unwrap();
    assert_eq!(data(&result).to_text(), "{\"int\":3}");
    let confirmed = format!("{}?confirmationDepth=1", pact(0, "poll"));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while post(port, &confirmed, &poll).await.body == "{}" {
      assert!(tokio::time::Instant::now() < deadline, "a confirmation follows");
      tokio::time::sleep(Duration::from_millis(50)).await;
    }
  }

  /// A preflight runs the purchase, payload and redemption as transactions
  /// it then discards: the payload sees the purchase, nothing stays.
  #[tokio::test]
  async fn preflight_sees_the_purchase_and_keeps_nothing() {
    let port = start(ChainGraph::triangle(), AT_ONCE).await;
    let payer = ACCOUNTS[7];
    let c = command(&paid("(coin.get-balance \"sender07\")", payer), 0, "debit");
    let balance_of = |j: &Json| match data(j) {
      Json::Number(n) => dec(n),
      j => dec(j.get("decimal").and_then(Json::as_str).unwrap()),
    };
    let legacy = json(&post(port, &pact(0, "local"), &c.to_json()).await);
    let preflight = json(&post(port, &format!("{}?preflight=true", pact(0, "local")), &c.to_json()).await);
    let preflight = preflight.get("preflightResult").unwrap();
    let supply = dec("150000").mul(&dec("0.00000001"));
    assert_eq!(
      balance_of(preflight).normalize(),
      balance_of(&legacy).sub(&supply).normalize()
    );
    assert!(
      preflight.get("txId").is_some_and(|t| *t != Json::Null),
      "{}",
      preflight.to_text()
    );
    let again = json(&post(port, &pact(0, "local"), &c.to_json()).await);
    assert_eq!(balance_of(&again), balance_of(&legacy));
  }

  /// `/header/updates` streams mined block headers over SSE when enabled.
  #[tokio::test]
  async fn header_updates_streams_mined_blocks() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    let port = start(ChainGraph::pair(), MiningMode::Manual).await;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let req = format!(
      "GET /chainweb/0.0/development/header/updates HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: text/event-stream\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.unwrap();

    // Give the handler a moment to register on the broadcast channel, then mine a round.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mined = post(port, "/make-blocks", "{\"0\":1}").await;
    assert_eq!(mined.status, 200, "{}", mined.body);

    let mut received = String::new();
    let mut buf = [0u8; 4096];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !received.contains("event:BlockHeader") && !received.contains("event: BlockHeader") {
      let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
      assert!(!remaining.is_zero(), "timed out waiting for SSE header: {received}");
      let n = tokio::time::timeout(remaining, stream.read(&mut buf))
        .await
        .expect("read timeout")
        .unwrap();
      assert!(n > 0, "SSE stream closed before BlockHeader: {received}");
      received.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    assert!(received.contains("text/event-stream"), "{received}");
    assert!(received.contains("\"header\""), "{received}");
  }

  /// `persist_dir` stores each chain's Pact state in SQLite files on disk.
  #[tokio::test]
  async fn sqlite_persist_dir_creates_per_chain_databases() {
    let dir = std::env::temp_dir().join(format!("pact-node-sqlite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let config = NodeConfig {
      port: 0,
      graph: ChainGraph::pair(),
      network_id: "development".to_owned(),
      genesis: true,
      mining: AT_ONCE,
      miner: Miner::none(),
      packages: kda_pact_network::prelude(),
      indexer: None,
      header_stream: true,
      persist_dir: Some(dir.clone()),
      post_quantum: false,
    };
    let server = Server::bind_node(&config).await.unwrap();
    let port = server.local_addr().unwrap().port();
    let handle = tokio::spawn(server.run());

    let c = command(&paid("(+ 19 23)", ACCOUNTS[0]), 0, "sqlite-node");
    assert_eq!(send(port, 0, &c).await.status, 200);
    let result = listen(port, 0, &c).await;
    assert_eq!(data(&result).to_text(), "{\"int\":42}");
    assert!(dir.join("chain-0.sqlite").exists());
    assert!(dir.join("chain-1.sqlite").exists());

    handle.abort();
    let _ = std::fs::remove_dir_all(&dir);
  }
}

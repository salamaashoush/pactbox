//! Mining Chainweb Revolution (`evm-development`): bodyless `GET mining/work`,
//! `200 OK` empty `POST mining/solved`, 286-byte hashed-adjacent work across
//! Minimal and embedded-`reth` EVM chains, 1-second EVM payload refresh picking
//! up signed EIP-1559 transactions + `0x420` SHA-512/256 precompile + SPV
//! `CrosschainInitialized` event proof via REST, and `pactbox-chainweb-miner`
//! auto-detection.

#[cfg(test)]
mod tests {
  use std::path::PathBuf;
  use std::sync::mpsc;
  use std::time::{Duration, SystemTime, UNIX_EPOCH};

  use pactbox_chainweb_header::{WorkHeader, encode_chain};
  use pactbox_chainweb_miner::client::{Client, Connection};
  use pactbox_chainweb_node::{MiningConfig, Node, NodeConfig, PayloadProviders, Running};
  use pactbox_chainweb_pact::miner_reward;
  use pactbox_chainweb_payload::MinimalPayload;
  use pactbox_chainweb_provider::MinimalConfig;
  use pactbox_chainweb_rest::AccessLog;
  use pactbox_chainweb_store::Store;
  use pactbox_chainweb_version::{ChainId, ChainwebVersion};
  use pactbox_value::json::Json;

  fn now_micros() -> i64 {
    SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
  }

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pactbox-chainweb-rev-mining-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
  }

  fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
      .http_status_as_error(false)
      .timeout_global(Some(Duration::from_secs(30)))
      .build()
      .into()
  }

  fn base(running: &Running) -> String {
    format!("http://{}/chainweb/0.0/evm-development", running.address())
  }

  fn cut_json(running: &Running) -> Json {
    let mut r = agent().get(format!("{}/cut", base(running))).call().expect("GET cut");
    assert_eq!(r.status().as_u16(), 200);
    let text = r.body_mut().read_to_string().expect("cut text");
    Json::parse(&text).expect("cut JSON")
  }

  fn cut_entry(cut: &Json, chain: ChainId) -> (u64, String) {
    let entry = cut
      .get("hashes")
      .and_then(|h| h.get(&chain.0.to_string()))
      .expect("chain in cut");
    let height = match entry.get("height") {
      Some(Json::Number(n)) => n.parse::<u64>().expect("height u64"),
      other => panic!("unexpected height: {other:?}"),
    };
    let hash = entry
      .get("hash")
      .and_then(Json::as_str)
      .expect("hash string")
      .to_owned();
    (height, hash)
  }

  fn header_payload_hash(running: &Running, chain: ChainId, hash: &str) -> String {
    let mut r = agent()
      .get(format!("{}/chain/{}/header/{hash}", base(running), chain.0))
      .header("accept", "application/json;blockheader-encoding=object")
      .call()
      .expect("GET header");
    assert_eq!(r.status().as_u16(), 200);
    let text = r.body_mut().read_to_string().expect("header text");
    let json = Json::parse(&text).expect("header JSON");
    json
      .get("payloadHash")
      .and_then(Json::as_str)
      .expect("payloadHash")
      .to_owned()
  }

  fn work_bodyless(running: &Running, chain: Option<ChainId>) -> WorkHeader {
    let url = match chain {
      Some(c) => format!("{}/mining/work?chain={}", base(running), c.0),
      None => format!("{}/mining/work", base(running)),
    };
    let mut r = agent().get(url).call().expect("GET mining/work");
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(
      r.headers().get("content-type").and_then(|v| v.to_str().ok()),
      Some("application/octet-stream")
    );
    let bytes = r.body_mut().read_to_vec().expect("work bytes");
    assert_eq!(bytes.len(), 322, "4-byte chain + 32-byte target + 286-byte hashed work");
    let work = WorkHeader::decode(&bytes).expect("decode WorkHeader");
    assert_eq!(work.work.as_bytes().len(), 286);
    assert!(work.work.hashes_adjacents());
    work
  }

  fn submit_solved(running: &Running, bytes: &[u8]) {
    let mut r = agent()
      .post(format!("{}/mining/solved", base(running)))
      .send(bytes)
      .expect("POST mining/solved");
    assert_eq!(
      r.status().as_u16(),
      200,
      "Revolution POST mining/solved (Post '[JSON] NoContent) returns 200 OK with empty body"
    );
    let body = r.body_mut().read_to_vec().expect("empty body");
    assert_eq!(body.as_slice(), b"");
  }

  fn start_revolution_node(name: &str, providers: PayloadProviders) -> (Running, PathBuf) {
    let dir = temp_dir(name);
    let data = dir.clone();
    let init = move || -> Result<Node, String> {
      let version = ChainwebVersion::evm_development();
      let store = Store::open(&data, version).map_err(|e| e.to_string())?;
      let config = NodeConfig {
        payload_providers: providers,
        ..NodeConfig::default()
      };
      let node = Node::open_with(store, Box::new(now_micros), config).map_err(|e| e.to_string())?;
      node.start_from_genesis().map_err(|e| e.to_string())?;
      Ok(node)
    };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let config = MiningConfig::revolution();
    let log = AccessLog::file(&dir).expect("a log");
    let running = Running::start_mining(init, listener, log, Some(config)).expect("a node");
    (running, dir)
  }

  /// Unlike upstream's coordinator, which answers every submission with
  /// success, a submission the node cannot use is answered with an error:
  /// 404 for work it never issued (or issued and has since solved) and 400
  /// for bytes that are not work. A deliberate difference, listed in
  /// docs/architecture.md.
  #[test]
  fn solved_work_errors_are_answered() {
    let (running, dir) = start_revolution_node("solved-errors", PayloadProviders::default());
    let post = |bytes: &[u8]| {
      let mut r = agent()
        .post(format!("{}/mining/solved", base(&running)))
        .send(bytes)
        .expect("POST mining/solved");
      let body = r.body_mut().read_to_string().expect("a body");
      (r.status().as_u16(), body)
    };
    let w = work_bodyless(&running, None);
    let mut unknown = w.work.as_bytes().to_vec();
    let payload = w.work.payload_hash().expect("a payload hash").0;
    let at = unknown
      .windows(32)
      .position(|window| window == payload)
      .expect("the payload hash in the work");
    unknown[at] ^= 0xff;
    let (status, body) = post(&unknown);
    assert_eq!(status, 404, "{body}");
    assert!(body.contains("No associated Payload"), "{body}");
    assert_eq!(post(&[0u8; 10]).0, 400);
    submit_solved(&running, w.work.as_bytes());
    assert_eq!(post(w.work.as_bytes()).0, 404, "work solved once is gone");
    drop(running);
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn revolution_minimal_mining_api_and_client() {
    let providers = PayloadProviders {
      minimal: MinimalConfig {
        redeem_chain: ChainId(20),
        redeem_account: b"k:rev-miner".to_vec(),
      },
      ..PayloadProviders::default()
    };
    let (running, dir) = start_revolution_node("minimal", providers);

    // pactbox-chainweb-miner detects Revolution via /info and mines with no body.
    let mut client = Client::new(&Connection {
      node: running.address().to_string(),
      tls: false,
      insecure: false,
      timeout: Duration::from_secs(30),
    });
    let info = client.info().expect("GET /info");
    assert_eq!(info.version, "evm-development");
    assert_eq!(info.chains, 98);
    assert!(info.revolution);

    // Bodyless GET mining/work works without Content-Type or JSON miner body.
    let w = work_bodyless(&running, None);
    assert!(w.chain.0 >= 25, "only Minimal chains enabled, got {}", w.chain.0);
    submit_solved(&running, w.work.as_bytes());
    let (h, _) = cut_entry(&cut_json(&running), w.chain);
    assert_eq!(h, 1);

    // Unknown payload returns 404; truncated work returns 400.
    let mut bad = w.work.as_bytes().to_vec();
    bad[240] ^= 0xff;
    let r_404 = agent()
      .post(format!("{}/mining/solved", base(&running)))
      .send(&bad[..])
      .expect("POST 404");
    assert_eq!(r_404.status().as_u16(), 404);
    let r_400 = agent()
      .post(format!("{}/mining/solved", base(&running)))
      .send(&[0u8; 10][..])
      .expect("POST 400");
    assert_eq!(r_400.status().as_u16(), 400);

    // Mine chain 41 through pactbox-chainweb-miner::Client and verify Minimal payload on REST.
    let c41 = client.work_on("", Some(ChainId(41))).expect("client work chain 41");
    assert_eq!(c41.chain, ChainId(41));
    client.solved(&c41.work).expect("client solved chain 41");
    let (h41, hash41) = cut_entry(&cut_json(&running), ChainId(41));
    assert_eq!(h41, 1);
    let ph41 = header_payload_hash(&running, ChainId(41), &hash41);

    let mut r_bin = agent()
      .get(format!("{}/chain/41/height/1/payload/{ph41}", base(&running)))
      .header("accept", "application/octet-stream")
      .call()
      .expect("GET minimal payload binary");
    assert_eq!(r_bin.status().as_u16(), 200);
    let bin = r_bin.body_mut().read_to_vec().expect("binary bytes");
    let decoded = MinimalPayload::decode(&bin).expect("decode MinimalPayload");
    assert_eq!(decoded.chain, ChainId(41));
    assert_eq!(decoded.height, 1);
    assert_eq!(decoded.reward, miner_reward(1, 98).0);
    assert_eq!(decoded.redeem_chain, ChainId(20));
    assert_eq!(decoded.redeem_account, b"k:rev-miner");

    let mut r_json = agent()
      .get(format!("{}/chain/41/height/1/payload/{ph41}", base(&running)))
      .header("accept", "application/json")
      .call()
      .expect("GET minimal payload JSON");
    assert_eq!(r_json.status().as_u16(), 200);
    let json_text = r_json.body_mut().read_to_string().expect("json text");
    assert_eq!(json_text, decoded.to_json());

    // mining/updates emits New Cut when a block is mined on chain 69.
    let (tx, rx) = mpsc::channel();
    let updates_url = format!("{}/mining/updates", base(&running));
    let reader = std::thread::spawn(move || {
      let resp = agent()
        .get(updates_url)
        .force_send_body()
        .send(&encode_chain(ChainId(69))[..])
        .expect("GET updates");
      assert_eq!(resp.status().as_u16(), 200);
      let mut lines = std::io::BufReader::new(resp.into_body().into_reader());
      let mut line = String::new();
      while std::io::BufRead::read_line(&mut lines, &mut line).unwrap_or(0) > 0 {
        if let Some(ev) = line.strip_prefix("event: ") {
          let _ = tx.send(ev.trim().to_owned());
          break;
        }
        line.clear();
      }
    });
    std::thread::sleep(Duration::from_millis(150));
    let w69 = work_bodyless(&running, Some(ChainId(69)));
    submit_solved(&running, w69.work.as_bytes());
    let ev = rx.recv_timeout(Duration::from_secs(5)).expect("SSE event");
    assert_eq!(ev, "New Cut");
    drop(running);
    let _ = reader.join();
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[cfg(feature = "evm")]
  mod evm_tests {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::sync::Arc;

    use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope, transaction::RlpEcdsaEncodableTx};
    use alloy_eips::{eip2718::Encodable2718, eip2930::AccessList};
    use alloy_primitives::{Address, B256, Bytes, TxKind, U256};
    use alloy_signer::SignerSync;
    use alloy_signer_local::PrivateKeySigner;
    use pactbox_chainweb_evm::{
      CROSSCHAIN_INITIALIZED_TOPIC, EvmPayload, SHA512_256_PRECOMPILE_ADDRESS, ValidationPolicy,
    };
    use pactbox_chainweb_genesis::genesis_payload_hash;
    use pactbox_chainweb_header::genesis_header;
    use pactbox_chainweb_node::EvmChainConfig;
    use pactbox_chainweb_reth::{EmbeddedReth, EmbeddedRethConfig, EmbeddedRethRuntime};
    use pactbox_crypto::{encode_base16, sha512_256};

    use super::*;

    fn eth_rpc(url: &str, method: &str, params_json: &str) -> Json {
      let body = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{params_json}}}"#);
      let mut resp = agent()
        .post(url)
        .header("content-type", "application/json")
        .send(body)
        .expect("eth rpc post");
      assert_eq!(resp.status().as_u16(), 200);
      let text = resp.body_mut().read_to_string().expect("rpc text");
      let json = Json::parse(&text).expect("rpc json");
      assert!(json.get("error").is_none(), "{method} failed: {text}");
      json.get("result").cloned().expect("rpc result")
    }

    fn sign_eip1559(key: &PrivateKeySigner, tx: TxEip1559) -> Bytes {
      let sig = key.sign_hash_sync(&tx.signature_hash()).expect("sign tx");
      let _ = tx.rlp_encoded_fields_length();
      Bytes::from(TxEnvelope::Eip1559(tx.into_signed(sig)).encoded_2718())
    }

    fn precompile_and_crosschain_initcode(msg: &[u8; 15]) -> Bytes {
      let mut code = Vec::new();
      code.push(0x6e); // PUSH15
      code.extend_from_slice(msg);
      code.extend_from_slice(&[0x60, 0x88, 0x1b, 0x60, 0x00, 0x52]);
      code.extend_from_slice(&[0x60, 0x20, 0x60, 0x20, 0x60, 0x0f, 0x60, 0x00]);
      code.push(0x73); // PUSH20 0x0420
      code.extend_from_slice(SHA512_256_PRECOMPILE_ADDRESS.as_slice());
      code.extend_from_slice(&[0x5a, 0xfa, 0x50]);
      code.extend_from_slice(&[0x60, 0x20, 0x51, 0x60, 0x00, 0x55]);
      code.extend_from_slice(&[0x60, 0x01]);
      code.extend_from_slice(&[0x63, 0xde, 0xad, 0xbe, 0xef]);
      code.extend_from_slice(&[0x60, 0x00]);
      code.push(0x7f); // PUSH32 CROSSCHAIN_INITIALIZED_TOPIC
      code.extend_from_slice(CROSSCHAIN_INITIALIZED_TOPIC.as_slice());
      code.extend_from_slice(&[0x60, 0x20, 0x60, 0x20, 0xa4]);
      code.extend_from_slice(&[0x60, 0x00, 0x60, 0x40, 0x53, 0x60, 0x01, 0x60, 0x40, 0xf3]);
      Bytes::from(code)
    }

    #[test]
    fn revolution_evm_mining_embedded_reth_txs_and_spv() {
      let dir = temp_dir("evm");
      let version = ChainwebVersion::evm_development();
      let chain = ChainId(20);
      let eth_chain_id = 1789u64;
      let key = PrivateKeySigner::from_bytes(&B256::repeat_byte(0x42)).expect("signer");
      let miner_addr = key.address();

      let runtime = EmbeddedRethRuntime::new().expect("embedded reth runtime");
      let mut rcfg = EmbeddedRethConfig::new(version.clone(), chain, dir.join("evm-20"));
      rcfg.http_rpc = Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0));
      let engine = Arc::new(EmbeddedReth::launch(runtime, rcfg).expect("launch embedded reth"));
      let rpc_url = format!("http://{}", engine.http_rpc_addr().expect("http rpc addr"));

      let mut providers = PayloadProviders::default();
      providers.evm.insert(
        chain,
        EvmChainConfig {
          engine_uri: None,
          miner_address: Some(miner_addr),
          validation: ValidationPolicy::Strict,
          ..EvmChainConfig::default()
        },
      );
      providers.engines.insert(chain, engine);

      let (running, node_dir) = start_revolution_node("evm-node", providers);

      // Mine EVM block 1 on chain 20: rewards miner_addr with miner_reward(1, 98) GStu.
      let w1 = work_bodyless(&running, Some(chain));
      assert_eq!(w1.chain, chain);
      submit_solved(&running, w1.work.as_bytes());
      let (h1, hash1) = cut_entry(&cut_json(&running), chain);
      assert_eq!(h1, 1);

      let ph1 = header_payload_hash(&running, chain, &hash1);
      let mut r_bin = agent()
        .get(format!("{}/chain/20/height/1/payload/{ph1}", base(&running)))
        .header("accept", "application/octet-stream")
        .call()
        .expect("GET EVM payload 1 binary");
      assert_eq!(r_bin.status().as_u16(), 200);
      let rlp1 = r_bin.body_mut().read_to_vec().expect("rlp1");
      let p1 = EvmPayload::decode_rlp(&rlp1).expect("decode EvmPayload 1");
      let genesis_pin = genesis_payload_hash(&version, chain).expect("genesis pin");
      let genesis_hdr = genesis_header(&version, chain, genesis_pin).expect("genesis header");
      assert_eq!(p1.header.number, 1);
      assert_eq!(p1.header.beneficiary, miner_addr);
      assert_eq!(p1.header.parent_beacon_block_root, B256::from(genesis_hdr.hash().0));
      let withdrawals = &p1.data.as_ref().expect("data").withdrawals;
      assert_eq!(withdrawals.len(), 1);
      assert_eq!(withdrawals[0].index, 1);
      assert_eq!(withdrawals[0].validator_index, 0);
      assert_eq!(withdrawals[0].address, miner_addr);
      assert_eq!(withdrawals[0].amount, miner_reward(1, 98).0);

      // Confirm miner balance on embedded reth equals reward in wei (1 GStu = 10^9 wei).
      let expected_bal = u128::from(miner_reward(1, 98).0) * 1_000_000_000u128;
      let bal_hex = eth_rpc(&rpc_url, "eth_getBalance", &format!(r#"["{miner_addr:#x}","latest"]"#));
      assert_eq!(bal_hex.as_str(), Some(format!("0x{expected_bal:x}").as_str()));

      // Mine chain 20's 4 Minimal neighbors to height 1 so chain 20 can advance to height 2.
      for &adj in version.graph.adjacent(chain) {
        let wa = work_bodyless(&running, Some(adj));
        assert_eq!(wa.chain, adj);
        submit_solved(&running, wa.work.as_bytes());
      }

      submit_and_verify_block_two(&running, &rpc_url, &key, chain, eth_chain_id);

      drop(running);
      let _ = std::fs::remove_dir_all(&node_dir);
      let _ = std::fs::remove_dir_all(&dir);
    }

    fn submit_and_verify_block_two(
      running: &Running,
      rpc_url: &str,
      key: &PrivateKeySigner,
      chain: ChainId,
      eth_chain_id: u64,
    ) {
      // Capture the initial empty block-2 work BEFORE submitting transactions.
      let initial_w2 = work_bodyless(running, Some(chain));

      // Submit signed EIP-1559 transfer + 0x420/CrosschainInitialized contract deploy to chain 20 RPC.
      let recipient = Address::repeat_byte(0xab);
      let tx0 = sign_eip1559(
        key,
        TxEip1559 {
          chain_id: eth_chain_id,
          nonce: 0,
          gas_limit: 21_000,
          max_fee_per_gas: 2_000_000_000,
          max_priority_fee_per_gas: 1_000_000_000,
          to: TxKind::Call(recipient),
          value: U256::from(123_456_789u64),
          access_list: AccessList::default(),
          input: Bytes::new(),
        },
      );
      let msg = *b"kadena-m8-mine!";
      let tx1 = sign_eip1559(
        key,
        TxEip1559 {
          chain_id: eth_chain_id,
          nonce: 1,
          gas_limit: 300_000,
          max_fee_per_gas: 2_000_000_000,
          max_priority_fee_per_gas: 1_000_000_000,
          to: TxKind::Create,
          value: U256::ZERO,
          access_list: AccessList::default(),
          input: precompile_and_crosschain_initcode(&msg),
        },
      );
      let _ = eth_rpc(
        rpc_url,
        "eth_sendRawTransaction",
        &format!(r#"["0x{}"]"#, encode_base16(&tx0)),
      );
      let _ = eth_rpc(
        rpc_url,
        "eth_sendRawTransaction",
        &format!(r#"["0x{}"]"#, encode_base16(&tx1)),
      );

      // Wait for the coordinator's 1-second EVM refresh loop to update chain 20's primed work.
      let mut updated_w2 = None;
      for _ in 0..25 {
        let candidate = work_bodyless(running, Some(chain));
        if candidate.work.payload_hash() != initial_w2.work.payload_hash() {
          updated_w2 = Some(candidate);
          break;
        }
        std::thread::sleep(Duration::from_millis(250));
      }
      let w2 = updated_w2.expect("1s EVM refresh loop must include submitted transactions");
      submit_solved(running, w2.work.as_bytes());
      let (h2, hash2) = cut_entry(&cut_json(running), chain);
      assert_eq!(h2, 2);

      // Verify block 2 EVM payload carries both transactions and serves SPV FakeEventProof via REST.
      let ph2 = header_payload_hash(running, chain, &hash2);
      let mut r_bin2 = agent()
        .get(format!("{}/chain/20/height/2/payload/{ph2}", base(running)))
        .header("accept", "application/octet-stream")
        .call()
        .expect("GET EVM payload 2");
      assert_eq!(r_bin2.status().as_u16(), 200);
      let p2 = EvmPayload::decode_rlp(&r_bin2.body_mut().read_to_vec().expect("rlp2")).expect("decode p2");
      assert_eq!(p2.header.number, 2);
      assert_eq!(p2.data.as_ref().expect("data").transactions.len(), 2);

      let mut r_spv = agent()
        .get(format!(
          "{}/chain/0/spv/chain/20/height/2/transaction/1/event/0",
          base(running)
        ))
        .call()
        .expect("GET SPV event proof");
      assert_eq!(r_spv.status().as_u16(), 200);
      let proof_text = r_spv.body_mut().read_to_string().expect("proof text");
      let expected_digest = encode_base16(&sha512_256(&[&msg]));
      assert!(
        proof_text.contains(&expected_digest),
        "SPV FakeEventProof should carry 0x420 SHA-512/256 digest {expected_digest}, got: {proof_text}"
      );
    }
  }
}

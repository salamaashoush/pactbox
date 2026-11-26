//! The devnet end to end: blocks, cross-chain transfers redeemed with
//! SPV proofs, and per-chain state.

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use kda_pact_api::{CommandResult, PactResult};
  use kda_pact_crypto::decode_base16;
  use kda_pact_network::genesis::ACCOUNTS;
  use kda_pact_network::{
    Backend, ChainGraph, ChainId, ChainwebVersion, ExecSettings, Genesis, Mining, Network, NetworkConfig, NetworkError,
    OutputProof, Tx, cap,
  };
  use kda_pact_num::Decimal;
  use kda_pact_value::json::Json;
  use kda_pact_value::{DefPactId, Field, Object, PactValue};

  const C0: ChainId = ChainId(0);
  const C1: ChainId = ChainId(1);
  const C2: ChainId = ChainId(2);

  /// Kadena's devnet genesis and execution settings over the ten-chain
  /// graph, which installs faster than twenty.
  fn development_network() -> Network {
    Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(ChainGraph::petersen()),
      ..NetworkConfig::development()
    })
    .expect("genesis runs")
  }

  fn ok(r: &CommandResult) -> &PactValue {
    match &r.result {
      PactResult::Success(v) => v,
      PactResult::Failure(e) => panic!("command failed: {}", e.to_json()),
    }
  }

  fn err(r: &CommandResult) -> String {
    match &r.result {
      PactResult::Success(v) => panic!("command succeeded: {}", v.to_stable_json()),
      PactResult::Failure(e) => e.message.clone(),
    }
  }

  fn dec(text: &str) -> PactValue {
    PactValue::Decimal(Decimal::parse(text).expect("decimal"))
  }

  fn string(s: &str) -> PactValue {
    PactValue::String(s.into())
  }

  fn object(fields: Vec<(&str, PactValue)>) -> PactValue {
    PactValue::Object(Arc::new(Object::from_fields(
      fields.into_iter().map(|(k, v)| (Field(k.into()), v)),
    )))
  }

  fn keyset(key: &str) -> PactValue {
    PactValue::List(Arc::new([string(key)]))
  }

  fn balance(net: &mut Network, chain: ChainId, account: &str) -> String {
    let r = net
      .send(chain, &Tx::exec(format!("(coin.get-balance \"{account}\")")))
      .expect("chain exists");
    ok(&r).to_stable_json()
  }

  /// Step 0 of `coin.transfer-crosschain` from `sender00` on chain 0 to
  /// `sender01` on `target`, its request key and defpact id.
  fn transfer_crosschain(net: &mut Network, target: ChainId, amount: &str) -> CommandResult {
    let [from, to, ..] = ACCOUNTS;
    let tx = Tx::exec(format!(
      "(coin.transfer-crosschain \"{}\" \"{}\" (read-keyset \"ks\") \"{target}\" {amount})",
      from.name, to.name
    ))
    .data(object(vec![("ks", keyset(to.public_key))]))
    .sender(from.name)
    .signer(
      from.public_key,
      vec![
        cap(
          "coin.TRANSFER_XCHAIN",
          vec![
            string(from.name),
            string(to.name),
            dec(amount),
            string(&target.to_string()),
          ],
        )
        .expect("qualified"),
      ],
    );
    let r = net.send(C0, &tx).expect("chain 0");
    ok(&r);
    r
  }

  fn pact_id(r: &CommandResult) -> DefPactId {
    r.continuation.as_ref().expect("a defpact ran").id.clone()
  }

  #[test]
  fn cross_chain_coin_transfer() {
    let mut net = development_network();
    let step0 = transfer_crosschain(&mut net, C1, "1.0");
    let exec = step0.continuation.as_ref().expect("defpact state");
    let provenance = exec
      .yield_
      .as_ref()
      .and_then(|y| y.provenance.as_ref())
      .expect("cross-chain yield");
    assert_eq!(&*provenance.target_chain, "1");
    assert_eq!(balance(&mut net, C0, "sender00"), dec("99999999.0").to_stable_json());

    let proof = net.mine_spv_proof(C0, &step0.req_key, C1).expect("provable");
    assert_eq!(proof.chain, C1);
    let step1 = net
      .send(C1, &Tx::cont(pact_id(&step0), 1).proof(proof.to_base64()))
      .expect("chain 1");
    assert_eq!(ok(&step1).to_stable_json(), "\"Write succeeded\"");
    let names: Vec<&str> = step1.events.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["TRANSFER", "TRANSFER_XCHAIN_RECD", "X_RESUME"]);
    assert_eq!(balance(&mut net, C1, "sender01"), dec("110000001.0").to_stable_json());
    assert_eq!(balance(&mut net, C0, "sender01"), dec("110000000.0").to_stable_json());
    assert_eq!(balance(&mut net, C1, "sender00"), dec("100000000.0").to_stable_json());
  }

  #[test]
  fn a_proof_cannot_be_redeemed_twice() {
    let mut net = development_network();
    let step0 = transfer_crosschain(&mut net, C1, "2.5");
    let proof = net
      .mine_spv_proof(C0, &step0.req_key, C1)
      .expect("provable")
      .to_base64();
    let cont = Tx::cont(pact_id(&step0), 1).proof(proof);
    ok(&net.send(C1, &cont).expect("chain 1"));
    let again = net.send(C1, &cont.clone().nonce("again")).expect("chain 1");
    assert!(
      err(&again).starts_with("Requested defpact execution already completed for defpact id:"),
      "{}",
      err(&again)
    );
    assert_eq!(balance(&mut net, C1, "sender01"), dec("110000002.5").to_stable_json());
  }

  #[test]
  fn a_proof_only_redeems_on_its_target_chain() {
    let mut net = development_network();
    let step0 = transfer_crosschain(&mut net, C1, "1.0");
    let id = pact_id(&step0);

    let for_chain_1 = net
      .mine_spv_proof(C0, &step0.req_key, C1)
      .expect("provable")
      .to_base64();
    let r = net
      .send(C2, &Tx::cont(id.clone(), 1).proof(for_chain_1))
      .expect("chain 2");
    assert_eq!(
      err(&r),
      "Continuation error: verifyCont: cannot redeem continuation proof on wrong targget chain"
    );

    let for_chain_2 = net
      .mine_spv_proof(C0, &step0.req_key, C2)
      .expect("provable")
      .to_base64();
    let r = net.send(C2, &Tx::cont(id, 1).proof(for_chain_2)).expect("chain 2");
    assert!(err(&r).starts_with("Yield provenance does not match"), "{}", err(&r));
    assert_eq!(balance(&mut net, C2, "sender01"), dec("110000000.0").to_stable_json());
  }

  #[test]
  fn a_proof_is_redeemable_only_once_its_root_is_in_the_chain() {
    let mut net = development_network();
    let step0 = transfer_crosschain(&mut net, C2, "1.0");
    assert_eq!(
      net.spv_proof(C0, &step0.req_key, C2).map(|_| ()),
      Err(kda_pact_network::ProofError::TargetNotReachable)
    );
    assert_eq!(
      net
        .spv_proof(C0, &kda_pact_crypto::PactHash::of(b"nothing"), C2)
        .map(|_| ()),
      Err(kda_pact_network::ProofError::TransactionNotFound(
        kda_pact_crypto::PactHash::of(b"nothing")
      ))
    );
    let proof = net.mine_spv_proof(C0, &step0.req_key, C2).expect("provable");
    let height = net
      .chain(C0)
      .expect("chain 0")
      .locate(&step0.req_key)
      .expect("sealed")
      .0;
    let distance = net.version().graph.distance(C2, C0).expect("connected") as u64;
    let root = proof.root().expect("well-formed");
    let target = net
      .chain(C2)
      .expect("chain 2")
      .block(height + distance)
      .expect("reached");
    assert_eq!(root, target.header.hash());

    let mut forged = proof.clone();
    forged.proof = kda_pact_network::merkle::MerkleProof::compose(
      kda_pact_network::merkle::MerkleNode::Input(b"\x00\x14{}".to_vec()),
      &[(
        0,
        &kda_pact_network::merkle::MerkleTree::new(&[kda_pact_network::merkle::MerkleNode::Input(
          b"\x00\x14{}".to_vec(),
        )]),
      )],
    )
    .expect("proof of a lone leaf");
    let r = net
      .send(C2, &Tx::cont(pact_id(&step0), 1).proof(forged.to_base64()))
      .expect("chain 2");
    assert_eq!(
      err(&r),
      "Continuation error: spv verification failed: target header is not in the chain or is out of bounds"
    );
  }

  #[test]
  fn proofs_use_chainwebs_json() {
    let mut net = development_network();
    let step0 = transfer_crosschain(&mut net, C1, "1.0");
    let proof = net.mine_spv_proof(C0, &step0.req_key, C1).expect("provable");
    let json = proof.to_json();
    assert!(json.starts_with("{\"chain\":1,\"object\":\""), "{json}");
    assert!(json.contains(",\"subject\":{\"input\":\""), "{json}");
    assert!(json.ends_with("},\"algorithm\":\"SHA512t_256\"}"), "{json}");
    let decoded = kda_pact_crypto::decode_base64url(proof.to_base64().as_bytes()).expect("base64url");
    assert_eq!(decoded, json.as_bytes());
    assert_eq!(
      OutputProof::from_json(&Json::parse(&json).expect("json")).as_ref(),
      Some(&proof)
    );
  }

  #[test]
  fn verify_spv_txout() {
    let mut net = development_network();
    let source = net
      .send(C0, &Tx::exec("{ \"amount\": 3.0, \"to\": \"sender01\" }"))
      .expect("chain 0");
    ok(&source);
    let proof = net.mine_spv_proof(C0, &source.req_key, C1).expect("provable");
    let data = object(vec![(
      "proof",
      PactValue::from_stable_json(&proof.to_json()).expect("proof as data"),
    )]);
    let verify = |net: &mut Network, chain, kind: &str| {
      net
        .send(
          chain,
          &Tx::exec(format!("(verify-spv \"{kind}\" (read-msg \"proof\"))")).data(data.clone()),
        )
        .expect("chain exists")
    };
    let r = verify(&mut net, C1, "TXOUT");
    assert_eq!(ok(&r).to_stable_json(), "{\"amount\":3,\"to\":\"sender01\"}");
    assert_eq!(
      err(&verify(&mut net, C2, "TXOUT")),
      "SPV verification failure: verifySPV: cannot redeem spv proof on wrong target chain"
    );
    assert_eq!(
      err(&verify(&mut net, C1, "ETH")),
      "SPV verification failure: verifySPV: ETH proof type is not yet supported in Pact5."
    );
    assert_eq!(
      err(&verify(&mut net, C1, "FOO")),
      "SPV verification failure: Unsupported SPV type: FOO"
    );

    let failing = net.send(C0, &Tx::exec("(enforce false \"no\")")).expect("chain 0");
    err(&failing);
    let proof = net.mine_spv_proof(C0, &failing.req_key, C1).expect("provable");
    let data = object(vec![(
      "proof",
      PactValue::from_stable_json(&proof.to_json()).expect("proof as data"),
    )]);
    let r = net
      .send(C1, &Tx::exec("(verify-spv \"TXOUT\" (read-msg \"proof\"))").data(data))
      .expect("chain 1");
    assert_eq!(
      err(&r),
      "SPV verification failure: verifySPV: Failed command result in tx output proof"
    );
  }

  /// pact#1179: the same module on two chains keeps a table per chain.
  #[test]
  fn tables_are_per_chain() {
    let mut net = Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(ChainGraph::triangle()),
      settings: ExecSettings::permissive(),
      genesis: Genesis::default(),
      ..NetworkConfig::development()
    })
    .expect("no genesis");
    let module = r"
      (module test GOVERNANCE
        (defcap GOVERNANCE() true)
        (defschema a-schema foo:string)
        (deftable a-table:{a-schema})
        (defun add(x:string y:string)
          (insert a-table x { 'foo: y }))
        (defun get(x:string)
          (with-read a-table x
            { 'foo := foo }
            { 'foo :  foo })))
      (create-table test.a-table)";
    for r in net.send_all(&Tx::exec(module)).expect("every chain") {
      ok(&r);
    }
    ok(&net.send(C1, &Tx::exec("(test.add \"a\" \"b\")")).expect("chain 1"));
    let found = net.send(C1, &Tx::exec("(test.get \"a\")")).expect("chain 1");
    assert_eq!(ok(&found).to_stable_json(), "{\"foo\":\"b\"}");
    let missing = net.send(C2, &Tx::exec("(test.get \"a\")")).expect("chain 2");
    assert_eq!(err(&missing), "No value found in table test_a-table for key: a");
  }

  #[test]
  fn chain_data_follows_each_chains_blocks() {
    let mut net = development_network();
    net.mine();
    let r = net
      .send(C1, &Tx::exec("(chain-data)").sender("sender00"))
      .expect("chain 1");
    let data = ok(&r).to_stable_json();
    let parent = &net.chain(C1).expect("chain 1").block(1).expect("sealed").header;
    let j = Json::parse(&data).expect("object");
    assert_eq!(j.get("chain-id").and_then(Json::as_str), Some("1"));
    assert_eq!(j.get("block-height").map(Json::to_text).as_deref(), Some("{\"int\":2}"));
    assert_eq!(
      j.get("prev-block-hash").and_then(Json::as_str),
      Some(parent.hash().to_string().as_str())
    );
    assert_eq!(j.get("sender").and_then(Json::as_str), Some("sender00"));
    let meta = r.meta_data.expect("sealed");
    assert_eq!(meta.get("blockHeight"), Some(&Json::Number("2".to_owned())));
    assert_eq!(net.chain(C1).expect("chain 1").height(), 2);
    assert_eq!(net.chain(C0).expect("chain 0").height(), 2);
  }

  #[test]
  fn headers_braid_adjacent_chains() {
    let mut net = development_network();
    net.mine();
    net.mine();
    let graph = ChainGraph::petersen();
    for chain in net.chains() {
      let block = chain.block(2).expect("sealed");
      let header = &block.header;
      assert_eq!(header.chain(), chain.id());
      assert_eq!(header.parent(), chain.block(1).expect("sealed").header.hash());
      let adjacent: Vec<ChainId> = header.fields().adjacents.iter().map(|(c, _)| *c).collect();
      assert_eq!(adjacent, graph.adjacent(chain.id()));
      for &(c, hash) in &header.fields().adjacents {
        let neighbour = net.chain(c).expect("adjacent chain");
        assert_eq!(hash, neighbour.block(1).expect("sealed").header.hash());
      }
    }
    assert_eq!(graph.adjacent(C0), [ChainId(2), ChainId(3), ChainId(5)]);
    assert_eq!(
      ChainGraph::twenty().adjacent(C0),
      [ChainId(5), ChainId(10), ChainId(15)]
    );
  }

  #[test]
  fn signed_commands_are_verified() {
    let mut net = development_network();
    let sender = ACCOUNTS[0];
    let secret: [u8; 32] = decode_base16(sender.secret_key.as_bytes())
      .expect("hex")
      .try_into()
      .expect("32 bytes");
    let tx = Tx::exec("(coin.get-balance \"sender00\")").signed_by(sender.public_key, secret, Vec::new());
    let command = net.command(C0, &tx).expect("chain 0");
    ok(&net.submit(C0, &command).expect("verified"));
    assert!(matches!(net.submit(C1, &command), Err(NetworkError::Rejected(e)) if e.starts_with("Chain id mismatch")));
    let mut tampered = command.clone();
    tampered.sigs.clear();
    assert!(matches!(net.submit(C0, &tampered), Err(NetworkError::Rejected(_))));
  }

  #[test]
  fn manual_mining_keeps_commands_pending() {
    let mut net = Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(ChainGraph::pair()),
      settings: ExecSettings::permissive(),
      genesis: Genesis::default(),
      mining: Mining::Manual,
      backend: Backend::Memory,
      ..NetworkConfig::development()
    })
    .expect("no genesis");
    let r = net.send(C0, &Tx::exec("(+ 1 2)")).expect("chain 0");
    assert!(r.meta_data.is_none());
    assert!(net.poll(C0, &r.req_key).is_none());
    assert_eq!(net.chain(C0).expect("chain 0").pending().count(), 1);
    net.mine();
    assert_eq!(
      net.poll(C0, &r.req_key).map(|p| ok(&p).to_stable_json()),
      Some("{\"int\":3}".to_owned())
    );
  }

  /// The full devnet: twenty chains, so chain 0 to chain 1 is three hops,
  /// each chain in its own SQLite file.
  #[test]
  fn twenty_chain_network_on_sqlite() {
    let dir = std::env::temp_dir().join(format!("kda-pact-network-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let mut net = Network::new(NetworkConfig {
      backend: Backend::Sqlite(dir.clone()),
      ..NetworkConfig::development()
    })
    .expect("genesis runs");
    assert_eq!(net.chains().len(), 20);
    assert_eq!(net.version().graph.distance(C0, C1), Some(3));
    let step0 = transfer_crosschain(&mut net, C1, "4.0");
    let proof = net.mine_spv_proof(C0, &step0.req_key, C1).expect("provable");
    ok(
      &net
        .send(C1, &Tx::cont(pact_id(&step0), 1).proof(proof.to_base64()))
        .expect("chain 1"),
    );
    assert_eq!(balance(&mut net, C1, "sender01"), dec("110000004.0").to_stable_json());
    assert!(dir.join("chain-19.sqlite").exists());
    drop(net);
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn a_proof_can_target_its_own_chain() {
    let mut net = development_network();
    let source = net.send(C0, &Tx::exec("{ \"n\": 1 }")).expect("chain 0");
    let proof = net.spv_proof(C0, &source.req_key, C0).expect("sealed on chain 0");
    let data = object(vec![(
      "proof",
      PactValue::from_stable_json(&proof.to_json()).expect("proof as data"),
    )]);
    let r = net
      .send(C0, &Tx::exec("(verify-spv \"TXOUT\" (read-msg \"proof\"))").data(data))
      .expect("chain 0");
    assert_eq!(ok(&r).to_stable_json(), "{\"n\":{\"int\":1}}");
  }
}

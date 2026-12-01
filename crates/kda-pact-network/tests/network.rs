//! The development network end to end: blocks, cross-chain transfers redeemed with
//! SPV proofs, per-chain state, and when blocks are sealed.

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use kda_pact_api::LocalOptions;
  use kda_pact_api::{CommandResult, PactResult};
  use kda_pact_crypto::decode_base16;
  use kda_pact_network::genesis::ACCOUNTS;
  use kda_pact_network::{
    Backend, BlockTime, ChainGraph, ChainId, ChainwebVersion, ExecSettings, LocalResult, Mining, MiningPolicy, Network,
    NetworkConfig, OutputProof, Tx, cap,
  };
  use kda_pact_num::Decimal;
  use kda_pact_value::json::Json;
  use kda_pact_value::{DefPactId, Field, Object, PactValue};

  const C0: ChainId = ChainId(0);
  const C1: ChainId = ChainId(1);
  const C2: ChainId = ChainId(2);

  /// The development genesis and execution settings over the ten-chain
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

  /// An account's balance, asked for by `sender09`, who pays for asking.
  fn balance(net: &mut Network, chain: ChainId, account: &str) -> String {
    let r = net
      .send(chain, &paid(format!("(coin.get-balance \"{account}\")")))
      .expect("chain exists");
    match ok(&r) {
      PactValue::Decimal(d) => d.normalize().to_string(),
      v => panic!("not a balance: {}", v.to_stable_json()),
    }
  }

  /// `start` plus `delta` less the gas `paid` cost at the default price.
  fn after(start: &str, delta: &str, paid: &[&CommandResult]) -> String {
    let price = Decimal::parse("0.00000001").expect("decimal");
    let mut d = Decimal::parse(start)
      .expect("decimal")
      .add(&Decimal::parse(delta).expect("decimal"));
    for r in paid {
      let gas = Decimal::from_integer(kda_pact_num::Integer::from(i64::try_from(r.gas).expect("gas")));
      d = d.sub(&gas.mul(&price));
    }
    d.normalize().to_string()
  }

  /// Code paid for by `sender09`.
  fn paid(code: impl Into<String>) -> Tx {
    let payer = ACCOUNTS[9];
    Tx::exec(code).sender(payer.name).signer(payer.public_key, Vec::new())
  }

  /// Step 1 of a cross-chain defpact on its target, paid for by `sender01`.
  fn cont(id: DefPactId, proof: String) -> Tx {
    let payer = ACCOUNTS[1];
    Tx::cont(id, 1)
      .proof(proof)
      .sender(payer.name)
      .signer(payer.public_key, Vec::new())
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
        cap("coin.GAS", Vec::new()).expect("qualified"),
      ],
    );
    let r = net.send(C0, &tx).expect("chain 0");
    ok(&r);
    r
  }

  fn key(r: &CommandResult) -> kda_pact_crypto::PactHash {
    r.req_key.hash().expect("a command's request key")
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
    assert_eq!(balance(&mut net, C0, "sender00"), after("100000000", "-1", &[&step0]));

    let proof = net.mine_spv_proof(C0, &key(&step0), C1).expect("provable");
    assert_eq!(proof.chain, C1);
    let step1 = net
      .send(C1, &cont(pact_id(&step0), proof.to_base64()))
      .expect("chain 1");
    assert_eq!(ok(&step1).to_stable_json(), "\"Write succeeded\"");
    let names: Vec<&str> = step1.events.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["TRANSFER", "TRANSFER_XCHAIN_RECD", "X_RESUME", "TRANSFER"]);
    assert_eq!(balance(&mut net, C1, "sender01"), after("110000000", "1", &[&step1]));
    assert_eq!(balance(&mut net, C0, "sender01"), "110000000");
    assert_eq!(balance(&mut net, C1, "sender00"), "100000000");
  }

  #[test]
  fn a_proof_cannot_be_redeemed_twice() {
    let mut net = development_network();
    let step0 = transfer_crosschain(&mut net, C1, "2.5");
    let proof = net.mine_spv_proof(C0, &key(&step0), C1).expect("provable").to_base64();
    let cont = cont(pact_id(&step0), proof);
    let first = net.send(C1, &cont).expect("chain 1");
    ok(&first);
    let again = net.send(C1, &cont.clone().nonce("again")).expect("chain 1");
    assert!(
      err(&again).starts_with("Requested defpact execution already completed for defpact id:"),
      "{}",
      err(&again)
    );
    assert_eq!(
      balance(&mut net, C1, "sender01"),
      after("110000000", "2.5", &[&first, &again])
    );
  }

  /// A command sent twice in one batch is accepted once, as Chainweb's
  /// pending set holds a request key once, and both request keys come
  /// back.
  #[test]
  fn a_command_repeated_in_a_batch_runs_once() {
    let mut net = development_network();
    let payer = ACCOUNTS[9];
    let secret: [u8; 32] = decode_base16(payer.secret_key.as_bytes())
      .expect("hex")
      .try_into()
      .expect("32 bytes");
    let tx = Tx::exec("(+ 1 2)")
      .sender(payer.name)
      .signed_by(payer.public_key, secret, Vec::new());
    let command = net.command(C0, &tx).expect("chain 0");
    let keys = net
      .submit_batch(C0, &[command.clone(), command.clone()])
      .expect("accepted");
    assert_eq!(keys, [command.hash, command.hash]);
    let chain = net.chain(C0).expect("chain 0");
    let (height, _) = chain.locate(&command.hash).expect("sealed");
    assert_eq!(chain.block(height).expect("its block").results.len(), 1);
  }

  /// The mempool refuses a continuation of a defpact that has completed,
  /// before it runs.
  #[test]
  fn the_mempool_refuses_continuing_a_completed_defpact() {
    let mut net = development_network();
    let step0 = transfer_crosschain(&mut net, C1, "2.5");
    let proof = net.mine_spv_proof(C0, &key(&step0), C1).expect("provable").to_base64();
    ok(&net.send(C1, &cont(pact_id(&step0), proof.clone())).expect("chain 1"));
    let payer = ACCOUNTS[1];
    let secret: [u8; 32] = decode_base16(payer.secret_key.as_bytes())
      .expect("hex")
      .try_into()
      .expect("32 bytes");
    let again = Tx::cont(pact_id(&step0), 1)
      .proof(proof)
      .sender(payer.name)
      .signed_by(payer.public_key, secret, Vec::new())
      .nonce("again");
    let command = net.command(C1, &again).expect("chain 1");
    let refused = net.submit(C1, &command).expect_err("completed");
    assert_eq!(
      refused.to_string(),
      format!(
        "One or more transactions were invalid: Transaction \"{}\" at index 0 failed with: This transaction is attempting to complete an already-completed defpact ID: \"{}\"",
        command.hash,
        pact_id(&step0).0
      )
    );
  }

  #[test]
  fn a_proof_only_redeems_on_its_target_chain() {
    let mut net = development_network();
    let step0 = transfer_crosschain(&mut net, C1, "1.0");
    let id = pact_id(&step0);

    let for_chain_1 = net.mine_spv_proof(C0, &key(&step0), C1).expect("provable").to_base64();
    let r = net.send(C2, &cont(id.clone(), for_chain_1)).expect("chain 2");
    assert_eq!(
      err(&r),
      "Continuation error: verifyCont: cannot redeem continuation proof on wrong targget chain"
    );

    let for_chain_2 = net.mine_spv_proof(C0, &key(&step0), C2).expect("provable").to_base64();
    let r2 = net.send(C2, &cont(id, for_chain_2)).expect("chain 2");
    assert!(err(&r2).starts_with("Yield provenance does not match"), "{}", err(&r2));
    assert_eq!(balance(&mut net, C2, "sender01"), after("110000000", "0", &[&r, &r2]));
  }

  #[test]
  fn a_proof_is_redeemable_only_once_its_root_is_in_the_chain() {
    let mut net = development_network();
    let step0 = transfer_crosschain(&mut net, C2, "1.0");
    assert_eq!(
      net.spv_proof(C0, &key(&step0), C2).map(|_| ()),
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
    let proof = net.mine_spv_proof(C0, &key(&step0), C2).expect("provable");
    let height = net.chain(C0).expect("chain 0").locate(&key(&step0)).expect("sealed").0;
    let distance = net.version().graph.distance(C2, C0).expect("connected") as u64;
    let root = proof.root().expect("well-formed");
    let target = net
      .chain(C2)
      .expect("chain 2")
      .block(height + distance)
      .expect("reached");
    assert_eq!(root, target.header.hash());

    let mut forged = proof.clone();
    forged.proof = kda_chainweb_payload::merkle::MerkleProof::compose(
      kda_chainweb_payload::merkle::MerkleNode::Input(b"\x00\x14{}".to_vec()),
      &[(
        0,
        &kda_chainweb_payload::merkle::MerkleTree::new(&[kda_chainweb_payload::merkle::MerkleNode::Input(
          b"\x00\x14{}".to_vec(),
        )]),
      )],
    )
    .expect("proof of a lone leaf");
    let r = net
      .send(C2, &cont(pact_id(&step0), forged.to_base64()))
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
    let proof = net.mine_spv_proof(C0, &key(&step0), C1).expect("provable");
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
      .send(C0, &paid("{ \"amount\": 3.0, \"to\": \"sender01\" }"))
      .expect("chain 0");
    ok(&source);
    let proof = net.mine_spv_proof(C0, &key(&source), C1).expect("provable");
    let data = object(vec![(
      "proof",
      PactValue::from_stable_json(&proof.to_json()).expect("proof as data"),
    )]);
    let verify = |net: &mut Network, chain, kind: &str| {
      net
        .send(
          chain,
          &paid(format!("(verify-spv \"{kind}\" (read-msg \"proof\"))")).data(data.clone()),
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

    let failing = net.send(C0, &paid("(enforce false \"no\")")).expect("chain 0");
    err(&failing);
    let proof = net.mine_spv_proof(C0, &key(&failing), C1).expect("provable");
    let data = object(vec![(
      "proof",
      PactValue::from_stable_json(&proof.to_json()).expect("proof as data"),
    )]);
    let r = net
      .send(C1, &paid("(verify-spv \"TXOUT\" (read-msg \"proof\"))").data(data))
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
      genesis: false,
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
    net.mine().expect("mined");
    let r = net
      .send(
        C1,
        &Tx::exec("(chain-data)")
          .sender("sender00")
          .signer(ACCOUNTS[0].public_key, Vec::new()),
      )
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
    net.mine().expect("mined");
    net.mine().expect("mined");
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
    let tx = Tx::exec("(coin.get-balance \"sender00\")")
      .sender(sender.name)
      .signed_by(sender.public_key, secret, Vec::new());
    let command = net.command(C0, &tx).expect("chain 0");
    let mut tampered = net.command(C0, &tx.clone().nonce("unsigned")).expect("chain 0");
    tampered.sigs.clear();
    let rejected = net.submit(C1, &command).expect_err("for chain 0");
    assert_eq!(
      rejected.to_string(),
      format!(
        "One or more transactions were invalid: Transaction \"{}\" at index 0 failed with: Transaction metadata (chain id, chainweb version) conflicts with this endpoint",
        command.hash
      )
    );
    ok(&net.submit(C0, &command).expect("verified"));
    let again = net.submit(C0, &command).expect_err("a duplicate");
    assert!(
      again
        .to_string()
        .ends_with("failed with: Transaction already exists on chain"),
      "{again}"
    );
    let unsigned = net.submit(C0, &tampered).expect_err("unsigned");
    assert!(
      unsigned.to_string().ends_with(
        "failed with: Invalid transaction sigs: The number of signers and signatures do not match. Number of signers: 1. Number of signatures: 0."
      ),
      "{unsigned}"
    );
  }

  #[test]
  fn manual_mining_keeps_commands_pending() {
    let mut net = Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(ChainGraph::pair()),
      settings: ExecSettings::permissive(),
      genesis: false,
      mining: Mining::Manual,
      backend: Backend::Memory,
      ..NetworkConfig::development()
    })
    .expect("no genesis");
    let r = net.send(C0, &Tx::exec("(+ 1 2)")).expect("chain 0");
    assert!(r.meta_data.is_none());
    assert!(net.poll(C0, &key(&r)).is_none());
    assert_eq!(net.chain(C0).expect("chain 0").pending().count(), 1);
    net.mine().expect("mined");
    assert_eq!(
      net.poll(C0, &key(&r)).map(|p| ok(&p).to_stable_json()),
      Some("{\"int\":3}".to_owned())
    );
  }

  fn scheduled(policy: MiningPolicy, block_time: BlockTime) -> Network {
    Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(ChainGraph::pair()),
      settings: ExecSettings::permissive(),
      genesis: false,
      mining: Mining::OnDemand(policy),
      block_time,
      ..NetworkConfig::development()
    })
    .expect("no genesis")
  }

  /// The mining schedule seals a batch's flush and confirmation rounds;
  /// on the simulated clock, before `send` answers.
  #[test]
  fn the_schedule_seals_a_batch_and_its_confirmations() {
    let policy = MiningPolicy {
      confirmations: 3,
      idle_period: std::time::Duration::from_secs(10),
      ..MiningPolicy::devnet()
    };
    let mut net = scheduled(policy, BlockTime::Interval(30_000_000));
    let r = net.send(C0, &Tx::exec("(+ 1 2)")).expect("chain 0");
    let height = r
      .meta_data
      .as_ref()
      .and_then(|m| m.get("blockHeight"))
      .map(Json::to_text);
    assert_eq!(height.as_deref(), Some("1"));
    assert_eq!(
      net.chain(C1).expect("chain 1").height(),
      4,
      "a flush and three confirmations"
    );
    assert_eq!(net.produce().expect("nothing owed"), None);
    assert_eq!(
      net.chain(C0).expect("chain 0").height(),
      4,
      "no idle blocks on a simulated clock"
    );

    let mut manual = scheduled(policy, BlockTime::Interval(30_000_000));
    manual.set_mining(Mining::Manual);
    manual.send(C0, &Tx::exec("(+ 1 2)")).expect("chain 0");
    assert_eq!(manual.chain(C0).expect("chain 0").height(), 0);
  }

  /// On the system clock the schedule says when to ask again.
  #[test]
  fn on_the_system_clock_the_schedule_waits() {
    let policy = MiningPolicy {
      batch_period: std::time::Duration::from_secs(60),
      idle_period: std::time::Duration::ZERO,
      ..MiningPolicy::devnet()
    };
    let mut net = scheduled(policy, BlockTime::WallClock);
    let start = net.chain(C0).expect("chain 0").height();
    let command = net.command(C0, &Tx::exec("(+ 1 2)")).expect("a command");
    net.submit(C0, &command).expect("taken in");
    assert_eq!(
      net.chain(C0).expect("chain 0").height(),
      start,
      "the batch is still open"
    );
    let wait = net.produce().expect("nothing to seal yet").expect("a wait");
    assert!(
      wait > std::time::Duration::from_secs(50) && wait <= std::time::Duration::from_secs(60),
      "{wait:?}"
    );
  }

  /// The full development network: twenty chains, so chain 0 to chain 1 is three hops,
  /// each chain in its own SQLite file.
  #[cfg(feature = "sqlite")]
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
    let proof = net.mine_spv_proof(C0, &key(&step0), C1).expect("provable");
    ok(
      &net
        .send(C1, &cont(pact_id(&step0), proof.to_base64()))
        .expect("chain 1"),
    );
    assert_eq!(balance(&mut net, C1, "sender01").split('.').next(), Some("110000003"));
    assert!(dir.join("chain-19.sqlite").exists());
    drop(net);
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn a_proof_can_target_its_own_chain() {
    let mut net = development_network();
    let source = net.send(C0, &paid("{ \"n\": 1 }")).expect("chain 0");
    let proof = net.spv_proof(C0, &key(&source), C0).expect("sealed on chain 0");
    let data = object(vec![(
      "proof",
      PactValue::from_stable_json(&proof.to_json()).expect("proof as data"),
    )]);
    let r = net
      .send(C0, &paid("(verify-spv \"TXOUT\" (read-msg \"proof\"))").data(data))
      .expect("chain 0");
    assert_eq!(ok(&r).to_stable_json(), "{\"n\":{\"int\":1}}");
  }

  /// Each block opens with the miner's coinbase, and the miner is paid
  /// the gas of each command; the sender pays the gas it used at its
  /// price, nothing for the rest of its limit.
  #[test]
  fn blocks_pay_the_miner() {
    let miner = ACCOUNTS[2];
    let mut net = Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(ChainGraph::petersen()),
      miner: kda_pact_network::Miner::new("miner-1", [miner.public_key.to_owned()]),
      ..NetworkConfig::development()
    })
    .expect("genesis runs");
    let r = net.send(C0, &paid("(+ 1 2)")).expect("chain 0");
    ok(&r);
    assert_eq!(r.events.len(), 1);
    assert_eq!(r.events[0].name, "TRANSFER");
    assert_eq!(
      r.events[0].params[..2]
        .iter()
        .map(PactValue::to_stable_json)
        .collect::<Vec<_>>(),
      ["\"sender09\"", "\"miner-1\""]
    );
    // Two coinbases (the block that sealed the command and the one being
    // built) and the command's fee: `after` subtracts what `r` paid, so
    // subtracting that from zero gives the fee negated.
    let fee = Decimal::parse(&after("0", "0", &[&r])).expect("decimal").neg();
    assert_eq!(
      balance(&mut net, C0, "miner-1"),
      Decimal::parse("4.609046")
        .expect("decimal")
        .add(&fee)
        .normalize()
        .to_string()
    );
    // Asking sealed a third block on every chain.
    assert_eq!(balance(&mut net, C1, "miner-1"), "6.913569");
    let block = net.chain(C0).expect("chain 0").block(1).expect("sealed");
    assert_eq!(
      block.transactions.miner_data,
      format!(
        r#"{{"account":"miner-1","predicate":"keys-all","public-keys":["{}"]}}"#,
        miner.public_key
      )
      .into_bytes()
    );
    let coinbase = String::from_utf8(block.outputs.coinbase.clone()).expect("utf-8");
    assert!(
      coinbase.contains(r#""result":{"status":"success","data":"Write succeeded"}"#),
      "{coinbase}"
    );
  }

  /// A signer scoped to a station's `GAS_PAYER` has the station pay: the
  /// purchase runs inside that capability, which sees the command.
  #[test]
  fn a_gas_station_pays_for_gas() {
    let mut net = development_network();
    let station = r#"(namespace 'free)
      (module station G
        (defcap G () true)
        (defcap GAS_PAYER:bool (user:string limit:integer price:decimal)
          (enforce (= (read-msg "tx-type") "exec") "exec only")
          (enforce (= (read-msg "exec-code") ["(+ 1 2)"]) "this code only")
          (compose-capability (ALLOW_GAS)))
        (defcap ALLOW_GAS () true)
        (defun gas-guard () (require-capability (coin.GAS)) (require-capability (ALLOW_GAS)))
        (defun create-gas-payer-guard:guard () (create-user-guard (gas-guard))))"#;
    ok(&net.send(C0, &paid(station)).expect("chain 0"));
    let funder = ACCOUNTS[9];
    let fund = Tx::exec(r#"(coin.transfer-create "sender09" "station" (free.station.create-gas-payer-guard) 10.0)"#)
      .sender(funder.name)
      .signer(
        funder.public_key,
        vec![
          cap(
            "coin.TRANSFER",
            vec![string("sender09"), string("station"), dec("10.0")],
          )
          .expect("qualified"),
          cap("coin.GAS", Vec::new()).expect("qualified"),
        ],
      );
    ok(&net.send(C0, &fund).expect("chain 0"));
    let user = ACCOUNTS[5];
    let gas_payer = |code: &str| {
      Tx::exec(code).sender("station").signer(
        user.public_key,
        vec![
          cap(
            "free.station.GAS_PAYER",
            vec![
              string("user"),
              PactValue::Integer(kda_pact_num::Integer::from(1)),
              dec("1.0"),
            ],
          )
          .expect("qualified"),
        ],
      )
    };
    let r = net.send(C0, &gas_payer("(+ 1 2)")).expect("paid by the station");
    assert_eq!(ok(&r).to_stable_json(), "{\"int\":3}");
    assert_eq!(balance(&mut net, C0, "station"), after("10", "0", &[&r]));
    assert_eq!(balance(&mut net, C0, user.name), "150000000");
    let refused = net.send(C0, &gas_payer("(+ 2 2)")).expect_err("not this code");
    assert!(
      refused.to_string().contains("Failed to buy gas: this code only"),
      "{refused}"
    );
  }

  /// The gas bought and the initial gas count toward the limit, so a
  /// payload that runs out reports the whole limit and the total.
  #[test]
  fn a_command_out_of_gas_pays_its_whole_limit() {
    let mut net = development_network();
    let r = net
      .send(C0, &paid("(fold (+) 0 (enumerate 0 100000))").gas_limit(300))
      .expect("paid for");
    let message = err(&r);
    assert!(message.starts_with("Gas limit \"300\"exceeded: "), "{message}");
    assert_eq!(r.gas, 300);
    assert_eq!(r.events.len(), 1, "the fee's TRANSFER");
  }

  /// `/local` with a rewind depth reads the chain as a block built on an
  /// earlier one would: rows, modules and tables as that block left them,
  /// its height in the metadata, and the genesis block past genesis.
  #[test]
  fn local_reads_as_of_an_earlier_block() {
    let dir = std::env::temp_dir().join(format!("kda-pact-network-rewind-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let backends = [
      Backend::Memory,
      #[cfg(feature = "sqlite")]
      Backend::Sqlite(dir.clone()),
    ];
    for backend in backends {
      let mut net = Network::new(NetworkConfig {
        version: ChainwebVersion::development_with(ChainGraph::pair()),
        settings: ExecSettings::permissive(),
        genesis: false,
        backend: backend.clone(),
        ..NetworkConfig::development()
      })
      .expect("no genesis");
      let module = |v: u8| {
        format!(
          "(module m G (defcap G () true) (defschema s a:integer) (deftable t:{{s}}) (defun v () {v}) (defun set (a:integer) (write t \"k\" {{ \"a\": a }})) (defun get () (at 'a (read t \"k\"))))"
        )
      };
      let blocks = [
        format!("{} (create-table m.t) (m.set 1)", module(1)),
        format!("{} (m.set 2)", module(2)),
        "(module n G (defcap G () true) (defschema s a:integer) (deftable u:{s}) (defun ks () (keys u))) (create-table n.u)".to_owned(),
      ];
      for code in blocks {
        ok(&net.send(C0, &Tx::exec(code)).expect("chain 0"));
      }
      assert_eq!(net.chain(C0).expect("chain 0").height(), 3);
      let local = |net: &mut Network, code: &str, depth: u64| -> CommandResult {
        let command = net.command(C0, &Tx::exec(code)).expect("chain 0");
        let options = LocalOptions {
          rewind_depth: depth,
          ..LocalOptions::default()
        };
        match net.local(C0, &command, options).expect("chain 0") {
          LocalResult::Legacy(r) => r,
          other => panic!("{other:?}"),
        }
      };
      let height = |r: &CommandResult| {
        r.meta_data
          .as_ref()
          .and_then(|m| m.get("blockHeight"))
          .map(Json::to_text)
      };
      let state = "(format \"{} {}\" [(m.get) (m.v)])";
      for (depth, expected, block) in [(0, "\"2 2\"", "4"), (1, "\"2 2\"", "3"), (2, "\"1 1\"", "2")] {
        let r = local(&mut net, state, depth);
        assert_eq!(ok(&r).to_stable_json(), expected, "{backend:?} at depth {depth}");
        assert_eq!(height(&r).as_deref(), Some(block), "{backend:?} at depth {depth}");
      }
      ok(&local(&mut net, "(n.ks)", 0));
      err(&local(&mut net, "(n.ks)", 1));
      for depth in [3, 4, u64::MAX] {
        let r = local(&mut net, "(m.v)", depth);
        assert!(
          err(&r).contains("Module m has no such member"),
          "{backend:?} at depth {depth}: {}",
          err(&r)
        );
        let r = local(&mut net, "1", depth);
        assert_eq!(height(&r).as_deref(), Some("1"), "{backend:?} at depth {depth}");
      }
      ok(&local(&mut net, "(m.set 9)", 2));
      assert_eq!(
        ok(&local(&mut net, state, 0)).to_stable_json(),
        "\"2 2\"",
        "{backend:?}"
      );
      ok(&net.send(C0, &Tx::exec("(m.set 3)")).expect("chain 0"));
      assert_eq!(
        ok(&local(&mut net, state, 0)).to_stable_json(),
        "\"3 2\"",
        "{backend:?}"
      );
      assert_eq!(
        ok(&local(&mut net, state, 1)).to_stable_json(),
        "\"2 2\"",
        "{backend:?}"
      );
    }
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn snapshot_and_restore_rolls_back_state_and_blocks() {
    let mut net = Network::new(NetworkConfig {
      version: ChainwebVersion::development(),
      genesis: true,
      packages: kda_pact_network::prelude(),
      ..NetworkConfig::development()
    })
    .expect("20-chain genesis");
    let local_balance = |net: &mut Network, cid: ChainId, account: &str| -> String {
      let cmd = net
        .command(cid, &Tx::exec(format!("(coin.get-balance \"{account}\")")))
        .expect("chain exists");
      match net.local(cid, &cmd, LocalOptions::default()).expect("local") {
        LocalResult::Legacy(r) => ok(&r).to_stable_json(),
        other => panic!("{other:?}"),
      }
    };
    let before_height = net.chain(C0).unwrap().height();
    let before_hash = net.chain(C0).unwrap().head().header.hash();
    let snap = net.snapshot().expect("memory network supports snapshots");

    // Mutate chain 0 and mine several rounds across all 20 chains.
    let c19 = ChainId(19);
    let sender = ACCOUNTS[0];
    let key: [u8; 32] = decode_base16(sender.secret_key.as_bytes()).unwrap().try_into().unwrap();
    let tx = Tx::exec("(coin.transfer \"sender00\" \"sender01\" 25.0)")
      .sender(sender.name)
      .signed_by(
        sender.public_key,
        key,
        vec![
          cap("coin.GAS", vec![]).unwrap(),
          cap(
            "coin.TRANSFER",
            vec![string("sender00"), string("sender01"), dec("25.0")],
          )
          .unwrap(),
        ],
      );
    ok(&net.send(C0, &tx).expect("send on chain 0"));
    net.mine().expect("mine");
    assert!(net.chain(C0).unwrap().height() > before_height);
    assert!(net.chain(c19).unwrap().height() > before_height);
    assert_eq!(local_balance(&mut net, C0, "sender01"), "110000025");

    // Restore snapshot: heights, tip hashes, and balances revert cleanly.
    assert!(net.restore(&snap));
    assert_eq!(net.chain(C0).unwrap().height(), before_height);
    assert_eq!(net.chain(C0).unwrap().head().header.hash(), before_hash);
    assert_eq!(net.chain(c19).unwrap().height(), before_height);
    assert_eq!(local_balance(&mut net, C0, "sender01"), "110000000");

    // Network remains fully usable after restore.
    ok(&net.send(C0, &tx).expect("send after restore"));
    assert_eq!(local_balance(&mut net, C0, "sender01"), "110000025");
  }

  #[test]
  fn twenty_chain_template_cache_produces_identical_networks() {
    let config = || NetworkConfig {
      version: ChainwebVersion::development(),
      genesis: true,
      packages: kda_pact_network::prelude(),
      ..NetworkConfig::development()
    };
    let mut first = Network::new(config()).expect("first 20-chain network");
    let mut second = Network::new(config()).expect("cached 20-chain network");
    assert_eq!(first.chain(C0).unwrap().height(), second.chain(C0).unwrap().height());
    for cid in 0..20 {
      let c = ChainId(cid);
      assert_eq!(
        first.chain(c).unwrap().head().header.hash(),
        second.chain(c).unwrap().head().header.hash(),
        "tip hash mismatch on chain {cid}"
      );
      assert_eq!(
        first.chain(c).unwrap().head().header.payload_hash(),
        second.chain(c).unwrap().head().header.payload_hash(),
        "payload hash mismatch on chain {cid}"
      );
    }
    let query = |net: &mut Network, cid: ChainId| -> String {
      let cmd = net
        .command(cid, &Tx::exec("(coin.get-balance \"sender00\")"))
        .expect("chain exists");
      match net.local(cid, &cmd, LocalOptions::default()).expect("local") {
        LocalResult::Legacy(r) => ok(&r).to_stable_json(),
        other => panic!("{other:?}"),
      }
    };
    assert_eq!(query(&mut first, C0), query(&mut second, C0));
    assert_eq!(query(&mut first, ChainId(19)), query(&mut second, ChainId(19)));
  }

  #[test]
  fn revert_matches_clean_network_row_for_row_across_twenty_chains() {
    let config = || NetworkConfig {
      version: ChainwebVersion::development(),
      genesis: true,
      packages: kda_pact_network::prelude(),
      ..NetworkConfig::development()
    };
    let clean = Network::new(config()).expect("clean 20-chain network");
    let mut net = Network::new(config()).expect("working 20-chain network");

    let base = net.take_snapshot().expect("snapshot on memory backend");
    let sender = ACCOUNTS[0];
    let key: [u8; 32] = decode_base16(sender.secret_key.as_bytes()).unwrap().try_into().unwrap();
    let tx = Tx::exec("(coin.transfer \"sender00\" \"sender01\" 12.5)")
      .sender(sender.name)
      .signed_by(
        sender.public_key,
        key,
        vec![
          cap("coin.GAS", vec![]).unwrap(),
          cap(
            "coin.TRANSFER",
            vec![string("sender00"), string("sender01"), dec("12.5")],
          )
          .unwrap(),
        ],
      );
    let results = net.send_all(&tx).expect("transfer on all 20 chains");
    assert_eq!(results.len(), 20);
    let sent_key = results[0].req_key.hash().unwrap();
    assert!(net.poll(C0, &sent_key).is_some());

    // Revert back to `base`: every table on every chain matches `clean` row for row.
    net.revert_snapshot(base).expect("revert");
    assert!(net.poll(C0, &sent_key).is_none());
    for cid in 0..20 {
      let c = ChainId(cid);
      assert_eq!(
        net.chain(c).unwrap().height(),
        clean.chain(c).unwrap().height(),
        "height mismatch on chain {cid}"
      );
      assert_eq!(
        net.chain(c).unwrap().dump_tables(),
        clean.chain(c).unwrap().dump_tables(),
        "table state mismatch on chain {cid}"
      );
    }

    // Re-sending the exact same command after revert succeeds (mempool forgot it).
    ok(&net.send(C0, &tx).expect("re-send after revert"));
    // Non-consuming: reverting to `base` a second time still works.
    net.revert_snapshot(base).expect("second revert");
    assert_eq!(
      net.chain(C0).unwrap().dump_tables(),
      clean.chain(C0).unwrap().dump_tables()
    );
  }

  #[test]
  fn snapshot_replay_branches_support_load_fixture_and_release() {
    let mut net = development_network();
    let base = net.take_snapshot().unwrap();
    let sender = ACCOUNTS[0];
    let key: [u8; 32] = decode_base16(sender.secret_key.as_bytes()).unwrap().try_into().unwrap();
    let transfer = |amount: &str| {
      Tx::exec(format!("(coin.transfer \"sender00\" \"sender01\" {amount})"))
        .sender(sender.name)
        .signed_by(
          sender.public_key,
          key,
          vec![
            cap("coin.GAS", vec![]).unwrap(),
            cap(
              "coin.TRANSFER",
              vec![string("sender00"), string("sender01"), dec(amount)],
            )
            .unwrap(),
          ],
        )
    };
    let local_bal = |net: &mut Network| -> String {
      let cmd = net.command(C0, &Tx::exec("(coin.get-balance \"sender01\")")).unwrap();
      match net.local(C0, &cmd, LocalOptions::default()).unwrap() {
        LocalResult::Legacy(r) => ok(&r).to_stable_json(),
        other => panic!("{other:?}"),
      }
    };

    // Fixture A: +10.0
    ok(&net.send(C0, &transfer("10.0")).unwrap());
    let snap_a = net.take_snapshot().unwrap();
    let tables_a = net.chain(C0).unwrap().dump_tables();
    assert_eq!(local_bal(&mut net), "110000010");

    // Test 1 mutates past fixture A (+5.0) and reverts to base (detaching snap_a).
    ok(&net.send(C0, &transfer("5.0")).unwrap());
    assert_eq!(local_bal(&mut net), "110000015");
    net.revert_snapshot(base).unwrap();
    assert_eq!(local_bal(&mut net), "110000000");

    // Fixture B on another branch: +25.0
    ok(&net.send(C0, &transfer("25.0")).unwrap());
    let snap_b = net.take_snapshot().unwrap();
    let tables_b = net.chain(C0).unwrap().dump_tables();
    assert_eq!(local_bal(&mut net), "110000025");

    // Fast-forward back to Fixture A (rewinds B, replays A).
    net.revert_snapshot(snap_a).unwrap();
    assert_eq!(local_bal(&mut net), "110000010");
    assert_eq!(net.chain(C0).unwrap().dump_tables(), tables_a);

    // Mutate past Fixture A, then jump to Fixture B!
    ok(&net.send(C0, &transfer("3.0")).unwrap());
    net.revert_snapshot(snap_b).unwrap();
    assert_eq!(local_bal(&mut net), "110000025");
    assert_eq!(net.chain(C0).unwrap().dump_tables(), tables_b);

    // Release snap_a -> reverting to it now fails with UnknownSnapshot.
    assert!(net.release_snapshot(snap_a));
    assert!(!net.release_snapshot(snap_a));
    assert!(matches!(
      net.revert_snapshot(snap_a),
      Err(kda_pact_network::NetworkError::UnknownSnapshot(_))
    ));
  }

  #[test]
  fn forks_diverge_independently_and_sqlite_refuses_snapshots() {
    let base = development_network();
    let mut fork_a = base.fork().expect("fork A");
    let mut fork_b = base.fork().expect("fork B");
    let sender = ACCOUNTS[0];
    let key: [u8; 32] = decode_base16(sender.secret_key.as_bytes()).unwrap().try_into().unwrap();
    let xfer = |to: &str, amt: &str| {
      Tx::exec(format!("(coin.transfer \"sender00\" \"{to}\" {amt})"))
        .sender(sender.name)
        .signed_by(
          sender.public_key,
          key,
          vec![
            cap("coin.GAS", vec![]).unwrap(),
            cap("coin.TRANSFER", vec![string("sender00"), string(to), dec(amt)]).unwrap(),
          ],
        )
    };
    ok(&fork_a.send(C0, &xfer("sender01", "7.0")).unwrap());
    ok(&fork_b.send(C0, &xfer("sender02", "9.0")).unwrap());
    assert_eq!(balance(&mut fork_a, C0, "sender01"), "110000007");
    assert_eq!(balance(&mut fork_a, C0, "sender02"), "120000000");
    assert_eq!(balance(&mut fork_b, C0, "sender01"), "110000000");
    assert_eq!(balance(&mut fork_b, C0, "sender02"), "120000009");

    // SQLite backend refuses snapshots and forks clearly.
    let dir = std::env::temp_dir().join(format!("pact-net-snap-sqlite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut sq = Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(ChainGraph::pair()),
      backend: Backend::Sqlite(dir.clone()),
      genesis: false,
      settings: ExecSettings::permissive(),
      ..NetworkConfig::development()
    })
    .unwrap();
    assert!(matches!(
      sq.take_snapshot(),
      Err(kda_pact_network::NetworkError::SnapshotsRequireMemory)
    ));
    assert!(matches!(
      sq.fork(),
      Err(kda_pact_network::NetworkError::SnapshotsRequireMemory)
    ));
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn clock_advance_and_set_move_block_time_and_revert_with_snapshot() {
    let mut net = Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(ChainGraph::pair()),
      block_time: BlockTime::WallClock,
      ..NetworkConfig::development()
    })
    .unwrap();
    let snap = net.take_snapshot().unwrap();
    let t0 = net.chain(C0).unwrap().head().header.creation_time();

    // Advance by 1 day (86_400 seconds).
    let t1 = net.advance_time(86_400).unwrap();
    assert!(t1 >= t0 + 86_400 * 1_000_000);
    assert_eq!(net.chain(C0).unwrap().head().header.creation_time(), t1);

    // Setting time before head is refused.
    assert!(matches!(
      net.set_time(t0),
      Err(kda_pact_network::NetworkError::TimeBeforeHead { .. })
    ));

    // Setting a future time succeeds.
    let target = t1 + 3_600 * 1_000_000;
    let t2 = net.set_time(target).unwrap();
    assert_eq!(t2, target);

    // Reverting restores the original head time and clock offset.
    net.revert_snapshot(snap).unwrap();
    assert_eq!(net.chain(C0).unwrap().head().header.creation_time(), t0);
    assert!(net.now() < t0 + 60 * 1_000_000);
  }

  #[test]
  fn twenty_chain_revert_after_transfers_on_all_chains_is_fast() {
    let mut net = Network::new(NetworkConfig {
      version: ChainwebVersion::development(),
      genesis: true,
      packages: kda_pact_network::prelude(),
      ..NetworkConfig::development()
    })
    .expect("20-chain network");
    let base = net.take_snapshot().unwrap();
    let sender = ACCOUNTS[0];
    let key: [u8; 32] = decode_base16(sender.secret_key.as_bytes()).unwrap().try_into().unwrap();
    let tx = Tx::exec("(coin.transfer \"sender00\" \"sender01\" 1.0)")
      .sender(sender.name)
      .signed_by(
        sender.public_key,
        key,
        vec![
          cap("coin.GAS", vec![]).unwrap(),
          cap(
            "coin.TRANSFER",
            vec![string("sender00"), string("sender01"), dec("1.0")],
          )
          .unwrap(),
        ],
      );
    let mut best = std::time::Duration::MAX;
    for _ in 0..5 {
      net.send_all(&tx).expect("transfer on all 20 chains");
      let t0 = std::time::Instant::now();
      net.revert_snapshot(base).expect("revert");
      let dt = t0.elapsed();
      if dt < best {
        best = dt;
      }
    }
    eprintln!("20-chain revert (after transfer on all 20 chains): best = {best:?}");
    #[cfg(not(debug_assertions))]
    assert!(
      best < std::time::Duration::from_millis(1),
      "expected < 1ms revert in release, got {best:?}"
    );
  }
}

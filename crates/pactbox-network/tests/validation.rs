//! The Pact service validates the development network's own blocks: each
//! block, run on its parent's state, gives the outputs its payload
//! records, and a block whose outputs were altered is refused. Every
//! header passes Chainweb's consensus validation against its parent and
//! adjacent parents.

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use pactbox_api::{Command, CommandResult, LocalOptions, PactResult};
  use pactbox_chainweb_header::{BlockHash, BlockHeader, Headers, Versions};
  use pactbox_chainweb_pact::{
    BlockEnv, BlockError, BlockLimits, Difference, ExecSettings, Executor, InsertError, LocalCommand, LocalResult,
    Miner, executes, validate_block,
  };
  use pactbox_chainweb_payload::{BlockOutputs, BlockTransactions, PayloadWithOutputs};
  use pactbox_crypto::PactHash;
  use pactbox_network::genesis::ACCOUNTS;
  use pactbox_network::{Block, Chain, ChainGraph, ChainId, ChainwebVersion, Network, NetworkConfig, Tx, cap};
  use pactbox_num::Decimal;
  use pactbox_value::{Field, Object, PactValue};

  fn network() -> Network {
    Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(ChainGraph::petersen()),
      ..NetworkConfig::development()
    })
    .expect("genesis runs")
  }

  fn string(s: &str) -> PactValue {
    PactValue::String(s.into())
  }

  fn succeeded(r: &CommandResult) {
    assert!(matches!(r.result, PactResult::Success(_)), "{:?}", r.result);
  }

  fn payload(block: &Block) -> PayloadWithOutputs {
    PayloadWithOutputs::new(block.transactions.clone(), block.outputs.clone())
  }

  /// Validates block `height` of `chain` against the chain's state as its
  /// parent left it, keeping nothing.
  fn validate(
    chain: &mut Chain,
    version: &ChainwebVersion,
    header: &BlockHeader,
    payload: &PayloadWithOutputs,
  ) -> Result<usize, BlockError> {
    let height = header.height();
    let parent = chain.block(height - 1).expect("parent").header.clone();
    chain
      .as_of(height - 1, |c| {
        let spv = c.spv();
        c.state_mut().set_spv(spv);
        validate_block(c.state_mut(), version, &parent, header, payload, |_| false).map(|e| e.outputs.outputs.len())
      })
      .expect("the parent's state opens")
  }

  /// A network with transfers, a failed command, a module deployment and
  /// a cross-chain transfer redeemed with an SPV proof.
  fn busy_network() -> Network {
    let mut net = network();
    let [from, to, ..] = ACCOUNTS;
    let payer = ACCOUNTS[9];
    let paid = |code: &str| {
      Tx::exec(code)
        .sender(payer.name)
        .signed_by(payer.public_key, payer.secret_bytes(), Vec::new())
    };
    let r = net
      .send(
        ChainId(0),
        &Tx::exec(format!("(coin.transfer \"{}\" \"{}\" 1.5)", from.name, to.name))
          .sender(from.name)
          .signed_by(
            from.public_key,
            from.secret_bytes(),
            vec![
              cap(
                "coin.TRANSFER",
                vec![
                  string(from.name),
                  string(to.name),
                  PactValue::Decimal(Decimal::parse("1.5").expect("decimal")),
                ],
              )
              .expect("qualified"),
              cap("coin.GAS", Vec::new()).expect("qualified"),
            ],
          ),
      )
      .expect("chain 0");
    succeeded(&r);
    let failed = net.send(ChainId(3), &paid("(enforce false \"no\")")).expect("chain 3");
    assert!(matches!(failed.result, PactResult::Failure(_)));
    let deployed = net
      .send(
        ChainId(0),
        &paid(r#"(namespace 'free) (module counter G (defcap G () true) (defschema c n:integer) (deftable cs:{c}) (defun bump () (with-default-read cs "k" {"n": 0} {"n" := n} (write cs "k" {"n": (+ n 1)})))) (create-table cs) (bump)"#),
      )
      .expect("chain 0");
    succeeded(&deployed);
    let step0 = net
      .send(
        ChainId(0),
        &Tx::exec(format!(
          "(coin.transfer-crosschain \"{}\" \"{}\" (read-keyset \"ks\") \"1\" 2.0)",
          from.name, to.name
        ))
        .data(PactValue::Object(Arc::new(Object::from_fields([(
          Field("ks".into()),
          PactValue::List(Arc::new([string(to.public_key)])),
        )]))))
        .sender(from.name)
        .signed_by(
          from.public_key,
          from.secret_bytes(),
          vec![
            cap(
              "coin.TRANSFER_XCHAIN",
              vec![
                string(from.name),
                string(to.name),
                PactValue::Decimal(Decimal::parse("2.0").expect("decimal")),
                string("1"),
              ],
            )
            .expect("qualified"),
            cap("coin.GAS", Vec::new()).expect("qualified"),
          ],
        ),
      )
      .expect("chain 0");
    succeeded(&step0);
    let key = step0.req_key.hash().expect("a request key");
    let proof = net.mine_spv_proof(ChainId(0), &key, ChainId(1)).expect("provable");
    let id = step0.continuation.as_ref().expect("a defpact").id.clone();
    let step1 = net
      .send(
        ChainId(1),
        &Tx::cont(id, 1).proof(proof.to_base64()).sender(to.name).signed_by(
          to.public_key,
          to.secret_bytes(),
          Vec::new(),
        ),
      )
      .expect("chain 1");
    succeeded(&step1);
    net
  }

  #[test]
  fn every_block_of_the_development_network_validates() {
    let mut net = busy_network();
    let version = net.version().clone();
    let mut transactions = 0;
    for c in 0..10 {
      let chain = net.chain_mut(ChainId(c)).expect("chain");
      for height in 1..=chain.height() {
        let block = chain.block(height).expect("block").clone();
        let n = validate(chain, &version, &block.header, &payload(&block))
          .unwrap_or_else(|e| panic!("chain {c} block {height}: {e}"));
        assert_eq!(n, block.outputs.outputs.len());
        transactions += n;
      }
    }
    assert_eq!(transactions, 5);
  }

  #[test]
  fn altered_outputs_are_refused() {
    let mut net = busy_network();
    let version = net.version().clone();
    let chain = net.chain_mut(ChainId(0)).expect("chain 0");
    let block = chain.block(1).expect("the transfer's block").clone();
    let mut tampered = payload(&block);
    tampered.outputs.outputs[0] = bump_last_digit(&tampered.outputs.outputs[0]);
    let tampered = PayloadWithOutputs::new(tampered.transactions, tampered.outputs);

    let refused = validate(chain, &version, &block.header, &tampered);
    assert!(
      matches!(refused, Err(BlockError::PayloadMismatch { .. })),
      "{refused:?}"
    );

    let mut fields = block.header.fields().clone();
    fields.payload_hash = tampered.payload.hash;
    let header = BlockHeader::new(fields);
    match validate(chain, &version, &header, &tampered) {
      Err(BlockError::OutputsMismatch {
        expected,
        actual,
        first,
      }) => {
        assert_eq!(expected, tampered.payload.outputs_hash);
        assert_eq!(actual, block.payload.outputs_hash);
        assert_eq!(first, Some(Difference::Output(0)));
      },
      other => panic!("{other:?}"),
    }
  }

  #[test]
  fn blocks_before_the_pact5_fork_are_not_executed() {
    let mainnet = ChainwebVersion::mainnet01();
    assert!(!executes(&mainnet, ChainId(0), 5_555_697));
    assert!(executes(&mainnet, ChainId(0), 5_555_698));
    assert!(executes(&ChainwebVersion::development(), ChainId(0), 1));

    let mut net = network();
    let block = net
      .chain(ChainId(0))
      .expect("chain 0")
      .block(0)
      .expect("genesis")
      .clone();
    net.mine().expect("mined");
    let child = net
      .chain(ChainId(0))
      .expect("chain 0")
      .block(1)
      .expect("block 1")
      .clone();
    let chain = net.chain_mut(ChainId(0)).expect("chain 0");
    let refused = chain
      .as_of(0, |c| {
        validate_block(
          c.state_mut(),
          &mainnet,
          &block.header,
          &child.header,
          &payload(&child),
          |_| false,
        )
      })
      .expect("the genesis state opens");
    assert!(matches!(refused, Err(BlockError::PreFork { height: 1 })), "{refused:?}");
  }

  /// A block gas limit lowers each command's gas limit to what the block
  /// has left, so a block built without one runs differently under it; a
  /// command that then fails with a limit above what was left is refused.
  #[test]
  fn the_block_gas_limit_lowers_and_bounds_command_gas() {
    let mut net = busy_network();
    let version = net.version().clone();
    let capped = |limit| ChainwebVersion {
      max_block_gas_limit: pactbox_chainweb_version::Rule::always(Some(limit)),
      ..version.clone()
    };
    let chain = net.chain_mut(ChainId(0)).expect("chain 0");
    let block = chain.block(1).expect("the transfer's block").clone();
    let full = validate(chain, &capped(1_000_000), &block.header, &payload(&block));
    assert!(full.is_ok(), "{full:?}");
    let lowered = validate(chain, &capped(1_000), &block.header, &payload(&block));
    assert!(
      matches!(lowered, Err(BlockError::OutputsMismatch { .. })),
      "{lowered:?}"
    );
    let starved = validate(chain, &capped(100), &block.header, &payload(&block));
    assert!(
      matches!(starved, Err(BlockError::BlockGasLimitExceeded { index: 0, .. })),
      "{starved:?}"
    );
  }

  /// The network's sealed headers, as a node that validated them holds
  /// them.
  struct Sealed<'a>(&'a Network);

  impl Headers for Sealed<'_> {
    fn header(&self, chain: ChainId, hash: &BlockHash) -> Option<&BlockHeader> {
      self.0.chain(chain)?.block_by_hash(hash).map(|b| &b.header)
    }

    fn genesis(&self, _code: u32, chain: ChainId) -> Option<&BlockHeader> {
      self.0.chain(chain)?.block(0).map(|b| &b.header)
    }
  }

  /// Mines past the development network's second difficulty epoch (its
  /// first window adjusts every 12 blocks, then every 120) and validates
  /// every header as a node receiving it would.
  fn every_header_validates(graph: ChainGraph) {
    let mut net = Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(graph),
      ..NetworkConfig::development()
    })
    .expect("genesis runs");
    for _ in 0..250 {
      net.mine().expect("mined");
    }
    let versions = Versions::new(vec![net.version().clone()]);
    let now = net
      .chains()
      .iter()
      .map(|c| c.head().header.creation_time())
      .max()
      .expect("a chain");
    let sealed = Sealed(&net);
    for chain in net.chains() {
      assert_eq!(chain.height(), 250);
      let mut epochs = Vec::new();
      for block in chain.blocks() {
        let header = &block.header;
        pactbox_chainweb_header::validate(&versions, now, &sealed, header, header.hash())
          .unwrap_or_else(|e| panic!("chain {} block {}: {e}", chain.id(), header.height()));
        epochs.push(header.epoch_start());
      }
      epochs.dedup();
      assert_eq!(epochs.len(), 13, "chain {}: {epochs:?}", chain.id());
    }
  }

  #[test]
  fn every_header_of_three_chains_validates() {
    every_header_validates(ChainGraph::triangle());
  }

  #[test]
  fn every_header_of_twenty_chains_validates() {
    every_header_validates(ChainGraph::twenty());
  }

  fn validate_synthetic_block(
    chain: &mut Chain,
    version: &ChainwebVersion,
    parent: &BlockHeader,
    template: &Block,
    txs: Vec<Vec<u8>>,
    in_block: &dyn Fn(&PactHash) -> bool,
  ) -> Result<pactbox_chainweb_pact::Executed, BlockError> {
    let block_txs = BlockTransactions {
      transactions: txs,
      miner_data: template.transactions.miner_data.clone(),
    };
    let outputs = BlockOutputs {
      coinbase: template.outputs.coinbase.clone(),
      outputs: vec![template.outputs.outputs[0].clone(); block_txs.transactions.len()],
    };
    let pl = PayloadWithOutputs::new(block_txs, outputs);
    let mut fields = template.header.fields().clone();
    fields.payload_hash = pl.payload.hash;
    let header = BlockHeader::new(fields);
    chain
      .as_of(0, |c| {
        let spv = c.spv();
        c.state_mut().set_spv(spv);
        validate_block(c.state_mut(), version, parent, &header, &pl, in_block)
      })
      .expect("genesis opens")
  }

  #[test]
  fn duplicate_and_malformed_transactions_in_blocks_are_refused() {
    let mut net = network();
    let version = net.version().clone();
    let payer = ACCOUNTS[9];
    let tx = Tx::exec("(+ 1 2)")
      .sender(payer.name)
      .signed_by(payer.public_key, payer.secret_bytes(), Vec::new());
    let result = net.send(ChainId(0), &tx).expect("chain 0");
    succeeded(&result);
    let req_key = result.req_key.hash().expect("a hash");

    let chain = net.chain_mut(ChainId(0)).expect("chain 0");
    let block = chain.block(1).expect("block 1").clone();
    let parent = chain.block(0).expect("genesis").header.clone();

    let dup_prior = validate_synthetic_block(
      chain,
      &version,
      &parent,
      &block,
      block.transactions.transactions.clone(),
      &|k| *k == req_key,
    );
    assert!(
      matches!(
        dup_prior,
        Err(BlockError::InvalidTransaction {
          index: 0,
          error: InsertError::Duplicate,
        })
      ),
      "{dup_prior:?}"
    );

    let unsigned_cmd: Command = {
      let mut c = Command::from_json(String::from_utf8(block.transactions.transactions[0].clone()).expect("utf8"))
        .expect("command");
      c.sigs.clear();
      c
    };
    let unsigned = validate_synthetic_block(
      chain,
      &version,
      &parent,
      &block,
      vec![unsigned_cmd.to_json().into_bytes()],
      &|_| false,
    );
    assert!(
      matches!(
        unsigned,
        Err(BlockError::InvalidTransaction {
          index: 0,
          error: InsertError::InvalidSigs(_),
        })
      ),
      "{unsigned:?}"
    );

    let bad_hash_cmd: Command = {
      let mut c = Command::from_json(String::from_utf8(block.transactions.transactions[0].clone()).expect("utf8"))
        .expect("command");
      c.hash = PactHash::of(b"forged");
      c
    };
    let bad_hash = validate_synthetic_block(
      chain,
      &version,
      &parent,
      &block,
      vec![bad_hash_cmd.to_json().into_bytes()],
      &|_| false,
    );
    assert!(
      matches!(
        bad_hash,
        Err(BlockError::InvalidTransaction {
          index: 0,
          error: InsertError::InvalidHash,
        })
      ),
      "{bad_hash:?}"
    );
  }

  /// chainweb-node 3.2.1 checks every transaction of a block it receives
  /// against the chain before the block (`execExistingBlock`:
  /// `checkUnique` reads the transaction index below the block's height),
  /// then folds `applyPactCmd` over all of them, so a block that repeats a
  /// command is valid and runs it twice, the second time on what the
  /// first left. Its outputs are therefore the single run's output, then
  /// the output of running the command again, which is what building a
  /// block from the two commands in order gives.
  #[test]
  fn a_block_repeating_a_command_is_valid_and_runs_it_twice() {
    let mut net = network();
    let version = net.version().clone();
    let payer = ACCOUNTS[9];
    let paid = |code: &str| {
      Tx::exec(code)
        .sender(payer.name)
        .signed_by(payer.public_key, payer.secret_bytes(), Vec::new())
    };
    succeeded(
      &net
        .send(
          ChainId(0),
          &paid(r#"(namespace 'free) (module tally G (defcap G () true) (defschema c n:integer) (deftable cs:{c}) (defun bump () (with-default-read cs "k" {"n": 0} {"n" := n} (write cs "k" {"n": (+ n 1)}) (+ n 1)))) (create-table cs)"#),
        )
        .expect("chain 0"),
    );
    let once = net
      .send(ChainId(0), &paid("(free.tally.bump)").nonce("repeated"))
      .expect("chain 0");
    assert!(matches!(once.result, PactResult::Success(PactValue::Integer(ref n)) if n.to_string() == "1"));

    let chain = net.chain_mut(ChainId(0)).expect("chain 0");
    let single = chain.block(2).expect("the bump's block").clone();
    let parent = chain.block(1).expect("the deployment's block").header.clone();
    let command = Command::from_json(String::from_utf8(single.transactions.transactions[0].clone()).expect("utf8"))
      .expect("command");
    let miner = Miner::from_json(&single.transactions.miner_data).expect("miner");

    let built = chain
      .as_of(1, |c| {
        let spv = c.spv();
        c.state_mut().set_spv(spv);
        let block = BlockEnv {
          version: &version,
          chain: ChainId(0),
          parent: &parent,
        };
        Executor::new().new_block(
          c.state_mut(),
          &block,
          &miner,
          BlockLimits::chainweb(u64::from(u32::MAX)),
          &[command.clone(), command.clone()],
          |_| Vec::new(),
        )
      })
      .expect("the parent's state opens")
      .expect("built");
    let repeated = built.payload;
    assert_eq!(repeated.outputs.coinbase, single.outputs.coinbase);
    assert_eq!(repeated.outputs.outputs.len(), 2);
    assert_eq!(repeated.outputs.outputs[0], single.outputs.outputs[0]);
    let second = CommandResult::from_json(&repeated.outputs.outputs[1]).expect("an output");
    assert_eq!(second.req_key, once.req_key);
    assert!(matches!(second.result, PactResult::Success(PactValue::Integer(ref n)) if n.to_string() == "2"));

    let mut fields = single.header.fields().clone();
    fields.payload_hash = repeated.payload.hash;
    let header = BlockHeader::new(fields);
    let executed = chain
      .as_of(1, |c| {
        let spv = c.spv();
        c.state_mut().set_spv(spv);
        validate_block(c.state_mut(), &version, &parent, &header, &repeated, |_| false)
      })
      .expect("the parent's state opens")
      .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(executed.outputs, repeated.outputs);
    assert_eq!(
      pactbox_chainweb_payload::PayloadHash(executed.outputs.tree().root()),
      repeated.payload.outputs_hash
    );
  }

  #[test]
  fn wrong_chain_ttl_and_parse_errors_in_blocks_are_refused() {
    let mut net = network();
    let version = net.version().clone();
    let payer = ACCOUNTS[9];
    let tx = Tx::exec("(+ 1 2)")
      .sender(payer.name)
      .signed_by(payer.public_key, payer.secret_bytes(), Vec::new());
    succeeded(&net.send(ChainId(0), &tx).expect("chain 0"));

    let chain = net.chain_mut(ChainId(0)).expect("chain 0");
    let block = chain.block(1).expect("block 1").clone();
    let parent = chain.block(0).expect("genesis").header.clone();
    let parent_sec = parent.creation_time() / 1_000_000;

    let build = |chain_id, creation, ttl: Option<i64>, code: &str, nonce: &str| {
      let mut t = Tx::exec(code)
        .sender(payer.name)
        .signed_by(payer.public_key, payer.secret_bytes(), Vec::new());
      if let Some(secs) = ttl {
        t = t.ttl(secs);
      }
      let pl = t.payload(&version.name, chain_id, creation, nonce);
      t.command(&pl).to_json().into_bytes()
    };

    let wrong_chain = validate_synthetic_block(
      chain,
      &version,
      &parent,
      &block,
      vec![build(ChainId(1), parent_sec, None, "(+ 1 2)", "wrong-chain")],
      &|_| false,
    );
    assert!(
      matches!(
        wrong_chain,
        Err(BlockError::InvalidTransaction {
          index: 0,
          error: InsertError::WrongChain(..),
        })
      ),
      "{wrong_chain:?}"
    );

    let expired = validate_synthetic_block(
      chain,
      &version,
      &parent,
      &block,
      vec![build(ChainId(0), parent_sec - 100, Some(1), "(+ 1 2)", "expired")],
      &|_| false,
    );
    assert!(
      matches!(
        expired,
        Err(BlockError::InvalidTransaction {
          index: 0,
          error: InsertError::TtlExpired,
        })
      ),
      "{expired:?}"
    );

    let future = validate_synthetic_block(
      chain,
      &version,
      &parent,
      &block,
      vec![build(
        ChainId(0),
        block.header.creation_time() / 1_000_000 + 3_600,
        None,
        "(+ 1 2)",
        "future",
      )],
      &|_| false,
    );
    assert!(
      matches!(
        future,
        Err(BlockError::InvalidTransaction {
          index: 0,
          error: InsertError::TimeInFuture,
        })
      ),
      "{future:?}"
    );

    let unparseable = validate_synthetic_block(
      chain,
      &version,
      &parent,
      &block,
      vec![build(ChainId(0), parent_sec, None, "(+ 1", "unparseable")],
      &|_| false,
    );
    assert!(
      matches!(
        unparseable,
        Err(BlockError::InvalidTransaction {
          index: 0,
          error: InsertError::PactParseError(_),
        })
      ),
      "{unparseable:?}"
    );
  }

  #[test]
  fn local_allows_direct_table_reads_and_omits_metadata_on_gas_purchase_failure() {
    let mut net = network();
    net.mine().expect("mined");
    let version = net.version().clone();
    let from = ACCOUNTS[0];

    let read_tx = Tx::exec(format!("(read coin.coin-table \"{}\")", from.name)).sender(from.name);
    let read_cmd = net.command(ChainId(0), &read_tx).expect("command");

    let broke_tx = Tx::exec("(+ 1 2)").sender("no-such-sender");
    let broke_cmd = net.command(ChainId(0), &broke_tx).expect("command");

    let chain = net.chain_mut(ChainId(0)).expect("chain 0");
    let head = chain.head().header.clone();
    let block = BlockEnv {
      version: &version,
      chain: ChainId(0),
      parent: &head,
    };
    let settings = ExecSettings::chainweb();
    let miner = Miner::none();
    let gas_limit = 150_000;

    // Non-preflight /local sets AllowReadInLocal, so direct table reads succeed.
    let legacy_opts = LocalOptions {
      preflight: false,
      skip_signatures: true,
      rewind_depth: 0,
    };
    let parsed_read = LocalCommand::check(&read_cmd, legacy_opts, pactbox_api::SigSchemes::Pact5).expect("valid");
    let legacy = chain
      .as_of(head.height(), |c| {
        let spv = c.spv();
        c.state_mut().set_spv(spv);
        parsed_read.run(c.state_mut(), &block, &settings, &miner, gas_limit)
      })
      .expect("state opens");
    match legacy {
      LocalResult::Legacy(r) => assert!(matches!(r.result, PactResult::Success(_)), "{:?}", r.result),
      other => panic!("expected legacy result, got {other:?}"),
    }

    // Preflight /local runs through apply_command (no AllowReadInLocal), so direct table read fails.
    let preflight_opts = LocalOptions {
      preflight: true,
      skip_signatures: true,
      rewind_depth: 0,
    };
    let parsed_read_pre =
      LocalCommand::check(&read_cmd, preflight_opts, pactbox_api::SigSchemes::Pact5).expect("valid");
    let preflight_read = chain
      .as_of(head.height(), |c| {
        let spv = c.spv();
        c.state_mut().set_spv(spv);
        parsed_read_pre.run(c.state_mut(), &block, &settings, &miner, gas_limit)
      })
      .expect("state opens");
    match preflight_read {
      LocalResult::Preflight(r) => assert!(matches!(r.result, PactResult::Failure(_)), "{:?}", r.result),
      other => panic!("expected preflight result, got {other:?}"),
    }

    // Preflight gas purchase failure leaves meta_data = None (matching Haskell PactService.hs).
    let parsed_broke = LocalCommand::check(&broke_cmd, preflight_opts, pactbox_api::SigSchemes::Pact5).expect("valid");
    let preflight_broke = chain
      .as_of(head.height(), |c| {
        let spv = c.spv();
        c.state_mut().set_spv(spv);
        parsed_broke.run(c.state_mut(), &block, &settings, &miner, gas_limit)
      })
      .expect("state opens");
    match preflight_broke {
      LocalResult::Preflight(r) => {
        assert!(matches!(r.result, PactResult::Failure(_)), "{:?}", r.result);
        assert!(r.meta_data.is_none(), "expected meta_data None, got {:?}", r.meta_data);
      },
      other => panic!("expected preflight result, got {other:?}"),
    }
  }

  /// `bytes` with its last digit changed, still JSON.
  fn bump_last_digit(bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    if let Some(d) = out.iter_mut().rev().find(|b| b.is_ascii_digit()) {
      *d = if *d == b'9' { b'8' } else { *d + 1 };
    }
    out
  }
}

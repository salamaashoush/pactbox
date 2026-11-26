//! The Pact service validates the development network's own blocks: each
//! block, run on its parent's state, gives the outputs its payload
//! records, and a block whose outputs were altered is refused. Every
//! header passes Chainweb's consensus validation against its parent and
//! adjacent parents.

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use kda_chainweb_header::{BlockHash, BlockHeader, Headers, Versions};
  use kda_chainweb_pact::{BlockError, Difference, executes, validate_block};
  use kda_chainweb_payload::PayloadWithOutputs;
  use kda_pact_api::{CommandResult, PactResult};
  use kda_pact_network::genesis::ACCOUNTS;
  use kda_pact_network::{Block, Chain, ChainGraph, ChainId, ChainwebVersion, Network, NetworkConfig, Tx, cap};
  use kda_pact_num::Decimal;
  use kda_pact_value::{Field, Object, PactValue};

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
        validate_block(c.state_mut(), version, &parent, header, payload).map(|e| e.outputs.outputs.len())
      })
      .expect("the parent's state opens")
  }

  /// A network with transfers, a failed command, a module deployment and
  /// a cross-chain transfer redeemed with an SPV proof.
  fn busy_network() -> Network {
    let mut net = network();
    let [from, to, ..] = ACCOUNTS;
    let payer = ACCOUNTS[9];
    let paid = |code: &str| Tx::exec(code).sender(payer.name).signer(payer.public_key, Vec::new());
    let r = net
      .send(
        ChainId(0),
        &Tx::exec(format!("(coin.transfer \"{}\" \"{}\" 1.5)", from.name, to.name))
          .sender(from.name)
          .signer(
            from.public_key,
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
        .signer(
          from.public_key,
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
        &Tx::cont(id, 1)
          .proof(proof.to_base64())
          .sender(to.name)
          .signer(to.public_key, Vec::new()),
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
        validate_block(c.state_mut(), &mainnet, &block.header, &child.header, &payload(&child))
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
      max_block_gas_limit: kda_chainweb_version::Rule::always(Some(limit)),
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
        kda_chainweb_header::validate(&versions, now, &sealed, header, header.hash())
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

  /// `bytes` with its last digit changed, still JSON.
  fn bump_last_digit(bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    if let Some(d) = out.iter_mut().rev().find(|b| b.is_ascii_digit()) {
      *d = if *d == b'9' { b'8' } else { *d + 1 };
    }
    out
  }
}

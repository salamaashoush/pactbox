//! Recent mainnet blocks (`fixtures/mainnet01-recent.json`, recorded from a
//! kda-community bootstrap node; `README.md` has the provenance), checked
//! without the network: every header and payload decodes and hashes as
//! recorded, each chain's blocks chain, the Pact 5-era rules the version
//! gives these heights hold, each coinbase is the one our coinbase writes
//! (reward, request key, encoding) given the state-dependent parts
//! recorded with it, and transaction ids run on from block to block.
//!
//! Running the blocks needs their parent's Pact state; see the README.

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::convert::Infallible;

  use pactbox_api::{Command, CommandResult, PactEvent, PactResult, Payload, RequestKey};
  use pactbox_chainweb_header::BlockHeader;
  use pactbox_chainweb_pact::{BlockEnv, Miner, block_reward, executes};
  use pactbox_chainweb_payload::PayloadWithOutputs;
  use pactbox_chainweb_sync::{BlockSource, BlockStream, SourcedBlock};
  use pactbox_chainweb_version::{ChainId, ChainwebVersion, Fork, InitialGasModel};
  use pactbox_crypto::{PactHash, decode_base64url};
  use pactbox_value::json::Json;
  use pactbox_value::{ModuleName, PactValue};

  fn recorded() -> BTreeMap<ChainId, Vec<SourcedBlock>> {
    let json = Json::parse(include_str!("../fixtures/mainnet01-recent.json")).expect("JSON");
    assert_eq!(json.get("version").and_then(Json::as_str), Some("mainnet01"));
    let Some(Json::Object(chains)) = json.get("chains") else {
      panic!("no chains")
    };
    chains
      .iter()
      .map(|(chain, blocks)| {
        let blocks = blocks
          .as_array()
          .expect("blocks")
          .iter()
          .map(|b| {
            let bytes =
              decode_base64url(b.get("header").and_then(Json::as_str).expect("header").as_bytes()).expect("base64url");
            let (header, carried) = BlockHeader::decode(&bytes).expect("a header");
            assert_eq!(header.hash(), carried);
            let payload = PayloadWithOutputs::from_json(b.get("payload").expect("payload")).expect("its own hashes");
            (header, payload)
          })
          .collect();
        (ChainId(chain.parse().expect("a chain")), blocks)
      })
      .collect()
  }

  struct Fixture(Vec<SourcedBlock>);

  impl BlockSource for Fixture {
    type Error = Infallible;

    fn blocks(&mut self, chain: ChainId, after: u64, limit: usize) -> Result<Vec<SourcedBlock>, Infallible> {
      Ok(
        self
          .0
          .iter()
          .filter(|(h, _)| h.chain() == chain && h.height() > after)
          .take(limit)
          .cloned()
          .collect(),
      )
    }
  }

  fn result(bytes: &[u8]) -> CommandResult {
    CommandResult::from_json(bytes).expect("a command result")
  }

  #[test]
  fn recent_mainnet_blocks_chain_on_every_chain() {
    let blocks = recorded();
    let v = ChainwebVersion::mainnet01();
    assert_eq!(blocks.len(), 20);
    for (chain, blocks) in &blocks {
      let (first, rest) = blocks.split_first().expect("blocks");
      assert_eq!(first.0.chain(), *chain);
      assert_eq!(first.0.fields().version, v.code);
      assert_eq!(first.0.fields().adjacents.len(), 3);
      let mut source = Fixture(blocks.clone());
      let streamed: Vec<SourcedBlock> = BlockStream::new(&mut source, first.0.clone(), 2)
        .collect::<Result<_, _>>()
        .unwrap_or_else(|e| panic!("chain {chain}: {e}"));
      assert_eq!(&streamed, rest);
      for (header, _) in rest {
        let adjacent: Vec<ChainId> = header.fields().adjacents.iter().map(|(c, _)| *c).collect();
        assert_eq!(adjacent, v.graph_at(header.height()).adjacent(*chain), "chain {chain}");
      }
    }
  }

  #[test]
  fn todays_rules_hold_at_these_heights() {
    let v = ChainwebVersion::mainnet01();
    for (chain, blocks) in recorded() {
      for pair in blocks.windows(2) {
        let (parent, header) = (&pair[0].0, &pair[1].0);
        let block = BlockEnv {
          version: &v,
          chain,
          parent,
        };
        assert_eq!(block.fork_number(), 1, "the network voted in fork 1");
        assert!(executes(&v, chain, header.height()));
        assert_eq!(block.initial_gas_model(), InitialGasModel::Post32);
        assert_eq!(block.verifier_plugins(), &["hyperlane_v3_message"]);
        for fork in [Fork::Chainweb230Pact, Fork::Chainweb231Pact, Fork::Chainweb32] {
          assert!(block.active(fork), "{}", fork.name());
        }
        assert_eq!(*v.max_block_gas_limit.at(header.height(), 1), Some(180_000));
        assert_eq!(*v.spv_proof_root_valid_window.at(parent.height(), 1), Some(525_600));
      }
    }
  }

  /// The coinbase output our coinbase writes, given what depends on the
  /// parent's state (the transaction id, the log hash and coin's module
  /// hash), is the recorded one byte for byte: the reward from the table,
  /// the miner from the payload, the request key from the parent's hash.
  #[test]
  fn each_coinbase_is_the_one_we_write() {
    let v = ChainwebVersion::mainnet01();
    for (chain, blocks) in recorded() {
      for pair in blocks.windows(2) {
        let (parent, (header, payload)) = (&pair[0].0, &pair[1]);
        let recorded = result(&payload.outputs.coinbase);
        let miner = Miner::from_json(&payload.transactions.miner_data).expect("a miner");
        let reward = block_reward(header.height(), v.graph_at(header.height()).order());
        let event = recorded.events.first().expect("a transfer");
        let ours = CommandResult {
          req_key: RequestKey::from_bytes(parent.hash().to_string().as_bytes()),
          tx_id: recorded.tx_id,
          result: PactResult::Success(PactValue::String("Write succeeded".into())),
          gas: 0,
          logs: recorded.logs,
          continuation: None,
          meta_data: None,
          events: vec![PactEvent {
            name: "TRANSFER".to_owned(),
            params: vec![
              PactValue::String("".into()),
              PactValue::String(miner.account.as_str().into()),
              PactValue::Decimal(reward.clone()),
            ],
            module: ModuleName::new("coin", None),
            module_hash: event.module_hash.clone(),
          }],
        };
        assert_eq!(
          String::from_utf8_lossy(&payload.outputs.coinbase),
          ours.to_json(),
          "chain {chain} block {}",
          header.height()
        );
      }
    }
  }

  /// A block's coinbase takes the transaction id its parent ended at. The
  /// parent's coinbase committed one transaction and each of its commands
  /// two or three: buying gas, the payload unless it failed (its
  /// transaction is rolled back), and redeeming gas. That is how
  /// `applyCmd` here commits, so the ids carry the one piece of the
  /// parent's state these blocks show.
  #[test]
  fn transaction_ids_run_on_from_block_to_block() {
    for (chain, blocks) in recorded() {
      for pair in blocks.windows(2) {
        let parent = &pair[0].1;
        let coinbase = result(&parent.outputs.coinbase).tx_id.expect("the coinbase commits");
        let ended = parent.outputs.outputs.iter().fold(coinbase + 1, |id, o| {
          let r = result(o);
          match r.result {
            PactResult::Success(_) => {
              assert_eq!(r.tx_id, Some(id + 1), "chain {chain}");
              id + 3
            },
            PactResult::Failure(_) => {
              assert_eq!(r.tx_id, None);
              id + 2
            },
          }
        });
        let next = result(&pair[1].1.outputs.coinbase).tx_id.expect("the coinbase commits");
        assert_eq!(next, ended, "chain {chain} block {}", pair[1].0.height());
      }
    }
  }

  #[test]
  fn every_transaction_reads_as_a_mainnet_command() {
    let mut seen = 0;
    for (chain, blocks) in recorded() {
      for (header, payload) in &blocks {
        for (tx, out) in payload.transactions.transactions.iter().zip(&payload.outputs.outputs) {
          let command = Command::from_json(tx).expect("a command");
          assert_eq!(PactHash::of(command.cmd.as_bytes()), command.hash);
          let p = Payload::from_json(&command.cmd).expect("a payload");
          assert_eq!(p.meta.chain_id, chain.to_string(), "block {}", header.height());
          assert_eq!(p.network_id.as_deref(), Some("mainnet01"));
          let out = result(out);
          assert_eq!(out.req_key.hash(), Some(command.hash));
          assert!(out.gas <= p.meta.gas_limit);
          seen += 1;
        }
      }
    }
    assert!(seen > 0, "the fixture has transactions");
  }
}

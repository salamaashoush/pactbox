//! Replay through the block-source interface: the development network's
//! blocks, delivered a page at a time by an in-memory source, stream as a
//! checked chain, and each validates on its parent's state.

#[cfg(test)]
mod tests {
  use std::convert::Infallible;

  use pactbox_chainweb_pact::validate_block;
  use pactbox_chainweb_payload::PayloadWithOutputs;
  use pactbox_chainweb_sync::{BlockSource, BlockStream, SourcedBlock, StreamError};
  use pactbox_chainweb_version::{ChainGraph, ChainId, ChainwebVersion};
  use pactbox_network::genesis::ACCOUNTS;
  use pactbox_network::{Network, NetworkConfig, Tx};

  /// A chain's blocks as a list.
  struct Recorded(Vec<SourcedBlock>);

  impl BlockSource for Recorded {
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

  fn network() -> Network {
    let mut net = Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(ChainGraph::pair()),
      ..NetworkConfig::development()
    })
    .expect("genesis runs");
    let payer = ACCOUNTS[9];
    for i in 0..5 {
      let tx =
        Tx::exec(format!("(+ {i} 1)"))
          .sender(payer.name)
          .signed_by(payer.public_key, payer.secret_bytes(), Vec::new());
      net.send(ChainId(0), &tx).expect("chain 0");
    }
    net
  }

  fn recorded(net: &Network, chain: ChainId) -> Vec<SourcedBlock> {
    net
      .chain(chain)
      .expect("chain")
      .blocks()
      .iter()
      .skip(1)
      .map(|b| {
        (
          b.header.clone(),
          PayloadWithOutputs::new(b.transactions.clone(), b.outputs.clone()),
        )
      })
      .collect()
  }

  #[test]
  fn a_streamed_chain_replays_block_by_block() {
    let mut net = network();
    let version = net.version().clone();
    let mut source = Recorded(recorded(&net, ChainId(0)));
    let genesis = net
      .chain(ChainId(0))
      .expect("chain 0")
      .block(0)
      .expect("genesis")
      .header
      .clone();
    let chain = net.chain_mut(ChainId(0)).expect("chain 0");
    let mut parent = genesis.clone();
    let mut replayed = 0;
    for block in BlockStream::new(&mut source, genesis, 2) {
      let (header, payload) = block.expect("a chain of blocks");
      let executed = chain
        .as_of(parent.height(), |c| {
          let spv = c.spv();
          c.state_mut().set_spv(spv);
          validate_block(c.state_mut(), &version, &parent, &header, &payload, |_| false)
        })
        .expect("the parent's state opens")
        .unwrap_or_else(|e| panic!("block {}: {e}", header.height()));
      replayed += executed.outputs.outputs.len();
      parent = header;
    }
    assert_eq!(parent.height(), 5);
    assert_eq!(replayed, 5);
  }

  #[test]
  fn a_gap_stops_the_stream() {
    let net = network();
    let mut blocks = recorded(&net, ChainId(0));
    blocks.remove(1);
    let genesis = net
      .chain(ChainId(0))
      .expect("chain 0")
      .block(0)
      .expect("genesis")
      .header
      .clone();
    let mut source = Recorded(blocks);
    let mut stream = BlockStream::new(&mut source, genesis, 10);
    assert!(stream.next().is_some_and(|b| b.is_ok()));
    match stream.next() {
      Some(Err(StreamError::NotAChild { height: 3, .. })) => {},
      other => panic!("{other:?}"),
    }
  }
}

//! The network as a backend of Chainweb's service API. Mining a block per
//! command ([`Mining::PerCommand`]) is mining on demand: a round for each
//! `/send` batch, after an empty one if the heads are older than the block
//! delay, and whatever rounds a `/spv` proof's target chain still needs.

use std::ops::{Bound, RangeBounds};

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_chainweb_pact::{LocalOptions, LocalResult};
use kda_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use kda_chainweb_rest::{Backend, Internal, Refused, SpvFailure};
use kda_chainweb_spv::OutputProof;
use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_api::{Command, CommandResult};
use kda_pact_crypto::PactHash;

use crate::network::{Mining, Network, NetworkError};

/// How long a block may be old before a command arrives on demand: the
/// development network's block delay, so a command created now is never
/// too far in the future of its block's parent.
const STALE_HEAD: i64 = 30_000_000;

impl Backend for Network {
  fn version(&self) -> &ChainwebVersion {
    Network::version(self)
  }

  fn heads(&self) -> Result<Vec<BlockHeader>, Internal> {
    Ok(self.chains().iter().map(|c| c.head().header.clone()).collect())
  }

  fn on_branch(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, Internal> {
    Ok(
      self
        .chain(chain)
        .and_then(|c| c.block(height))
        .map(|b| b.header.clone()),
    )
  }

  fn header(&self, chain: ChainId, hash: &BlockHash) -> Result<Option<BlockHeader>, Internal> {
    Ok(
      self
        .chain(chain)
        .and_then(|c| c.block_by_hash(hash))
        .map(|b| b.header.clone()),
    )
  }

  fn headers_from(
    &self,
    chain: ChainId,
    from: Bound<(u64, BlockHash)>,
    max: Option<u64>,
    limit: usize,
  ) -> Result<Vec<BlockHeader>, Internal> {
    let Some(chain) = self.chain(chain) else {
      return Ok(Vec::new());
    };
    Ok(
      chain
        .blocks()
        .iter()
        .map(|b| &b.header)
        .filter(|h| (from, Bound::Unbounded).contains(&(h.height(), h.hash())))
        .take_while(|h| max.is_none_or(|m| h.height() <= m))
        .take(limit)
        .cloned()
        .collect(),
    )
  }

  fn payload(&self, chain: ChainId, hash: &PayloadHash) -> Result<Option<PayloadWithOutputs>, Internal> {
    Ok(
      self
        .chain(chain)
        .and_then(|c| c.blocks().iter().find(|b| b.payload.hash == *hash))
        .map(|b| PayloadWithOutputs {
          transactions: b.transactions.clone(),
          outputs: b.outputs.clone(),
          payload: b.payload,
        }),
    )
  }

  fn send(&mut self, chain: ChainId, commands: &[Command]) -> Result<Vec<PactHash>, Refused> {
    if self.mining() == Mining::PerCommand {
      self.refresh(STALE_HEAD).map_err(|e| Internal(e.to_string()))?;
    }
    self
      .submit_batch(chain, commands)
      .map_err(|e| Refused::Bad(e.to_string()))
  }

  fn local(&mut self, chain: ChainId, command: &Command, options: LocalOptions) -> Result<LocalResult, Refused> {
    Network::local(self, chain, command, options).map_err(|e| Refused::Bad(e.to_string()))
  }

  fn poll(&self, chain: ChainId, key: &PactHash, depth: u64) -> Result<Option<CommandResult>, Internal> {
    Ok(self.poll_confirmed(chain, key, depth))
  }

  fn locate(&self, chain: ChainId, key: &PactHash) -> Result<Option<BlockHeader>, Internal> {
    Ok(self.chain(chain).and_then(|c| {
      let (height, _) = c.locate(key)?;
      Some(c.block(height)?.header.clone())
    }))
  }

  fn spv(&mut self, chain: ChainId, key: &PactHash, target: ChainId) -> Result<OutputProof, SpvFailure> {
    if self.mining() != Mining::PerCommand {
      return self.spv_proof(chain, key, target).map_err(SpvFailure::Proof);
    }
    self.mine_spv_proof(chain, key, target).map_err(|e| match e {
      NetworkError::Proof(e) => SpvFailure::Proof(e),
      e => SpvFailure::Internal(Internal(e.to_string())),
    })
  }

  fn make_blocks(&mut self, rounds: u64) -> Option<Result<(), Internal>> {
    let mined = (0..rounds).try_for_each(|_| self.mine());
    Some(mined.map_err(|e| Internal(e.to_string())))
  }
}

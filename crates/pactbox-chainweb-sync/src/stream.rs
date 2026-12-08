//! Blocks from somewhere else, in height order: what replay and catch-up
//! consume. A [`BlockSource`] hands out pages of a chain's blocks; a
//! [`BlockStream`] pages through them from a known header and checks that
//! each block is its predecessor's child and carries the payload its
//! header commits to, so what it yields is a chain, ready to validate.

use std::collections::VecDeque;
use std::fmt;

use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_payload::PayloadWithOutputs;
use pactbox_chainweb_version::ChainId;

/// A block as a source delivers it: its header and its payload with
/// outputs.
pub type SourcedBlock = (BlockHeader, PayloadWithOutputs);

/// Where blocks come from: a node's REST API now, its database or peers
/// later.
pub trait BlockSource {
  type Error: std::error::Error + 'static;

  /// Up to `limit` blocks of `chain`'s current branch above height
  /// `after`, ascending; fewer, or none, when the source has no more yet.
  ///
  /// # Errors
  ///
  /// The source's own failures.
  fn blocks(&mut self, chain: ChainId, after: u64, limit: usize) -> Result<Vec<SourcedBlock>, Self::Error>;
}

/// Why a stream stopped.
#[derive(Debug)]
pub enum StreamError<E> {
  Source(E),
  /// A block that is not the child of the one before it.
  NotAChild {
    height: u64,
    parent: BlockHash,
  },
  /// A block whose payload is not the one its header commits to.
  PayloadMismatch {
    height: u64,
  },
}

impl<E: fmt::Display> fmt::Display for StreamError<E> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Source(e) => write!(f, "{e}"),
      Self::NotAChild { height, parent } => write!(f, "the block at height {height} is not a child of {parent}"),
      Self::PayloadMismatch { height } => {
        write!(f, "the block at height {height} has another payload than its header's")
      },
    }
  }
}

impl<E: std::error::Error + 'static> std::error::Error for StreamError<E> {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    match self {
      Self::Source(e) => Some(e),
      Self::NotAChild { .. } | Self::PayloadMismatch { .. } => None,
    }
  }
}

/// `chain`'s blocks after `from`, as long as the source has them, a page
/// at a time. It ends when the source has nothing more; a later call to
/// `next` asks again, so a caught-up stream can be polled.
pub struct BlockStream<'s, S> {
  source: &'s mut S,
  chain: ChainId,
  last: BlockHeader,
  page: usize,
  buffer: VecDeque<SourcedBlock>,
}

impl<'s, S: BlockSource> BlockStream<'s, S> {
  #[must_use]
  pub fn new(source: &'s mut S, from: BlockHeader, page: usize) -> Self {
    Self {
      source,
      chain: from.chain(),
      last: from,
      page: page.max(1),
      buffer: VecDeque::new(),
    }
  }

  /// The last block the stream yielded, or the one it started from.
  #[must_use]
  pub fn last(&self) -> &BlockHeader {
    &self.last
  }
}

impl<S: BlockSource> Iterator for BlockStream<'_, S> {
  type Item = Result<SourcedBlock, StreamError<S::Error>>;

  fn next(&mut self) -> Option<Self::Item> {
    if self.buffer.is_empty() {
      match self.source.blocks(self.chain, self.last.height(), self.page) {
        Ok(blocks) => self.buffer.extend(blocks),
        Err(e) => return Some(Err(StreamError::Source(e))),
      }
    }
    let (header, payload) = self.buffer.pop_front()?;
    if header.parent() != self.last.hash() || header.chain() != self.chain || header.height() != self.last.height() + 1
    {
      self.buffer.clear();
      return Some(Err(StreamError::NotAChild {
        height: header.height(),
        parent: self.last.hash(),
      }));
    }
    if header.payload_hash() != payload.payload.hash {
      self.buffer.clear();
      return Some(Err(StreamError::PayloadMismatch {
        height: header.height(),
      }));
    }
    self.last = header.clone();
    Some(Ok((header, payload)))
  }
}

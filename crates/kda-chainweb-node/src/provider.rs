//! What runs each chain's blocks on this node. On a 3.2.1 network every
//! chain is Pact's. On a network only the Chainweb Revolution branch
//! defines, a node runs what chainweb-node runs without a
//! `payloadProviders` configuration: the Minimal provider on the version's
//! Minimal chains, and no provider elsewhere, so those chains' headers are
//! followed without their payloads. EVM chains wait for an EVM provider,
//! and the Pact chains of these networks cannot start on the branch.

use std::sync::Mutex;

use kda_chainweb_payload::{MinimalPayload, PayloadHash};
use kda_chainweb_provider::{MinimalProvider, MinimalStore};
use kda_chainweb_store::{Store, StoreError};
use kda_chainweb_version::{ChainId, ChainwebVersion, ProviderKind};

/// The provider of a chain on this node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainProvider {
  Pact,
  Minimal,
  /// No provider: the chain's headers are followed, its payloads not.
  Disabled,
}

impl ChainProvider {
  /// The provider `chain` runs on `version`.
  #[must_use]
  pub fn of(version: &ChainwebVersion, chain: ChainId) -> Self {
    if !version.is_revolution() {
      return Self::Pact;
    }
    match version.provider(chain) {
      Some(ProviderKind::Minimal) => Self::Minimal,
      _ => Self::Disabled,
    }
  }

  /// What the chain's provider is, as the service and P2P APIs see it;
  /// `None` for no provider.
  #[must_use]
  pub fn kind(self, version: &ChainwebVersion, chain: ChainId) -> Option<ProviderKind> {
    match self {
      Self::Pact => Some(ProviderKind::Pact),
      Self::Minimal => version.provider(chain),
      Self::Disabled => None,
    }
  }
}

/// The store's Minimal payloads, as the Minimal provider keeps them.
pub(crate) struct MinimalPayloads(pub Store);

impl MinimalStore for MinimalPayloads {
  type Error = StoreError;

  fn payload(&self, hash: &PayloadHash) -> Result<Option<MinimalPayload>, StoreError> {
    self.0.minimal_payload(hash)
  }

  fn insert(&mut self, payload: &MinimalPayload) -> Result<(), StoreError> {
    self.0.insert_minimal_payload(payload)
  }
}

/// A chain Pact does not run.
pub(crate) enum Other {
  Minimal(Box<Mutex<MinimalProvider<MinimalPayloads>>>),
  Disabled,
}

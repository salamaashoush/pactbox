//! Where the index reads the chain from. A [`Source`] is a
//! [`BlockSource`] that also tells the heads of its chains, serves a block
//! at an exact height (the floor, and the walk down a reorganisation),
//! runs read-only Pact through `/local`, and waits for change.
//!
//! [`BackendSource`] reads the [`Backend`](pactbox_chainweb_rest::Backend)
//! installed on a host's thread (the node's, `pact dev`'s) through a task
//! spawned there ([`BackendTask`]): each request is answered between the
//! host's own work, bounded to a page of blocks, and the host's `blocks`
//! notifier is forwarded as a wake. [`RemoteSource`] reads a node's REST
//! API through [`RestSource`] and [`NodeApi`].

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::sync::mpsc as std_mpsc;
use std::time::Duration;

use pactbox_api::{Command, CommandResult, LocalOptions};
use pactbox_chainweb_header::BlockHash;
use pactbox_chainweb_mempool::LookupResult;
use pactbox_chainweb_payload::PayloadWithOutputs;
use pactbox_chainweb_rest::{Backend, Internal, Refused};
use pactbox_chainweb_sync::{BlockSource, NodeApi, RestError, RestSource, SourcedBlock};
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::PactHash;
use tokio::sync::Notify;

/// Each chain's head: its height and hash.
pub type Heads = BTreeMap<ChainId, (u64, BlockHash)>;

/// What the index reads the chain from.
pub trait Source: BlockSource {
  /// The heads of the source's chains.
  ///
  /// # Errors
  ///
  /// The source's own failures.
  fn heads(&mut self) -> Result<Heads, Self::Error>;

  /// The block at `height` on `chain`'s current branch; `None` past the
  /// head or where the source no longer holds the payload.
  ///
  /// # Errors
  ///
  /// The source's own failures.
  fn block(&mut self, chain: ChainId, height: u64) -> Result<Option<SourcedBlock>, Self::Error>;

  /// Runs `command` on `chain` without keeping its effects or checking
  /// signatures.
  ///
  /// # Errors
  ///
  /// The source's own failures, or a command it refuses.
  fn local(&mut self, chain: ChainId, command: &Command) -> Result<CommandResult, Self::Error>;

  /// Blocks until the source may have moved, or `timeout` passes.
  fn changed(&mut self, timeout: Duration);
}

/// Chain state the API reads on behalf of a query: Pact through `/local`
/// and a host's mempool. Callable from any thread; it blocks.
pub trait ChainState: Send + Sync {
  /// # Errors
  ///
  /// The source failing or refusing the command.
  fn local(&self, chain: ChainId, command: &Command, options: LocalOptions) -> Result<CommandResult, SourceError>;

  /// The command `key` if `chain`'s mempool holds it; `None` also for a
  /// host without a mempool.
  fn pending(&self, chain: ChainId, key: &PactHash) -> Option<Command>;

  /// The network id commands for `local` carry.
  fn network_id(&self) -> &str;
}

/// A source's failure, as text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceError(pub String);

impl fmt::Display for SourceError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

impl std::error::Error for SourceError {}

impl From<Internal> for SourceError {
  fn from(e: Internal) -> Self {
    Self(e.0)
  }
}

impl From<Refused> for SourceError {
  fn from(e: Refused) -> Self {
    match e {
      Refused::Bad(text) => Self(text),
      Refused::Internal(e) => e.into(),
    }
  }
}

impl From<RestError> for SourceError {
  fn from(e: RestError) -> Self {
    Self(e.to_string())
  }
}

/// The most blocks one page reads from the backend at a time.
const BACKEND_PAGE: usize = 250;

/// Direct handle to a thread-safe host [`Backend`] for the indexer and
/// GraphQL API.
#[derive(Clone)]
pub struct BackendLink {
  backend: Arc<dyn Backend>,
  network_id: Arc<str>,
}

/// Forwards the host's `blocks` notifications to the indexer writer thread.
pub struct BackendTask {
  blocks: Arc<Notify>,
  wake: std_mpsc::SyncSender<()>,
}

/// The link to a host's `backend`, the wake-forwarding task for its `blocks`
/// notifier, and the wake receiver for [`BackendSource`].
#[must_use]
pub fn backend_link(
  backend: Arc<dyn Backend>,
  blocks: Arc<Notify>,
) -> (BackendLink, BackendTask, std_mpsc::Receiver<()>) {
  let network_id: Arc<str> = Arc::from(backend.version().name.as_str());
  let (wake, woken) = std_mpsc::sync_channel(1);
  (BackendLink { backend, network_id }, BackendTask { blocks, wake }, woken)
}

impl BackendTask {
  /// Forwards wakes until the receiver is dropped.
  pub async fn run(self) {
    let blocks = Arc::clone(&self.blocks);
    let mut notified = std::pin::pin!(blocks.notified());
    notified.as_mut().enable();
    loop {
      notified.as_mut().await;
      if let Err(std_mpsc::TrySendError::Disconnected(())) = self.wake.try_send(()) {
        return;
      }
      notified.set(blocks.notified());
      notified.as_mut().enable();
    }
  }
}

fn backend_block(b: &dyn Backend, chain: ChainId, height: u64) -> Result<Option<SourcedBlock>, SourceError> {
  let Some(header) = b.on_branch(chain, height)? else {
    return Ok(None);
  };
  let payload: Option<PayloadWithOutputs> = b.payload(chain, &header.payload_hash())?;
  Ok(payload.map(|p| (header, p)))
}

impl ChainState for BackendLink {
  fn local(&self, chain: ChainId, command: &Command, options: LocalOptions) -> Result<CommandResult, SourceError> {
    match self.backend.local(chain, command, options) {
      Ok(pactbox_chainweb_pact::LocalResult::Legacy(r) | pactbox_chainweb_pact::LocalResult::Preflight(r)) => Ok(r),
      Ok(pactbox_chainweb_pact::LocalResult::MetadataFailure(why)) => Err(SourceError(why.join("; "))),
      Ok(pactbox_chainweb_pact::LocalResult::Timeout) => Err(SourceError("Transaction timed out".to_owned())),
      Err(e) => Err(e.into()),
    }
  }

  fn pending(&self, chain: ChainId, key: &PactHash) -> Option<Command> {
    match self.backend.mempool_lookup(chain, &[*key]).ok()?.into_iter().next()? {
      LookupResult::Pending(json) => Command::from_json(json).ok(),
      LookupResult::Missing => None,
    }
  }

  fn network_id(&self) -> &str {
    &self.network_id
  }
}

/// A host's backend as the index's source.
pub struct BackendSource {
  link: BackendLink,
  woken: std_mpsc::Receiver<()>,
}

impl BackendSource {
  #[must_use]
  pub fn new(link: BackendLink, woken: std_mpsc::Receiver<()>) -> Self {
    Self { link, woken }
  }
}

impl BlockSource for BackendSource {
  type Error = SourceError;

  fn blocks(&mut self, chain: ChainId, after: u64, limit: usize) -> Result<Vec<SourcedBlock>, SourceError> {
    let mut out = Vec::new();
    for height in after.saturating_add(1)..=after.saturating_add(limit.clamp(1, BACKEND_PAGE) as u64) {
      match backend_block(&*self.link.backend, chain, height)? {
        Some(block) => out.push(block),
        None => break,
      }
    }
    Ok(out)
  }
}

impl Source for BackendSource {
  fn heads(&mut self) -> Result<Heads, SourceError> {
    let heads = self.link.backend.heads()?;
    Ok(heads.iter().map(|h| (h.chain(), (h.height(), h.hash()))).collect())
  }

  fn block(&mut self, chain: ChainId, height: u64) -> Result<Option<SourcedBlock>, SourceError> {
    backend_block(&*self.link.backend, chain, height)
  }

  fn local(&mut self, chain: ChainId, command: &Command) -> Result<CommandResult, SourceError> {
    ChainState::local(&self.link, chain, command, read_options())
  }

  fn changed(&mut self, timeout: Duration) {
    if self.woken.recv_timeout(timeout).is_ok() {
      while self.woken.try_recv().is_ok() {}
    }
  }
}

/// How the index runs read-only Pact: no preflight, no signatures, at the
/// head.
#[must_use]
pub fn read_options() -> LocalOptions {
  LocalOptions {
    skip_signatures: true,
    ..LocalOptions::default()
  }
}

/// A node's REST API as the index's source.
pub struct RemoteSource {
  rest: RestSource,
  poll: Duration,
}

impl RemoteSource {
  /// The node at `url` serving `version`, its cut polled every `poll`.
  #[must_use]
  pub fn new(url: &str, version: &str, poll: Duration) -> Self {
    Self {
      rest: RestSource::new(url, version),
      poll,
    }
  }
}

impl BlockSource for RemoteSource {
  type Error = SourceError;

  fn blocks(&mut self, chain: ChainId, after: u64, limit: usize) -> Result<Vec<SourcedBlock>, SourceError> {
    Ok(self.rest.blocks(chain, after, limit)?)
  }
}

impl Source for RemoteSource {
  fn heads(&mut self) -> Result<Heads, SourceError> {
    Ok(self.rest.cut()?)
  }

  fn block(&mut self, chain: ChainId, height: u64) -> Result<Option<SourcedBlock>, SourceError> {
    let heads = self.rest.cut()?;
    let Some(&(head_height, head)) = heads.get(&chain) else {
      return Ok(None);
    };
    if height > head_height {
      return Ok(None);
    }
    let api = self.rest.api();
    let Some(header) = api
      .branch(chain, &[], &[head], Some(height), Some(height))?
      .into_iter()
      .next()
    else {
      return Ok(None);
    };
    let mut payloads = api.payloads(chain, &[(height, header.payload_hash())])?;
    Ok(payloads.remove(&header.payload_hash()).map(|p| (header, p)))
  }

  fn local(&mut self, chain: ChainId, command: &Command) -> Result<CommandResult, SourceError> {
    Ok(self.rest.api().local(chain, command, read_options())?)
  }

  fn changed(&mut self, timeout: Duration) {
    std::thread::sleep(timeout.min(self.poll));
  }
}

/// A node's REST API as the chain state queries read.
pub struct RemoteState {
  api: std::sync::Mutex<NodeApi>,
  network_id: String,
}

impl RemoteState {
  #[must_use]
  pub fn new(url: &str, version: &str) -> Self {
    Self {
      api: std::sync::Mutex::new(NodeApi::new(url, version)),
      network_id: version.to_owned(),
    }
  }
}

impl ChainState for RemoteState {
  fn local(&self, chain: ChainId, command: &Command, options: LocalOptions) -> Result<CommandResult, SourceError> {
    let mut api = self
      .api
      .lock()
      .map_err(|_| SourceError("the node client panicked".to_owned()))?;
    Ok(api.local(chain, command, options)?)
  }

  fn pending(&self, _chain: ChainId, _key: &PactHash) -> Option<Command> {
    None
  }

  fn network_id(&self) -> &str {
    &self.network_id
  }
}

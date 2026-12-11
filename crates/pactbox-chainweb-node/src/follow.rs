//! Following the network's cut from peers, as Chainweb's cut processing
//! does (`Chainweb.CutDB`, `Chainweb.CutDB.Sync`,
//! `Chainweb.Sync.WebBlockHeaderStore`), without Pact.
//!
//! A round asks a few peers for their cut, each limited to a step above the
//! node's own, and takes the cuts offered heaviest first. For a cut ahead
//! of the node's, the headers between the two are fetched per chain from
//! the peer that offered it (`header/branch`, bounded below by the node's
//! own header and paged), validated in height order against their parents
//! and adjacent parents, and their payloads fetched and matched to the
//! payload hashes the headers commit to. Headers and payloads go into the
//! store, the header after its payload, so a stored header always has its
//! payload; then the offered cut is joined into the node's
//! ([`Cut::join_into_heavier`]), which keeps the heavier side where the two
//! conflict. Both branches of a fork stay in the store.
//!
//! Without Pact a node starts from a cut it trusts, as a node bootstrapping
//! from a state snapshot does: the cut it last followed, which the store
//! keeps after every round, or the stored branches' cut; otherwise a cut
//! peers agree on at a given height, whose headers are checked on their
//! own (hash, proof of work, time) and as a cut.
//!
//! Headers in the store were validated before they were stored, so after a
//! restart they are taken as they are, and payloads already stored are not
//! fetched again.
//!
//! A block the node refuses ([`Follower::refuse`]) takes the cut back to
//! the branch the node kept on that chain, and every other chain back as
//! far as braiding needs; the block and what descends from it are refused
//! from then on, so a cut that holds them is not taken again, and the peer
//! it came from counts a failure, as Chainweb rejects a cut whose block
//! fails validation.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::mpsc::Receiver;
use std::time::{SystemTime, UNIX_EPOCH};

use pactbox_chainweb_evm::EvmPayload;
use pactbox_chainweb_genesis::genesis_payload_hash;
use pactbox_chainweb_header::{
  BlockHash, BlockHeader, Cut, CutError, Headers, ValidationError, Versions, genesis_header, validate,
  validate_intrinsic,
};
use pactbox_chainweb_payload::{MinimalPayload, PayloadHash, PayloadWithOutputs};
use pactbox_chainweb_store::{Store, StoreError};
use pactbox_chainweb_sync::{
  CutHashes, Dial, HostAddress, NetworkId, Peer, PeerInfo, Peers, Requests, RestError, sync_peers,
};
use pactbox_chainweb_version::{ChainId, ChainwebVersion, ProviderKind};

use crate::provider::ChainProvider;

/// Chainweb's `farAheadThreshold`: a cut whose highest block is this far
/// above the node's highest is not taken.
const FAR_AHEAD: u64 = 20;
/// Blocks per chain a round asks to advance: the most below
/// [`FAR_AHEAD`], so a peer's answer is never too far ahead (Chainweb's
/// `catchupStepSize` is bounded the same way).
const STEP: u64 = FAR_AHEAD - 1;
/// Peers asked for their cut each round.
const POLLED: usize = 3;
/// Peers payloads are fetched from at once.
const FETCHERS: usize = 4;
/// How far below the cut headers stay in memory to validate and join
/// against; a fork deeper than this is not followed.
const DEPTH: u64 = 1_000;

#[derive(Debug)]
pub enum FollowError {
  Store(StoreError),
  Cut(CutError),
  Peer {
    peer: String,
    error: RestError,
  },
  Invalid {
    hash: BlockHash,
    error: ValidationError,
  },
  /// A header or payload a peer's answers should have included.
  Missing {
    peer: String,
    what: String,
  },
  /// A peer's cut on another network or not at the asked height.
  Unexpected {
    peer: String,
    what: String,
  },
  /// A cut holding a block Pact refused, or one descending from it.
  Refused {
    peer: String,
    hash: BlockHash,
  },
  /// No peer answered.
  NoPeer,
}

impl fmt::Display for FollowError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Store(e) => write!(f, "{e}"),
      Self::Cut(e) => write!(f, "{e}"),
      Self::Peer { peer, error } => write!(f, "{peer}: {error}"),
      Self::Invalid { hash, error } => write!(f, "header {hash}: {error}"),
      Self::Missing { peer, what } => write!(f, "{peer} did not send {what}"),
      Self::Unexpected { peer, what } => write!(f, "{peer}: {what}"),
      Self::Refused { peer, hash } => write!(f, "{peer}: a cut holding {hash}, a block Pact refused"),
      Self::NoPeer => f.write_str("no peer answered"),
    }
  }
}

impl std::error::Error for FollowError {}

impl From<StoreError> for FollowError {
  fn from(e: StoreError) -> Self {
    Self::Store(e)
  }
}

impl From<CutError> for FollowError {
  fn from(e: CutError) -> Self {
    Self::Cut(e)
  }
}

/// Where following starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
  /// The cut the store last followed, or its branches' cut.
  Stored,
  /// The cut peers have at this height on every chain.
  At(u64),
  /// The cut peers have at the lowest height of their current cut.
  Tip,
}

/// What a round did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Round {
  /// The peer whose cut was joined, if one was ahead.
  pub from: Option<PeerInfo>,
  pub headers: u64,
  pub payloads: u64,
  /// Cuts refused, each with why.
  pub refused: Vec<String>,
}

/// The headers the node holds in memory: the cut and what lies within
/// [`DEPTH`] below it, and every chain's genesis header.
struct Index {
  headers: BTreeMap<BlockHash, BlockHeader>,
  genesis: BTreeMap<ChainId, BlockHeader>,
  code: u32,
  /// The peer each header came from, for blame if Pact refuses it.
  sources: BTreeMap<BlockHash, HostAddress>,
}

impl Headers for Index {
  fn header(&self, chain: ChainId, hash: &BlockHash) -> Option<&BlockHeader> {
    self
      .headers
      .get(hash)
      .or_else(|| self.genesis.values().find(|g| g.hash() == *hash))
      .filter(|h| h.chain() == chain)
  }

  fn genesis(&self, code: u32, chain: ChainId) -> Option<&BlockHeader> {
    (code == self.code).then(|| self.genesis.get(&chain)).flatten()
  }
}

/// The index with headers validated in this round but not stored yet.
struct Pending<'a> {
  index: &'a Index,
  pending: &'a BTreeMap<BlockHash, BlockHeader>,
}

impl Headers for Pending<'_> {
  fn header(&self, chain: ChainId, hash: &BlockHash) -> Option<&BlockHeader> {
    self
      .pending
      .get(hash)
      .filter(|h| h.chain() == chain)
      .or_else(|| self.index.header(chain, hash))
  }

  fn genesis(&self, code: u32, chain: ChainId) -> Option<&BlockHeader> {
    self.index.genesis(code, chain)
  }
}

/// The node's side of the network: its store, the headers it holds, and
/// its peers.
struct Net<'s, D: Dial> {
  store: &'s Store,
  version: ChainwebVersion,
  versions: Versions,
  index: Index,
  peers: Peers,
  dial: D,
  open: BTreeMap<HostAddress, D::Peer>,
  /// What runs each chain on this node, which says which payloads to
  /// fetch and keep.
  providers: BTreeMap<ChainId, ChainProvider>,
  /// EVM chains whose engine fetches block bodies from its own peers, so
  /// a header-only payload serves it.
  evm_backfill: BTreeSet<ChainId>,
}

pub struct Follower<'s, D: Dial> {
  net: Net<'s, D>,
  cut: Cut,
  /// Cuts the node extended with blocks it mined.
  mined: Option<Receiver<Cut>>,
  /// Blocks Pact refused, and the blocks seen to descend from them.
  refused: BTreeSet<BlockHash>,
}

impl<'s, D: Dial> Follower<'s, D> {
  /// A follower of the store's version, its cut taken from `start`, for a
  /// node whose chains run `providers`: which payloads it fetches and
  /// keeps. A chain's headers wait as candidates until its provider
  /// accepts their blocks, as Chainweb stores a header only once its
  /// payload is validated; a chain with no provider takes them once they
  /// pass header validation.
  ///
  /// # Errors
  ///
  /// No stored cut to resume, no peer answering, a starting cut that is
  /// not one, or storage failing.
  pub fn start(
    store: &'s Store,
    dial: D,
    peers: impl Into<Peers>,
    start: Start,
    providers: BTreeMap<ChainId, ChainProvider>,
  ) -> Result<Self, FollowError> {
    let version = store.version().clone();
    let genesis = version
      .graph
      .chains()
      .filter_map(|c| Some((c, genesis_header(&version, c, genesis_payload_hash(&version, c)?)?)))
      .collect();
    let mut net = Net {
      store,
      versions: Versions::new(vec![version.clone()]),
      index: Index {
        headers: BTreeMap::new(),
        genesis,
        code: version.code,
        sources: BTreeMap::new(),
      },
      version,
      peers: peers.into(),
      dial,
      open: BTreeMap::new(),
      providers,
      evm_backfill: BTreeSet::new(),
    };
    let cut = match start {
      Start::Stored => net.stored_cut()?,
      Start::At(height) => net.root(Some(height))?,
      Start::Tip => net.root(None)?,
    };
    net.store.set_cut(&cut)?;
    let refused = net.store.refused()?;
    Ok(Self {
      net,
      cut,
      mined: None,
      refused,
    })
  }

  /// The node refused the block `hash`: the cut goes back to the chain's
  /// branch in the store, where the node stayed, or without one to the
  /// block's parent, and other chains back as far as braiding needs, and
  /// the block and its descendants are refused from now on. The peer it
  /// came from counts a failure. Nothing changes for a block the cut does
  /// not hold.
  ///
  /// # Errors
  ///
  /// A header the cut goes back through that the store does not have, or
  /// storage failing.
  pub fn refuse(&mut self, hash: BlockHash) -> Result<(), FollowError> {
    if !self.refused.insert(hash) {
      return Ok(());
    }
    self.net.store.mark_refused(&hash)?;
    let Some(bad) = self.lookup(&hash)? else {
      return Ok(());
    };
    if let Some(peer) = self.net.index.sources.get(&hash) {
      self.net.peers.lock().failed(peer);
    }
    let mut descendants: Vec<BlockHeader> = self.net.index.headers.values().cloned().collect();
    descendants.sort_by_key(BlockHeader::height);
    for h in descendants {
      if self.refused.contains(&h.parent()) {
        let dh = h.hash();
        if self.refused.insert(dh) {
          self.net.store.mark_refused(&dh)?;
        }
      }
    }
    let refused = &self.refused;
    self.net.index.headers.retain(|h, _| !refused.contains(h));
    let chain = bad.chain();
    let Some(mut at) = self.cut.get(chain).cloned() else {
      return Ok(());
    };
    while at.height() > bad.height() {
      at = self.parent(&at)?;
    }
    if at.hash() != bad.hash() {
      return Ok(());
    }
    // A refused block never joins the store's branch, so the branch is
    // where the chain stood before the fork that failed; going back to the
    // refused block's parent would keep the rest of that fork.
    let back = match self.net.store.tip(chain)? {
      Some(tip) if !self.refused.contains(&tip.hash()) => tip,
      _ => self.parent(&bad)?,
    };
    self.cut = self.retreat(chain, back)?;
    self.net.store.set_cut(&self.cut)?;
    Ok(())
  }

  /// The cut with `header` on `chain`, every other chain's header stepped
  /// back until the headers braid again.
  fn retreat(&self, chain: ChainId, header: BlockHeader) -> Result<Cut, FollowError> {
    let mut headers = self.cut.headers().clone();
    headers.insert(chain, header);
    Cut::braid(&self.net.versions, headers, Some(chain), |h| self.parent(h))
  }

  fn lookup(&self, hash: &BlockHash) -> Result<Option<BlockHeader>, FollowError> {
    match self.net.index.headers.get(hash) {
      Some(h) => Ok(Some(h.clone())),
      None => Ok(self.net.store.known_header(hash)?),
    }
  }

  fn parent(&self, header: &BlockHeader) -> Result<BlockHeader, FollowError> {
    self.lookup(&header.parent())?.ok_or_else(|| {
      FollowError::Cut(CutError::MissingAncestor {
        chain: header.chain(),
        hash: header.parent(),
      })
    })
  }

  /// Configures the EVM chains whose engine fetches block bodies from its
  /// own peers (devp2p), for which a payload without its body will do.
  /// Every other EVM chain needs each block's body from a peer.
  #[must_use]
  pub fn with_evm_backfill(mut self, chains: BTreeSet<ChainId>) -> Self {
    self.net.evm_backfill = chains;
    self
  }

  /// Fetches again the payloads of `blocks`, which the node found missing
  /// or unusable, from the peer each came from and others; the payloads
  /// stored.
  ///
  /// # Errors
  ///
  /// Storage failing.
  pub fn refetch(&mut self, blocks: &[BlockHash]) -> Result<u64, FollowError> {
    let mut stored = 0;
    for hash in blocks {
      let Some(header) = self.lookup(hash)? else {
        continue;
      };
      let source = self.net.index.sources.get(hash).cloned();
      let picked = self.net.peers.lock().pick(NetworkId::Cut, POLLED);
      let mut peers: Vec<PeerInfo> = source
        .iter()
        .map(|address| PeerInfo {
          id: None,
          address: address.clone(),
        })
        .collect();
      peers.extend(picked.into_iter().filter(|p| Some(&p.address) != source.as_ref()));
      for info in peers {
        match self
          .net
          .fetch_provider_payloads(&info, std::slice::from_ref(&header), true)
        {
          Ok(n) if n > 0 => {
            stored += n;
            break;
          },
          Ok(_) | Err(FollowError::Peer { .. }) => {},
          Err(e) => return Err(e),
        }
      }
    }
    Ok(stored)
  }

  /// Takes in, before every round, the cuts the node extends with blocks
  /// it mines; their headers and payloads are in the store.
  pub fn join_mined(&mut self, mined: Receiver<Cut>) {
    self.mined = Some(mined);
  }

  fn take_mined(&mut self) -> Result<(), FollowError> {
    let Some(mined) = &self.mined else {
      return Ok(());
    };
    let mut joined = false;
    for cut in mined.try_iter() {
      for h in cut.headers().values() {
        self.net.index.headers.entry(h.hash()).or_insert_with(|| h.clone());
      }
      self.cut = self
        .cut
        .join_into_heavier(&self.net.versions, cut.headers(), &self.net.index)?;
      joined = true;
    }
    if joined {
      self.net.store.set_cut(&self.cut)?;
    }
    Ok(())
  }

  #[must_use]
  pub fn cut(&self) -> &Cut {
    &self.cut
  }

  /// The peer database, shared with whatever else talks to peers.
  #[must_use]
  pub fn peers(&self) -> &Peers {
    &self.net.peers
  }

  /// A connection to one of the peers, for what following does not fetch
  /// (the history below a snapshot's block).
  pub fn dial_peer(&mut self) -> Option<D::Peer> {
    let picked = self.net.peers.lock().pick(NetworkId::Cut, POLLED);
    picked.into_iter().find_map(|info| self.net.dial.dial(&info).ok())
  }

  /// Every request sent to every peer so far.
  #[must_use]
  pub fn requests(&self) -> Requests {
    self.net.open.values().fold(Requests::default(), |sum, p| {
      let r = p.requests();
      Requests {
        sent: sum.sent + r.sent,
        refused: sum.refused + r.refused,
      }
    })
  }

  /// Asks a peer for the peers it knows on the cut network and adds those
  /// not known yet that answer as nodes ([`sync_peers`]); the number
  /// added.
  ///
  /// # Errors
  ///
  /// No peer answering.
  pub fn discover(&mut self) -> Result<usize, FollowError>
  where
    D: Sync,
  {
    let picked = self.net.peers.lock().pick(NetworkId::Cut, POLLED);
    for info in picked {
      let mut peer = match self.net.open.remove(&info.address) {
        Some(p) => p,
        None => match self.net.dial.dial(&info) {
          Ok(p) => p,
          Err(_) => continue,
        },
      };
      let found = sync_peers(&self.net.dial, &self.net.peers, &mut peer, NetworkId::Cut, None, now());
      self.net.open.insert(info.address.clone(), peer);
      match found {
        Ok(n) => return Ok(n),
        Err(_) => self.net.peers.lock().failed(&info.address),
      }
    }
    Err(FollowError::NoPeer)
  }

  /// One round: the peers' cuts, heaviest first, until one ahead of the
  /// node's is joined into it.
  ///
  /// # Errors
  ///
  /// No peer answering, or storage failing.
  pub fn round(&mut self, max_height: Option<u64>) -> Result<Round, FollowError> {
    self.take_mined()?;
    let chains = self.cut.headers().len() as u64;
    let mut limit = self.cut.height() + STEP * chains;
    if let Some(h) = max_height {
      limit = limit.min(h * chains);
    }
    let mut offered = Vec::new();
    let mut round = Round::default();
    let picked = self.net.peers.lock().pick(NetworkId::Cut, POLLED);
    for info in picked {
      match self.net.with_peer(&info, |p| p.cut(Some(limit))) {
        Ok(c) if c.instance == self.net.version.name => offered.push((info, c)),
        Ok(c) => {
          self.net.peers.lock().failed(&info.address);
          round.refused.push(format!("{info}: a cut of {}", c.instance));
        },
        Err(e) => round.refused.push(e.to_string()),
      }
    }
    if offered.is_empty() {
      return Err(FollowError::NoPeer);
    }
    offered.sort_by(|(_, a), (_, b)| b.cmp_weight(a));
    for (info, offer) in offered {
      if self.take(info, &offer, &mut round)? {
        return Ok(round);
      }
    }
    Ok(round)
  }

  /// A cut a peer put to the node (`PUT cut`), taken as one a round is
  /// offered, from the peer it names as its origin: what it has beyond
  /// the node's cut is validated, stored and joined, the headers and
  /// payloads it attached taken from it and the rest fetched from the
  /// origin. A payload attached without outputs gets them when its block
  /// runs.
  ///
  /// # Errors
  ///
  /// Storage failing.
  pub fn offered(&mut self, offer: &CutHashes) -> Result<Round, FollowError> {
    self.take_mined()?;
    let mut round = Round::default();
    match offer.origin.clone() {
      Some(info) if offer.instance == self.net.version.name => {
        self.take(info, offer, &mut round)?;
      },
      Some(info) => round.refused.push(format!("{info}: a cut of {}", offer.instance)),
      None => round.refused.push("a cut with no origin".to_owned()),
    }
    Ok(round)
  }

  /// Joins `offer` from `info` if it is ahead of the node's cut; whether it
  /// was.
  fn take(&mut self, info: PeerInfo, offer: &CutHashes, round: &mut Round) -> Result<bool, FollowError> {
    if !self.is_ahead(offer) {
      return Ok(false);
    }
    match self.adopt(&info, offer) {
      Ok((headers, payloads)) => {
        self.net.peers.lock().succeeded(&info.address, now());
        round.from = Some(info);
        round.headers = headers;
        round.payloads = payloads;
        Ok(true)
      },
      Err(FollowError::Store(e)) => Err(FollowError::Store(e)),
      Err(e @ FollowError::Peer { .. }) => {
        round.refused.push(e.to_string());
        Ok(false)
      },
      Err(e) => {
        self.net.peers.lock().failed(&info.address);
        round.refused.push(e.to_string());
        Ok(false)
      },
    }
  }

  /// Chainweb's filters on offered cuts: one with no chain above the
  /// node's is old, and one too far above it is not taken.
  fn is_ahead(&self, offer: &CutHashes) -> bool {
    let ours = |c: &ChainId| self.cut.get(*c).map_or(0, BlockHeader::height);
    let our_max = self.cut.headers().values().map(BlockHeader::height).max().unwrap_or(0);
    offer.hashes.iter().any(|(c, (h, _))| *h > ours(c)) && offer.max_height().is_some_and(|m| m < our_max + FAR_AHEAD)
  }

  /// Fetches, validates and stores what `offer` has beyond the node's cut
  /// and joins it in; the headers and payloads stored.
  fn adopt(&mut self, info: &PeerInfo, offer: &CutHashes) -> Result<(u64, u64), FollowError> {
    let net = &mut self.net;
    let floor = min_height(&self.cut).saturating_sub(DEPTH);
    let mut fetched: BTreeMap<(u64, ChainId), BlockHeader> = BTreeMap::new();
    for (&chain, &(height, hash)) in &offer.hashes {
      if net.index.headers.contains_key(&hash) {
        continue;
      }
      let lower: Vec<BlockHash> = self.cut.get(chain).map(BlockHeader::hash).into_iter().collect();
      let branch = match net.attached_branch(&offer.headers, hash)? {
        Some(branch) => branch,
        None => net.with_peer(info, |p| p.branch(chain, &lower, hash, Some(floor), Some(height)))?,
      };
      if branch.last().map(BlockHeader::hash) != Some(hash) {
        return Err(FollowError::Missing {
          peer: info.to_string(),
          what: format!("header {hash} on chain {chain}"),
        });
      }
      for h in branch {
        if h.chain() != chain {
          return Err(FollowError::Unexpected {
            peer: info.to_string(),
            what: format!("a header of chain {} for chain {chain}", h.chain()),
          });
        }
        fetched.insert((h.height(), chain), h);
      }
    }
    for h in fetched.values() {
      if self.refused.contains(&h.parent()) {
        self.refused.insert(h.hash());
      }
      if self.refused.contains(&h.hash()) {
        return Err(FollowError::Refused {
          peer: info.to_string(),
          hash: h.hash(),
        });
      }
    }
    if let Some(hash) = offer
      .hashes
      .values()
      .map(|(_, h)| *h)
      .find(|h| self.refused.contains(h))
    {
      return Err(FollowError::Refused {
        peer: info.to_string(),
        hash,
      });
    }
    let now = now();
    let mut pending: BTreeMap<BlockHash, BlockHeader> = BTreeMap::new();
    let mut ordered = Vec::new();
    for h in fetched.into_values() {
      if net.index.header(h.chain(), &h.hash()).is_some() {
        continue;
      }
      if net.store.known_header(&h.hash())?.is_none() {
        let known = Pending {
          index: &net.index,
          pending: &pending,
        };
        validate(&net.versions, now, &known, &h, h.hash())
          .map_err(|error| FollowError::Invalid { hash: h.hash(), error })?;
      }
      pending.insert(h.hash(), h.clone());
      ordered.push(h);
    }
    net.store_attached(offer, &ordered)?;
    let payloads = net.store_blocks(info, &ordered)?;
    for h in &ordered {
      net.index.sources.insert(h.hash(), info.address.clone());
    }
    let theirs = offer
      .hashes
      .iter()
      .map(|(&c, (_, hash))| {
        net
          .index
          .headers
          .get(hash)
          .map(|h| (c, h.clone()))
          .ok_or_else(|| FollowError::Missing {
            peer: info.to_string(),
            what: format!("header {hash}"),
          })
      })
      .collect::<Result<_, _>>()?;
    self.cut = self.cut.join_into_heavier(&net.versions, &theirs, &net.index)?;
    net.store.set_cut(&self.cut)?;
    let floor = min_height(&self.cut).saturating_sub(DEPTH);
    net.index.headers.retain(|_, h| h.height() >= floor);
    let kept = &net.index.headers;
    net.index.sources.retain(|h, _| kept.contains_key(h));
    Ok((ordered.len() as u64, payloads))
  }
}

impl<D: Dial> Net<'_, D> {
  /// The headers a pushed cut attached that lead from a header the node
  /// knows to `hash`, ascending; `None` unless the attachments hold every
  /// one of them.
  fn attached_branch(
    &self,
    attached: &BTreeMap<BlockHash, BlockHeader>,
    hash: BlockHash,
  ) -> Result<Option<Vec<BlockHeader>>, FollowError> {
    let mut branch = Vec::new();
    let mut at = hash;
    while let Some(h) = attached.get(&at) {
      branch.push(h.clone());
      at = h.parent();
      if self.index.headers.contains_key(&at) || self.store.known_header(&at)?.is_some() {
        branch.reverse();
        return Ok(Some(branch));
      }
    }
    Ok(None)
  }

  /// Provider kind of `chain` for payload fetching.
  fn chain_provider(&self, chain: ChainId) -> ChainProvider {
    self.providers.get(&chain).copied().unwrap_or(ChainProvider::Disabled)
  }

  /// Which payloads the chain's blocks carry, to fetch and check: those of
  /// the chain's provider, or for a chain whose payloads are only verified,
  /// those of the provider the version gives it.
  fn payloads_of(&self, chain: ChainId) -> ChainProvider {
    match self.chain_provider(chain) {
      ChainProvider::Verified => match self.version.provider(chain) {
        Some(ProviderKind::Pact) => ChainProvider::Pact,
        Some(ProviderKind::Minimal) => ChainProvider::Minimal,
        Some(ProviderKind::Evm { .. }) => ChainProvider::Evm,
        None => ChainProvider::Disabled,
      },
      kind => kind,
    }
  }

  /// Stores the payloads a pushed cut attached for `headers`: Pact's
  /// without outputs, and those in a provider's encoding that hash to what
  /// their header names.
  fn store_attached(&self, offer: &CutHashes, headers: &[BlockHeader]) -> Result<(), FollowError> {
    for h in headers {
      if let Some(data) = offer.payloads.get(&h.payload_hash()) {
        self.store.insert_payload_data(data)?;
      }
      if let Some(bytes) = offer.encoded.get(&h.payload_hash()) {
        match self.payloads_of(h.chain()) {
          ChainProvider::Minimal => {
            if let Ok(payload) = MinimalPayload::decode(bytes)
              && payload.hash() == h.payload_hash()
            {
              self.store.insert_minimal_candidate(&payload)?;
            }
          },
          ChainProvider::Evm => {
            if let Ok(payload) = EvmPayload::decode_rlp(bytes)
              && payload.payload_hash() == h.payload_hash()
              && payload.verify_body().is_ok()
              && self.serves(&payload, h.chain())
            {
              self.store.insert_evm_candidate(&h.payload_hash(), bytes)?;
            }
          },
          ChainProvider::Pact | ChainProvider::Verified | ChainProvider::Disabled => {},
        }
      }
    }
    Ok(())
  }

  /// Whether a candidate EVM payload serves the chain's engine: one with
  /// its body does, one without only an engine that fetches bodies itself.
  fn serves(&self, payload: &EvmPayload, chain: ChainId) -> bool {
    payload.data.is_some() || self.evm_backfill.contains(&chain)
  }

  /// Whether the store has `header`'s payload, or needs none: Pact's
  /// with outputs or without, a Minimal one, an EVM one validated or a
  /// candidate the engine can use, or nothing for a chain with no provider
  /// or a genesis block of a provider other than Pact, whose payload the
  /// node makes itself.
  fn has_payload(&self, header: &BlockHeader) -> Result<bool, FollowError> {
    let hash = header.payload_hash();
    let chain = header.chain();
    Ok(match self.payloads_of(chain) {
      // A Pact chain's provider runs its genesis payload from the recorded
      // one; on evm-development the header commits to a pin that is not that
      // payload's hash, so no peer serves a payload under it.
      ChainProvider::Pact => {
        self.version.genesis_height(chain) == Some(header.height())
          || self.store.payload(&hash)?.is_some()
          || self.store.payload_data(&hash)?.is_some()
      },
      ChainProvider::Minimal => {
        self.version.genesis_height(chain) == Some(header.height()) || self.store.minimal_candidate(&hash)?.is_some()
      },
      ChainProvider::Evm => {
        self.version.genesis_height(chain) == Some(header.height())
          || self.store.evm_payload(&hash)?.is_some()
          || self
            .store
            .evm_candidate(&hash)?
            .and_then(|bytes| EvmPayload::decode_rlp(&bytes).ok())
            .is_some_and(|p| self.serves(&p, chain))
      },
      ChainProvider::Verified | ChainProvider::Disabled => true,
    })
  }

  /// Stores each header after its payload, fetching the payloads the store
  /// does not have from the peer; the payloads stored. `headers` are in
  /// height order.
  fn store_blocks(&mut self, info: &PeerInfo, headers: &[BlockHeader]) -> Result<u64, FollowError> {
    let mut wanted = Vec::new();
    for h in headers {
      if self.payloads_of(h.chain()) == ChainProvider::Pact && !self.has_payload(h)? {
        wanted.push((h.chain(), h.height(), h.payload_hash()));
      }
    }
    let mut stored = self.fetch_provider_payloads(info, headers, false)?;
    let mut payloads = self.fetch_payloads(info, &wanted);
    let rest: Vec<_> = wanted
      .into_iter()
      .filter(|(_, _, p)| !payloads.contains_key(p))
      .collect();
    payloads.extend(self.with_peer(info, |p| fetch(p, &rest))?);
    for h in headers {
      if let Some(p) = payloads.remove(&h.payload_hash()) {
        self.store.insert_payload(&p)?;
        stored += 1;
      } else if !self.has_payload(h)? {
        return Err(FollowError::Missing {
          peer: info.to_string(),
          what: format!("payload {} of {}", h.payload_hash(), h.hash()),
        });
      }
      if matches!(
        self.chain_provider(h.chain()),
        ChainProvider::Verified | ChainProvider::Disabled
      ) {
        self.store.insert_header(h)?;
      } else {
        self.store.insert_candidate_header(h)?;
      }
      self.index.headers.insert(h.hash(), h.clone());
    }
    Ok(stored)
  }

  /// Fetches from the peer the Minimal and EVM payloads of `headers` the
  /// store has none of, or with `again`, no usable one of, and keeps them
  /// as candidates for their providers; the payloads stored. An EVM payload
  /// whose body is not the one its header commits to is the peer's fault,
  /// never the block's.
  fn fetch_provider_payloads(
    &mut self,
    info: &PeerInfo,
    headers: &[BlockHeader],
    again: bool,
  ) -> Result<u64, FollowError> {
    let mut minimal = Vec::new();
    let mut evm = Vec::new();
    for h in headers {
      if !again && self.has_payload(h)? {
        continue;
      }
      let at = (h.chain(), h.height(), h.payload_hash());
      match self.payloads_of(h.chain()) {
        ChainProvider::Minimal => minimal.push(at),
        ChainProvider::Evm => evm.push(at),
        ChainProvider::Pact | ChainProvider::Verified | ChainProvider::Disabled => {},
      }
    }
    let mut stored = 0;
    if !minimal.is_empty() {
      for p in self.with_peer(info, |p| fetch_minimal(p, &minimal))?.values() {
        self.store.insert_minimal_candidate(p)?;
        stored += 1;
      }
    }
    if !evm.is_empty() {
      let mut found = self.with_peer(info, |p| fetch_evm(p, &evm))?;
      for (chain, _, hash) in &evm {
        if let Some(p) = found.remove(hash)
          && self.serves(&p, *chain)
        {
          self.store.insert_evm_candidate(hash, &p.encode_rlp())?;
          stored += 1;
        }
      }
    }
    Ok(stored)
  }

  /// Fetches `wanted` from the peer that offered them and up to
  /// [`FETCHERS`] others at once, a share each. Payloads are checked by
  /// the hash their contents hash to, so any peer can serve them; asking
  /// several keeps each well under its throttle while the round trips
  /// overlap. What a peer failed to send is left out.
  fn fetch_payloads(
    &mut self,
    origin: &PeerInfo,
    wanted: &[(ChainId, u64, PayloadHash)],
  ) -> BTreeMap<PayloadHash, PayloadWithOutputs> {
    let mut helpers = vec![origin.clone()];
    let picked = self.peers.lock().pick(NetworkId::Cut, FETCHERS);
    helpers.extend(picked.into_iter().filter(|p| p.address != origin.address));
    helpers.truncate(FETCHERS);
    let mut taken = Vec::new();
    for info in helpers {
      let peer = match self.open.remove(&info.address) {
        Some(p) => p,
        None => match self.dial.dial(&info) {
          Ok(p) => p,
          Err(_) => continue,
        },
      };
      taken.push((info, peer));
    }
    let n = taken.len().max(1);
    let shares: Vec<Vec<(ChainId, u64, PayloadHash)>> = (0..n)
      .map(|i| wanted.iter().skip(i).step_by(n).copied().collect())
      .collect();
    let results: Vec<_> = std::thread::scope(|s| {
      let handles: Vec<_> = taken
        .into_iter()
        .zip(shares)
        .map(|((info, mut peer), share)| {
          s.spawn(move || {
            let result = fetch(&mut peer, &share);
            (info, peer, result)
          })
        })
        .collect();
      handles
        .into_iter()
        .map(|h| h.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
        .collect()
    });
    let mut payloads = BTreeMap::new();
    for (info, peer, result) in results {
      self.open.insert(info.address.clone(), peer);
      match result {
        Ok(found) => payloads.extend(found),
        Err(_) => self.peers.lock().failed(&info.address),
      }
    }
    payloads
  }

  /// The cut the store last followed, or without one its branches' cut,
  /// with the headers it braids with.
  fn stored_cut(&mut self) -> Result<Cut, FollowError> {
    let cut = match self.store.stored_cut()? {
      Some(cut) => cut,
      None => Cut::new(&self.versions, self.store.cut()?)?,
    };
    for h in cut.headers().values() {
      if let Some(parent) = self.store.known_header(&h.parent())? {
        self.index.headers.insert(parent.hash(), parent);
      }
      self.index.headers.insert(h.hash(), h.clone());
    }
    Ok(cut)
  }

  /// A cut peers have at `height` on every chain, or at the lowest height
  /// of their cut: its headers checked on their own and as a cut, and
  /// stored with their payloads.
  fn root(&mut self, height: Option<u64>) -> Result<Cut, FollowError> {
    let mut last = FollowError::NoPeer;
    let picked = self.peers.lock().pick(NetworkId::Cut, POLLED);
    for info in picked {
      match self.root_from(&info, height) {
        Ok(cut) => {
          self.peers.lock().succeeded(&info.address, now());
          return Ok(cut);
        },
        Err(FollowError::Store(e)) => return Err(FollowError::Store(e)),
        Err(e) => last = e,
      }
    }
    Err(last)
  }

  fn root_from(&mut self, info: &PeerInfo, height: Option<u64>) -> Result<Cut, FollowError> {
    let height = match height {
      Some(h) => h,
      None => self
        .with_peer(info, |p| p.cut(None))?
        .min_height()
        .ok_or_else(|| FollowError::Unexpected {
          peer: info.to_string(),
          what: "an empty cut".to_owned(),
        })?,
    };
    let chains = u64::from(self.version.graph_at(height).order());
    let offer = self.with_peer(info, |p| p.cut(Some(height * chains)))?;
    if offer.instance != self.version.name || offer.hashes.values().any(|(h, _)| *h != height) {
      return Err(FollowError::Unexpected {
        peer: info.to_string(),
        what: format!("no cut at height {height}"),
      });
    }
    let now = now();
    let mut headers = BTreeMap::new();
    for (&chain, &(_, hash)) in &offer.hashes {
      let header = if let Some(h) = self.store.known_header(&hash)? {
        h
      } else {
        let h = self
          .with_peer(info, |p| p.branch(chain, &[], hash, Some(height), Some(height)))?
          .into_iter()
          .find(|h| h.hash() == hash)
          .ok_or_else(|| FollowError::Missing {
            peer: info.to_string(),
            what: format!("header {hash}"),
          })?;
        validate_intrinsic(&self.versions, now, &h, hash).map_err(|error| FollowError::Invalid { hash, error })?;
        h
      };
      headers.insert(chain, header);
    }
    let cut = Cut::new(&self.versions, headers)?;
    let ordered: Vec<BlockHeader> = cut.headers().values().cloned().collect();
    self.store_blocks(info, &ordered)?;
    Ok(cut)
  }

  /// Runs `f` on the peer, connecting first if need be; a failure counts
  /// against the peer.
  fn with_peer<T>(
    &mut self,
    info: &PeerInfo,
    f: impl FnOnce(&mut D::Peer) -> Result<T, RestError>,
  ) -> Result<T, FollowError> {
    let peer_error = |error| FollowError::Peer {
      peer: info.to_string(),
      error,
    };
    let mut peer = match self.open.remove(&info.address) {
      Some(p) => p,
      None => self.dial.dial(info).map_err(peer_error)?,
    };
    let result = f(&mut peer);
    self.open.insert(info.address.clone(), peer);
    result.map_err(|error| {
      self.peers.lock().failed(&info.address);
      peer_error(error)
    })
  }
}

/// `wanted` from one peer, a request per chain.
fn fetch(
  peer: &mut impl Peer,
  wanted: &[(ChainId, u64, PayloadHash)],
) -> Result<BTreeMap<PayloadHash, PayloadWithOutputs>, RestError> {
  let mut by_chain: BTreeMap<ChainId, Vec<(u64, PayloadHash)>> = BTreeMap::new();
  for &(chain, height, hash) in wanted {
    by_chain.entry(chain).or_default().push((height, hash));
  }
  let mut found = BTreeMap::new();
  for (chain, wanted) in &by_chain {
    found.extend(peer.payloads(*chain, wanted)?);
  }
  Ok(found)
}

/// The Minimal payloads of `wanted` from one peer, a request per chain.
fn fetch_minimal(
  peer: &mut impl Peer,
  wanted: &[(ChainId, u64, PayloadHash)],
) -> Result<BTreeMap<PayloadHash, MinimalPayload>, RestError> {
  let mut by_chain: BTreeMap<ChainId, Vec<(u64, PayloadHash)>> = BTreeMap::new();
  for &(chain, height, hash) in wanted {
    by_chain.entry(chain).or_default().push((height, hash));
  }
  let mut found = BTreeMap::new();
  for (chain, wanted) in &by_chain {
    found.extend(peer.minimal_payloads(*chain, wanted)?);
  }
  Ok(found)
}

/// The EVM payloads of `wanted` from one peer, keyed by their computed
/// Chainweb payload hash so a mismatched peer response is ignored. A
/// payload whose body is not the one its header commits to fails the
/// request: the peer sent it in place of the block's.
fn fetch_evm(
  peer: &mut impl Peer,
  wanted: &[(ChainId, u64, PayloadHash)],
) -> Result<BTreeMap<PayloadHash, EvmPayload>, RestError> {
  let mut by_chain: BTreeMap<ChainId, Vec<(u64, PayloadHash)>> = BTreeMap::new();
  for &(chain, height, hash) in wanted {
    by_chain.entry(chain).or_default().push((height, hash));
  }
  let mut found = BTreeMap::new();
  for (chain, reqs) in &by_chain {
    for text in peer.evm_payloads(*chain, reqs)? {
      let payload = EvmPayload::from_json(&text).map_err(|e| RestError::Malformed {
        url: format!("chain/{chain}/payload"),
        what: e.to_string(),
      })?;
      let hash = payload.payload_hash();
      if !reqs.iter().any(|(_, w)| *w == hash) {
        continue;
      }
      payload.verify_body().map_err(|e| RestError::Malformed {
        url: format!("chain/{chain}/payload/{hash}"),
        what: e.to_string(),
      })?;
      found.insert(hash, payload);
    }
  }
  Ok(found)
}

fn min_height(cut: &Cut) -> u64 {
  cut.headers().values().map(BlockHeader::height).min().unwrap_or(0)
}

/// The clock header validation judges creation times against, in
/// microseconds since the POSIX epoch.
fn now() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

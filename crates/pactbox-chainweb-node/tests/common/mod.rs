//! In-process peers for tests: each serves the headers and payloads it
//! has and a cut, counting what it is asked.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use pactbox_chainweb_evm::EvmPayload;
use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_payload::{MinimalPayload, PayloadHash, PayloadWithOutputs};
use pactbox_chainweb_sync::{CutHashes, Dial, HostAddress, NetworkId, Peer, PeerInfo, Requests, RestError};
use pactbox_chainweb_version::ChainId;

/// What a peer has: headers, payloads, and its cut.
#[derive(Default)]
pub(crate) struct Chainweb {
  pub(crate) instance: String,
  pub(crate) headers: BTreeMap<BlockHash, BlockHeader>,
  pub(crate) payloads: BTreeMap<PayloadHash, PayloadWithOutputs>,
  pub(crate) minimal: BTreeMap<PayloadHash, MinimalPayload>,
  pub(crate) evm: BTreeMap<PayloadHash, EvmPayload>,
  pub(crate) tip: BTreeMap<ChainId, BlockHash>,
}

impl Chainweb {
  fn ancestor(&self, hash: BlockHash, height: u64) -> Option<&BlockHeader> {
    let mut h = self.headers.get(&hash)?;
    while h.height() > height {
      h = self.headers.get(&h.parent())?;
    }
    Some(h)
  }

  fn ancestors(&self, hash: BlockHash) -> BTreeSet<BlockHash> {
    let mut out = BTreeSet::new();
    let mut next = self.headers.get(&hash);
    while let Some(h) = next {
      out.insert(h.hash());
      next = self.headers.get(&h.parent());
    }
    out
  }
}

#[derive(Default)]
pub(crate) struct Counts {
  pub(crate) cut: u64,
  pub(crate) branch: u64,
  pub(crate) payloads: u64,
}

pub(crate) struct FakePeer {
  web: Arc<Mutex<Chainweb>>,
  counts: Arc<Mutex<Counts>>,
  requests: Requests,
}

impl Peer for FakePeer {
  fn cut(&mut self, max_height: Option<u64>) -> Result<CutHashes, RestError> {
    self.requests.sent += 1;
    self.counts.lock().unwrap_or_else(PoisonError::into_inner).cut += 1;
    let web = self.web.lock().unwrap_or_else(PoisonError::into_inner);
    let chains = web.tip.len() as u64;
    let level = max_height.map_or(u64::MAX, |m| m / chains);
    let hashes = web
      .tip
      .iter()
      .map(|(c, tip)| {
        let h = web
          .ancestor(*tip, level)
          .ok_or_else(|| RestError::Http(format!("no header below {tip}")))?;
        Ok((*c, (h.height(), h.hash())))
      })
      .collect::<Result<BTreeMap<ChainId, (u64, BlockHash)>, RestError>>()?;
    let headers: Vec<&BlockHeader> = hashes.values().map(|(_, hash)| &web.headers[hash]).collect();
    Ok(CutHashes::of(headers, &web.instance, None))
  }

  fn branch(
    &mut self,
    _chain: ChainId,
    lower: &[BlockHash],
    upper: BlockHash,
    min: Option<u64>,
    max: Option<u64>,
  ) -> Result<Vec<BlockHeader>, RestError> {
    self.requests.sent += 1;
    self.counts.lock().unwrap_or_else(PoisonError::into_inner).branch += 1;
    let web = self.web.lock().unwrap_or_else(PoisonError::into_inner);
    let below: BTreeSet<BlockHash> = lower.iter().flat_map(|l| web.ancestors(*l)).collect();
    let mut out = Vec::new();
    let mut next = web.headers.get(&upper);
    while let Some(h) = next.filter(|h| !below.contains(&h.hash())) {
      if min.is_none_or(|m| h.height() >= m) && max.is_none_or(|m| h.height() <= m) {
        out.push(h.clone());
      }
      next = web.headers.get(&h.parent());
    }
    out.reverse();
    Ok(out)
  }

  fn payloads(
    &mut self,
    _chain: ChainId,
    wanted: &[(u64, PayloadHash)],
  ) -> Result<BTreeMap<PayloadHash, PayloadWithOutputs>, RestError> {
    self.requests.sent += wanted.len() as u64;
    self.counts.lock().unwrap_or_else(PoisonError::into_inner).payloads += wanted.len() as u64;
    let web = self.web.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(
      wanted
        .iter()
        .filter_map(|(_, p)| web.payloads.get(p).map(|x| (*p, x.clone())))
        .collect(),
    )
  }

  fn minimal_payloads(
    &mut self,
    _chain: ChainId,
    wanted: &[(u64, PayloadHash)],
  ) -> Result<BTreeMap<PayloadHash, MinimalPayload>, RestError> {
    self.requests.sent += 1;
    self.counts.lock().unwrap_or_else(PoisonError::into_inner).payloads += wanted.len() as u64;
    let web = self.web.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(
      wanted
        .iter()
        .filter_map(|(h, p)| web.minimal.get(p).filter(|m| m.height == *h).map(|m| (*p, m.clone())))
        .collect(),
    )
  }

  fn evm_payloads(&mut self, _chain: ChainId, wanted: &[(u64, PayloadHash)]) -> Result<Vec<String>, RestError> {
    self.requests.sent += 1;
    self.counts.lock().unwrap_or_else(PoisonError::into_inner).payloads += wanted.len() as u64;
    let web = self.web.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(
      wanted
        .iter()
        .filter_map(|(_, p)| web.evm.get(p).map(EvmPayload::to_json))
        .collect(),
    )
  }

  fn peers(&mut self, _network: NetworkId) -> Result<Vec<PeerInfo>, RestError> {
    self.requests.sent += 1;
    Ok(Vec::new())
  }

  fn put_peer(&mut self, _network: NetworkId, _peer: &PeerInfo) -> Result<(), RestError> {
    self.requests.sent += 1;
    Ok(())
  }

  fn put_cut(&mut self, _cut: &CutHashes) -> Result<(), RestError> {
    self.requests.sent += 1;
    Ok(())
  }

  fn requests(&self) -> Requests {
    self.requests
  }
}

/// In-process peers by address.
#[derive(Clone, Default)]
pub(crate) struct FakeNet(BTreeMap<HostAddress, Shared>);

/// A peer's data and the count of what it was asked, shared by every
/// connection to it.
type Shared = (Arc<Mutex<Chainweb>>, Arc<Mutex<Counts>>);

impl FakeNet {
  pub(crate) fn add(&mut self, name: &str, web: Chainweb) -> (PeerInfo, Arc<Mutex<Chainweb>>, Arc<Mutex<Counts>>) {
    let info = PeerInfo {
      id: None,
      address: HostAddress {
        hostname: name.to_owned(),
        port: 443,
      },
    };
    let web = Arc::new(Mutex::new(web));
    let counts = Arc::new(Mutex::new(Counts::default()));
    self
      .0
      .insert(info.address.clone(), (Arc::clone(&web), Arc::clone(&counts)));
    (info, web, counts)
  }
}

impl Dial for FakeNet {
  type Peer = FakePeer;

  fn dial(&self, peer: &PeerInfo) -> Result<FakePeer, RestError> {
    let (web, counts) = self
      .0
      .get(&peer.address)
      .ok_or_else(|| RestError::Http(format!("no peer at {}", peer.address)))?;
    Ok(FakePeer {
      web: Arc::clone(web),
      counts: Arc::clone(counts),
      requests: Requests::default(),
    })
  }

  fn probe(&self, peer: &PeerInfo, _network: NetworkId) -> Result<(), String> {
    if self.0.contains_key(&peer.address) {
      Ok(())
    } else {
      Err(format!("no peer at {}", peer.address))
    }
  }

  /// Every in-process peer sees the node at the loopback address.
  fn remote_host(&self, peer: &PeerInfo) -> Result<String, String> {
    if self.0.contains_key(&peer.address) {
      Ok("127.0.0.1".to_owned())
    } else {
      Err(format!("no peer at {}", peer.address))
    }
  }
}

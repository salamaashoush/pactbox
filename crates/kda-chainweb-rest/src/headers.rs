//! What Chainweb's REST API reports about a backend's blocks: the current
//! cut, and pages of a chain's headers.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_chainweb_version::ChainId;
use kda_pact_crypto::{encode_base64url, sha512_256};
use kda_pact_value::json::string;

use crate::backend::{Backend, Internal};

/// Most headers a page holds, and the default.
pub const HEADER_PAGE_LIMIT: usize = 360;
/// Most bounds a branch query takes on each side.
pub const BRANCH_BOUNDS_LIMIT: usize = 32;

/// How a header is written into a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderEncoding {
  /// The base64url string of the binary header.
  Binary,
  /// `ObjectEncoded BlockHeader`.
  Object,
}

/// Where a page starts: at a header, or after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
  Inclusive(BlockHash),
  Exclusive(BlockHash),
}

impl Next {
  /// Chainweb's `next` parameter, `inclusive:<hash>` or `exclusive:<hash>`.
  ///
  /// # Errors
  ///
  /// Chainweb's text for a parameter it cannot read.
  pub fn parse(text: &str) -> Result<Self, String> {
    let Some((kind, hash)) = text.split_once(':') else {
      return Err(format!("missing ':' in next item: \"{text}\"."));
    };
    let hash = BlockHash::parse(hash).ok_or_else(|| format!("unrecognized next item: \"{text}\"."))?;
    match kind {
      "inclusive" => Ok(Self::Inclusive(hash)),
      "exclusive" => Ok(Self::Exclusive(hash)),
      _ => Err(format!("unrecognized next item: \"{text}\".")),
    }
  }

  fn to_text(self) -> String {
    match self {
      Self::Inclusive(h) => format!("inclusive:{h}"),
      Self::Exclusive(h) => format!("exclusive:{h}"),
    }
  }
}

/// A page of headers with the cursor of the next one.
pub struct Page {
  pub items: Vec<BlockHeader>,
  pub next: Option<Next>,
}

impl Page {
  /// `{"limit": <items>, "items": [...], "next": ...}`; the limit is the
  /// number of items the page holds.
  #[must_use]
  pub fn to_json(&self, encoding: HeaderEncoding, version: &str) -> String {
    let mut out = String::from("{\"limit\":");
    out.push_str(&self.items.len().to_string());
    out.push_str(",\"items\":[");
    for (i, h) in self.items.iter().enumerate() {
      if i > 0 {
        out.push(',');
      }
      out.push_str(&match encoding {
        HeaderEncoding::Binary => h.to_json(),
        HeaderEncoding::Object => h.to_object_json(version),
      });
    }
    out.push_str("],\"next\":");
    match self.next {
      Some(n) => string(&mut out, &n.to_text()),
      None => out.push_str("null"),
    }
    out.push('}');
    out
  }
}

/// Bounds on header heights.
#[derive(Clone, Copy, Debug, Default)]
pub struct Heights {
  pub min: Option<u64>,
  pub max: Option<u64>,
}

impl Heights {
  fn contains(self, h: u64) -> bool {
    self.min.is_none_or(|m| h >= m) && self.max.is_none_or(|m| h <= m)
  }
}

fn effective(limit: Option<usize>) -> usize {
  limit.map_or(HEADER_PAGE_LIMIT, |l| l.min(HEADER_PAGE_LIMIT))
}

/// Why a page could not be made.
pub enum PageError {
  /// A header the query names that the chain does not have.
  Unknown(BlockHash),
  Internal(Internal),
}

impl From<Internal> for PageError {
  fn from(e: Internal) -> Self {
    Self::Internal(e)
  }
}

/// `GET /cut`: each chain's head, the cut's height and weight (each
/// summed over the chains), and its id, the SHA-512/256 of the heads'
/// hashes in chain order. `max_height` is a cut height, which caps each
/// chain at that height over the number of chains.
///
/// # Errors
///
/// The backend failing.
pub fn cut_json(backend: &dyn Backend, max_height: Option<u64>) -> Result<String, Internal> {
  let mut heads = backend.heads()?;
  let order = u64::try_from(heads.len()).unwrap_or(u64::MAX);
  if let Some(cap) = max_height.map(|m| m / order.max(1)) {
    for head in &mut heads {
      if head.height() > cap
        && let Some(h) = backend.on_branch(head.chain(), cap)?
      {
        *head = h;
      }
    }
  }
  let mut out = String::from("{\"hashes\":{");
  let mut weight = [0u8; 32];
  let mut height = 0u64;
  let mut ids = Vec::with_capacity(heads.len() * 32);
  for (i, h) in heads.iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    string(&mut out, &h.chain().to_string());
    out.push_str(":{\"height\":");
    out.push_str(&h.height().to_string());
    out.push_str(",\"hash\":");
    string(&mut out, &h.hash().to_string());
    out.push('}');
    weight = add_le(&weight, &h.fields().weight);
    height += h.height();
    ids.extend_from_slice(&h.hash().0);
  }
  out.push_str("},\"origin\":null,\"weight\":");
  string(&mut out, &encode_base64url(&weight));
  out.push_str(",\"height\":");
  out.push_str(&height.to_string());
  out.push_str(",\"instance\":");
  string(&mut out, &backend.version().name);
  out.push_str(",\"id\":");
  string(&mut out, &encode_base64url(&sha512_256(&[&ids])));
  out.push('}');
  Ok(out)
}

fn add_le(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
  let mut out = [0u8; 32];
  let mut carry = 0u16;
  for i in 0..32 {
    let sum = u16::from(a[i]) + u16::from(b[i]) + carry;
    out[i] = (sum & 0xff) as u8;
    carry = sum >> 8;
  }
  out
}

fn known(backend: &dyn Backend, chain: ChainId, hash: BlockHash) -> Result<BlockHeader, PageError> {
  backend.header(chain, &hash)?.ok_or(PageError::Unknown(hash))
}

/// `GET /header`: the chain's headers in ascending height (and hash)
/// from `next`, or from the lowest, within `heights`. Without more to
/// come, the cursor names the last header exclusively, so a later page
/// continues after it.
///
/// # Errors
///
/// `next` naming no header of the chain, or the backend failing.
pub fn headers(
  backend: &dyn Backend,
  chain: ChainId,
  limit: Option<usize>,
  next: Option<Next>,
  heights: Heights,
) -> Result<Page, PageError> {
  let floor = Bound::Included((heights.min.unwrap_or(0), BlockHash([0; 32])));
  let from = match next {
    None => floor,
    Some(Next::Inclusive(h)) => Bound::Included((known(backend, chain, h)?.height(), h)),
    Some(Next::Exclusive(h)) => Bound::Excluded((known(backend, chain, h)?.height(), h)),
  };
  let from = match (from, floor) {
    (Bound::Included(a) | Bound::Excluded(a), Bound::Included(f)) if f > a => floor,
    _ => from,
  };
  let limit = effective(limit);
  let mut items = backend.headers_from(chain, from, heights.max, limit.saturating_add(1))?;
  let next = if items.len() > limit {
    items.pop().map(|h| Next::Inclusive(h.hash()))
  } else {
    items.last().map(|h| Next::Exclusive(h.hash()))
  };
  Ok(Page { items, next })
}

/// `POST /header/branch`: the headers that are ancestors of an upper
/// bound (inclusive) and of no lower bound, from the highest down, within
/// `heights`. With `next`, the walk starts there instead. Unknown lower
/// bounds are ignored.
///
/// # Errors
///
/// The first upper bound or `next` that names no header of the chain, or
/// the backend failing.
pub fn branch(
  backend: &dyn Backend,
  chain: ChainId,
  limit: Option<usize>,
  next: Option<Next>,
  heights: Heights,
  lower: &[BlockHash],
  upper: &[BlockHash],
) -> Result<Page, PageError> {
  let mut frontier: BTreeMap<(u64, BlockHash), BlockHeader> = BTreeMap::new();
  for h in upper {
    let header = known(backend, chain, *h)?;
    frontier.insert((header.height(), *h), header);
  }
  match next {
    None => {},
    Some(Next::Inclusive(h)) => {
      let header = known(backend, chain, h)?;
      frontier = BTreeMap::from([((header.height(), h), header)]);
    },
    Some(Next::Exclusive(h)) => {
      let header = known(backend, chain, h)?;
      frontier.clear();
      if let Some(parent) = backend.header(chain, &header.parent())? {
        frontier.insert((parent.height(), parent.hash()), parent);
      }
    },
  }
  let mut excluded: BTreeMap<(u64, BlockHash), BlockHeader> = BTreeMap::new();
  for h in lower {
    if let Some(header) = backend.header(chain, h)? {
      excluded.insert((header.height(), *h), header);
    }
  }
  let mut excluded_hashes: BTreeSet<BlockHash> = BTreeSet::new();
  let limit = effective(limit);
  let mut items = Vec::new();
  while let Some(((height, hash), header)) = frontier.pop_last() {
    if heights.min.is_some_and(|m| height < m) {
      break;
    }
    // The lower bounds' ancestors, walked down to this height.
    while let Some(entry) = excluded.last_entry()
      && entry.key().0 >= height
    {
      let header = entry.remove();
      excluded_hashes.insert(header.hash());
      if let Some(parent) = backend.header(chain, &header.parent())? {
        excluded.insert((parent.height(), parent.hash()), parent);
      }
    }
    if excluded_hashes.contains(&hash) {
      continue;
    }
    if heights.contains(height) {
      if items.len() == limit {
        return Ok(Page {
          items,
          next: Some(Next::Inclusive(hash)),
        });
      }
      items.push(header.clone());
    }
    if let Some(parent) = backend.header(chain, &header.parent())? {
      frontier.insert((parent.height(), parent.hash()), parent);
    }
  }
  Ok(Page { items, next: None })
}

//! What Chainweb's REST API reports about a backend's blocks: the current
//! cut, and pages of a chain's headers.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_sync::CutHashes;
use pactbox_chainweb_version::ChainId;
use pactbox_chainweb_version::hash_map::xor_salted_order;
use pactbox_value::json::string;
use pactbox_value::show;

use crate::backend::{Backend, Internal};

/// What an API serves of a chain's blocks: the most a page holds (and
/// the default), the most bounds a branch query takes on each side, and
/// whether it offers headers as objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeaderLimits {
  pub entries: usize,
  pub bounds: usize,
  pub object_encoding: bool,
}

/// The service API's headers (`defaultEntryLimit`, `defaultBoundsLimit`).
pub const SERVICE_HEADERS: HeaderLimits = HeaderLimits {
  entries: 360,
  bounds: 32,
  object_encoding: true,
};

/// The service API's block hashes (`defaultKeyLimit`).
pub const SERVICE_HASHES: HeaderLimits = HeaderLimits {
  entries: 4096,
  bounds: 32,
  object_encoding: false,
};

/// The service API's blocks, headers with their payloads.
pub const SERVICE_BLOCKS: HeaderLimits = HeaderLimits {
  entries: 360,
  bounds: 32,
  object_encoding: false,
};

/// The P2P API's headers (`p2pEntryLimit`, `p2pBoundsLimit`).
pub const P2P_HEADERS: HeaderLimits = HeaderLimits {
  entries: 20,
  bounds: 4,
  object_encoding: false,
};

/// How a block is written into a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderEncoding {
  /// The base64url string of the binary header.
  Binary,
  /// `ObjectEncoded BlockHeader`.
  Object,
  /// The block hash.
  Hash,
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
  /// Chainweb's text for a parameter it cannot read: the `show` of its
  /// `TextFormatException`.
  pub fn parse(text: &str) -> Result<Self, String> {
    let refuse = |message: String| format!("TextFormatException {}", show::string(&message));
    let Some((kind, hash)) = text.split_once(':') else {
      return Err(refuse(format!("missing ':' in next item: \"{text}\".")));
    };
    let hash = BlockHash::parse(hash).ok_or_else(|| refuse(format!("unrecognized next item: \"{text}\".")))?;
    match kind {
      "inclusive" => Ok(Self::Inclusive(hash)),
      "exclusive" => Ok(Self::Exclusive(hash)),
      _ => Err(refuse(format!("unrecognized next item: \"{text}\"."))),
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
    self.write(|out, h| match encoding {
      HeaderEncoding::Binary => out.push_str(&h.to_json()),
      HeaderEncoding::Object => out.push_str(&h.to_object_json(version)),
      HeaderEncoding::Hash => string(out, &h.hash().to_string()),
    })
  }

  /// The page with each header written by `item`.
  pub fn write(&self, mut item: impl FnMut(&mut String, &BlockHeader)) -> String {
    let mut out = String::from("{\"limit\":");
    out.push_str(&self.items.len().to_string());
    out.push_str(",\"items\":[");
    for (i, h) in self.items.iter().enumerate() {
      if i > 0 {
        out.push(',');
      }
      item(&mut out, h);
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

/// A page asked for: at most `limit` headers (never more than `max`, the
/// API's), from `next`, within `heights`.
#[derive(Clone, Copy, Debug)]
pub struct PageQuery {
  pub max: usize,
  pub limit: Option<usize>,
  pub next: Option<Next>,
  pub heights: Heights,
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

impl PageQuery {
  fn limit(&self) -> usize {
    self.limit.map_or(self.max, |l| l.min(self.max))
  }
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

/// `GET /cut`: each chain's head, with the cut's height, weight and id
/// ([`CutHashes::of`]). `max_height` is a cut height, which caps each chain
/// at that height over the number of chains.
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
        && let Some(h) = match backend.on_branch(head.chain(), cap)? {
          Some(h) => Some(h),
          None => ancestor(backend, head, cap)?,
        }
      {
        *head = h;
      }
    }
  }
  Ok(CutHashes::of(&heads, &backend.version().name, None).to_json())
}

/// The ancestor of `header` at `height`, walking parents, for a height
/// below where the backend's branch index starts (a chain started from a
/// snapshot keeps the headers below it).
fn ancestor(backend: &dyn Backend, header: &BlockHeader, height: u64) -> Result<Option<BlockHeader>, Internal> {
  let mut at = header.clone();
  while at.height() > height {
    match backend.header(at.chain(), &at.parent())? {
      Some(parent) => at = parent,
      None => return Ok(None),
    }
  }
  Ok(Some(at))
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
pub fn headers(backend: &dyn Backend, chain: ChainId, query: PageQuery) -> Result<Page, PageError> {
  let PageQuery { next, heights, .. } = query;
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
  let limit = query.limit();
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
  query: PageQuery,
  lower: &[BlockHash],
  upper: &[BlockHash],
) -> Result<Page, PageError> {
  let PageQuery { next, heights, .. } = query;
  let mut frontier: BTreeMap<(u64, BlockHash), BlockHeader> = BTreeMap::new();
  // The upper bounds are a `HashSet`, checked in its order.
  let mut upper = upper.to_vec();
  upper.sort_by_key(|h| {
    let mut word = [0; 8];
    word.copy_from_slice(&h.0[..8]);
    xor_salted_order(u64::from_le_bytes(word))
  });
  for h in &upper {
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
  let limit = query.limit();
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

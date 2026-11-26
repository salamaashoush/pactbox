//! What Chainweb's REST API reports about a network's blocks: the current
//! cut, and pages of a chain's headers.

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_pact_crypto::{encode_base64url, sha512_256};
use kda_pact_value::json::string;

use crate::network::Network;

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
pub struct Page<'a> {
  pub items: Vec<&'a BlockHeader>,
  pub next: Option<Next>,
}

impl Page<'_> {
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

impl Network {
  /// `GET /cut`: each chain's head, the cut's height and weight (each
  /// summed over the chains), and its id, the SHA-512/256 of the heads'
  /// hashes in chain order. `max_height` is a cut height, which caps each
  /// chain at that height over the number of chains.
  #[must_use]
  pub fn cut_json(&self, max_height: Option<u64>) -> String {
    let order = u64::try_from(self.chains().len()).unwrap_or(u64::MAX);
    let cap = max_height.map(|m| m / order.max(1));
    let heads: Vec<&BlockHeader> = self
      .chains()
      .iter()
      .map(|c| {
        let h = cap.map_or(c.height(), |cap| cap.min(c.height()));
        c.block(h).map_or(&c.head().header, |b| &b.header)
      })
      .collect();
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
    string(&mut out, &self.version().name);
    out.push_str(",\"id\":");
    string(&mut out, &encode_base64url(&sha512_256(&[&ids])));
    out.push('}');
    out
  }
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

impl crate::chain::Chain {
  /// `GET /header`: the chain's headers in ascending height from `next`
  /// (or genesis), within `heights`. Without more to come, the cursor
  /// names the last header exclusively, so a later page continues after
  /// it. `None` if `next` names no header of the chain.
  #[must_use]
  pub fn headers(&self, limit: Option<usize>, next: Option<Next>, heights: Heights) -> Option<Page<'_>> {
    let start = match next {
      None => 0,
      Some(Next::Inclusive(h)) => self.block_by_hash(&h)?.header.height(),
      Some(Next::Exclusive(h)) => self.block_by_hash(&h)?.header.height() + 1,
    };
    let limit = effective(limit);
    let mut matching = self
      .blocks()
      .iter()
      .map(|b| &b.header)
      .filter(|h| h.height() >= start && heights.contains(h.height()));
    let items: Vec<&BlockHeader> = matching.by_ref().take(limit).collect();
    let next = match matching.next() {
      Some(h) => Some(Next::Inclusive(h.hash())),
      None => items.last().map(|h| Next::Exclusive(h.hash())),
    };
    Some(Page { items, next })
  }

  /// `POST /header/branch`: the headers that are ancestors of an upper
  /// bound (inclusive) and of no lower bound, from the highest down,
  /// within `heights`. On one chain without forks that is every header
  /// above the highest lower bound up to the highest upper bound. Unknown
  /// lower bounds are ignored; the first unknown upper bound is returned
  /// as the error.
  ///
  /// # Errors
  ///
  /// The first upper bound or `next` that names no header of the chain.
  pub fn branch(
    &self,
    limit: Option<usize>,
    next: Option<Next>,
    heights: Heights,
    lower: &[BlockHash],
    upper: &[BlockHash],
  ) -> Result<Page<'_>, BlockHash> {
    let mut top: Option<u64> = None;
    for h in upper {
      let height = self.block_by_hash(h).ok_or(*h)?.header.height();
      top = Some(top.map_or(height, |t| t.max(height)));
    }
    let floor = lower
      .iter()
      .filter_map(|h| self.block_by_hash(h))
      .map(|b| b.header.height() + 1)
      .max()
      .unwrap_or(0);
    let top = match next {
      None => top,
      Some(Next::Inclusive(h)) => Some(self.block_by_hash(&h).ok_or(h)?.header.height()),
      Some(Next::Exclusive(h)) => self.block_by_hash(&h).ok_or(h)?.header.height().checked_sub(1),
    };
    let Some(top) = top else {
      return Ok(Page {
        items: Vec::new(),
        next: None,
      });
    };
    let limit = effective(limit);
    let mut matching = (floor..=top)
      .rev()
      .filter_map(|h| self.block(h))
      .map(|b| &b.header)
      .filter(|h| heights.contains(h.height()));
    let items: Vec<&BlockHeader> = matching.by_ref().take(limit).collect();
    let next = matching.next().map(|h| Next::Inclusive(h.hash()));
    Ok(Page { items, next })
  }
}

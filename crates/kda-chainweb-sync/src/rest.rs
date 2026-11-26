//! A node's REST API as a block source: the cut for each chain's head,
//! `POST header/branch` for a page of the head's ancestors, and `POST
//! payload/outputs/batch` for their payloads, each request paced by
//! [`Pacer`].

use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, Instant, SystemTime};

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use kda_chainweb_version::ChainId;
use kda_pact_crypto::decode_base64url;
use kda_pact_value::json::{Json, array, string};

use crate::pacer::{Observed, Pacer};
use crate::stream::{BlockSource, SourcedBlock};

/// The most entries a node returns in a page (`defaultEntryLimit`).
pub const PAGE_LIMIT: usize = 360;
/// How many times a refused request is sent again before giving up.
const ATTEMPTS: u32 = 8;

#[derive(Debug)]
pub enum RestError {
  Http(String),
  /// A response other than success or a refusal for rate.
  Status {
    url: String,
    status: u16,
    body: String,
  },
  /// Still refused after every attempt.
  Throttled(String),
  /// A response that is not what the endpoint returns.
  Malformed {
    url: String,
    what: String,
  },
  /// A payload the node did not return.
  MissingPayload(PayloadHash),
}

impl fmt::Display for RestError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Http(e) => write!(f, "{e}"),
      Self::Status { url, status, body } => write!(f, "{url}: {status} {body}"),
      Self::Throttled(url) => write!(f, "{url}: still throttled after {ATTEMPTS} attempts"),
      Self::Malformed { url, what } => write!(f, "{url}: {what}"),
      Self::MissingPayload(h) => write!(f, "the node did not return payload {h}"),
    }
  }
}

impl std::error::Error for RestError {}

/// A node's service API, `<url>/chainweb/0.0/<version>`.
pub struct RestSource {
  agent: ureq::Agent,
  base: String,
  pacer: Pacer,
  /// Each chain's head as the last cut reported it.
  heads: BTreeMap<ChainId, (u64, BlockHash)>,
}

impl RestSource {
  /// A source reading `version`'s chains from the node at `url`.
  #[must_use]
  pub fn new(url: &str, version: &str) -> Self {
    let agent = ureq::Agent::config_builder()
      .http_status_as_error(false)
      .timeout_global(Some(Duration::from_secs(60)))
      .build()
      .into();
    Self {
      agent,
      base: format!("{}/chainweb/0.0/{version}", url.trim_end_matches('/')),
      pacer: Pacer::new(),
      heads: BTreeMap::new(),
    }
  }

  fn request(&mut self, path: &str, body: Option<&str>) -> Result<String, RestError> {
    let url = format!("{}/{path}", self.base);
    for _ in 0..ATTEMPTS {
      std::thread::sleep(self.pacer.delay(Instant::now()));
      self.pacer.sent(Instant::now());
      let sent = match body {
        None => self.agent.get(&url).header("accept", "application/json").call(),
        Some(b) => self
          .agent
          .post(&url)
          .header("accept", "application/json")
          .header("content-type", "application/json")
          .send(b),
      };
      let mut response = sent.map_err(|e| RestError::Http(format!("{url}: {e}")))?;
      let status = response.status().as_u16();
      let unix_now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
      let headers = response.headers();
      let observed = Observed::read(
        status,
        |name| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned),
        unix_now,
      );
      self.pacer.observe(Instant::now(), observed);
      if observed.refused {
        continue;
      }
      let text = response
        .body_mut()
        .read_to_string()
        .map_err(|e| RestError::Http(format!("{url}: {e}")))?;
      if !(200..300).contains(&status) {
        return Err(RestError::Status {
          url,
          status,
          body: text,
        });
      }
      return Ok(text);
    }
    Err(RestError::Throttled(url))
  }

  /// The node's cut: each chain's head height and hash.
  ///
  /// # Errors
  ///
  /// The request failing or a response that is not a cut.
  pub fn cut(&mut self) -> Result<BTreeMap<ChainId, (u64, BlockHash)>, RestError> {
    self.refresh_cut()?;
    Ok(self.heads.clone())
  }

  /// Every header the node has on `chain` at heights `min` to `max`,
  /// orphans included, in the order the node lists them: `GET header`,
  /// paged.
  ///
  /// # Errors
  ///
  /// A request failing or a response that is not a page of headers.
  pub fn headers(&mut self, chain: ChainId, min: u64, max: u64) -> Result<Vec<BlockHeader>, RestError> {
    let mut out = Vec::new();
    let mut next: Option<String> = None;
    loop {
      let mut path = format!("chain/{chain}/header?minheight={min}&maxheight={max}&limit={PAGE_LIMIT}");
      if let Some(n) = &next {
        path.push_str("&next=");
        path.push_str(n);
      }
      let text = self.request(&path, None)?;
      let malformed = || RestError::Malformed {
        url: path.clone(),
        what: "not a page of headers".to_owned(),
      };
      out.extend(parse_header_page(&text).ok_or_else(malformed)?);
      next = Json::parse(&text)
        .ok_or_else(malformed)?
        .get("next")
        .and_then(Json::as_str)
        .map(str::to_owned);
      if next.is_none() {
        return Ok(out);
      }
    }
  }

  fn refresh_cut(&mut self) -> Result<(), RestError> {
    let text = self.request("cut", None)?;
    self.heads = parse_cut(&text).ok_or_else(|| RestError::Malformed {
      url: format!("{}/cut", self.base),
      what: "not a cut".to_owned(),
    })?;
    Ok(())
  }
}

impl BlockSource for RestSource {
  type Error = RestError;

  fn blocks(&mut self, chain: ChainId, after: u64, limit: usize) -> Result<Vec<SourcedBlock>, RestError> {
    if self.heads.get(&chain).is_none_or(|(h, _)| *h <= after) {
      self.refresh_cut()?;
    }
    let Some(&(head_height, head)) = self.heads.get(&chain).filter(|(h, _)| *h > after) else {
      return Ok(Vec::new());
    };
    let limit = limit.clamp(1, PAGE_LIMIT);
    let top = head_height.min(after.saturating_add(limit as u64));
    let path = format!(
      "chain/{chain}/header/branch?minheight={}&maxheight={top}&limit={limit}",
      after + 1
    );
    let text = self.request(&path, Some(&branch_body(head)))?;
    let malformed = |what: &str| RestError::Malformed {
      url: path.clone(),
      what: what.to_owned(),
    };
    let mut headers = parse_header_page(&text).ok_or_else(|| malformed("not a page of headers"))?;
    headers.sort_by_key(BlockHeader::height);
    if headers.is_empty() {
      return Ok(Vec::new());
    }
    // A node's P2P API batches no payloads (`p2pPayloadBatchLimit` is 0);
    // what the batch leaves out is fetched one by one.
    let path = format!("chain/{chain}/payload/outputs/batch");
    let mut payloads = match self.request(&path, Some(&batch_body(&headers))) {
      Ok(text) => parse_payload_batch(&text).ok_or_else(|| RestError::Malformed {
        url: path.clone(),
        what: "not a list of payloads".to_owned(),
      })?,
      Err(RestError::Status { status: 404, .. }) => BTreeMap::new(),
      Err(e) => return Err(e),
    };
    let mut blocks = Vec::with_capacity(headers.len());
    for h in headers {
      let hash = h.payload_hash();
      let payload = if let Some(p) = payloads.remove(&hash) {
        p
      } else {
        let path = format!("chain/{chain}/payload/{hash}/outputs?height={}", h.height());
        let text = self.request(&path, None)?;
        PayloadWithOutputs::parse(&text).map_err(|e| RestError::Malformed {
          url: path,
          what: e.to_string(),
        })?
      };
      if payload.payload.hash != hash {
        return Err(RestError::MissingPayload(hash));
      }
      blocks.push((h, payload));
    }
    Ok(blocks)
  }
}

/// `GET cut`: each chain's head height and hash.
#[must_use]
pub fn parse_cut(text: &str) -> Option<BTreeMap<ChainId, (u64, BlockHash)>> {
  let json = Json::parse(text)?;
  let Json::Object(hashes) = json.get("hashes")? else {
    return None;
  };
  hashes
    .iter()
    .map(|(chain, entry)| {
      let height = match entry.get("height")? {
        Json::Number(n) => n.parse().ok()?,
        _ => return None,
      };
      let hash = BlockHash::parse(entry.get("hash")?.as_str()?)?;
      Some((chain.parse().ok()?, (height, hash)))
    })
    .collect()
}

/// A page of headers, each the base64url of its binary encoding, decoded
/// and checked against the hash it carries.
#[must_use]
pub fn parse_header_page(text: &str) -> Option<Vec<BlockHeader>> {
  let json = Json::parse(text)?;
  json
    .get("items")?
    .as_array()?
    .iter()
    .map(|item| {
      let bytes = decode_base64url(item.as_str()?.as_bytes()).ok()?;
      let (header, carried) = BlockHeader::decode(&bytes)?;
      (header.hash() == carried).then_some(header)
    })
    .collect()
}

/// A batch of payloads with outputs, by payload hash; each checked
/// against the hashes it carries.
#[must_use]
pub fn parse_payload_batch(text: &str) -> Option<BTreeMap<PayloadHash, PayloadWithOutputs>> {
  let json = Json::parse(text)?;
  json
    .as_array()?
    .iter()
    .map(|p| {
      let payload = PayloadWithOutputs::from_json(p).ok()?;
      Some((payload.payload.hash, payload))
    })
    .collect()
}

fn branch_body(upper: BlockHash) -> String {
  let mut out = String::from("{\"lower\":[],\"upper\":[");
  string(&mut out, &upper.to_string());
  out.push_str("]}");
  out
}

fn batch_body(headers: &[BlockHeader]) -> String {
  let mut out = String::from("{\"heights\":");
  array(&mut out, headers, |out, h| out.push_str(&h.height().to_string()));
  out.push_str(",\"hashes\":");
  array(&mut out, headers, |out, h| string(out, &h.payload_hash().to_string()));
  out.push('}');
  out
}

#[cfg(test)]
mod tests {
  use kda_chainweb_data::genesis_payload;
  use kda_chainweb_header::genesis_header;
  use kda_chainweb_version::ChainwebVersion;
  use kda_pact_crypto::encode_base64url;

  use super::*;

  #[test]
  fn reads_a_nodes_responses() {
    let v = ChainwebVersion::mainnet01();
    let payload = genesis_payload(&v, ChainId(3)).expect("recorded").expect("valid");
    let header = genesis_header(&v, ChainId(3), payload.payload.hash).expect("header");

    let cut = format!(
      "{{\"hashes\":{{\"3\":{{\"height\":0,\"hash\":\"{}\"}}}},\"origin\":null,\"weight\":\"AAAA\",\"height\":0,\"instance\":\"mainnet01\",\"id\":\"x\"}}",
      header.hash()
    );
    assert_eq!(
      parse_cut(&cut),
      Some(BTreeMap::from([(ChainId(3), (0, header.hash()))]))
    );

    let page = format!(
      "{{\"limit\":1,\"items\":[\"{}\"],\"next\":null}}",
      encode_base64url(&header.encode())
    );
    assert_eq!(parse_header_page(&page), Some(vec![header.clone()]));
    let mut forged = header.encode();
    forged[8] ^= 1;
    let page = format!(
      "{{\"limit\":1,\"items\":[\"{}\"],\"next\":null}}",
      encode_base64url(&forged)
    );
    assert_eq!(parse_header_page(&page), None);

    let batch = format!("[{}]", payload.to_json());
    let parsed = parse_payload_batch(&batch).expect("a batch");
    assert_eq!(parsed.get(&header.payload_hash()), Some(&payload));

    assert_eq!(
      batch_body(std::slice::from_ref(&header)),
      format!("{{\"heights\":[0],\"hashes\":[\"{}\"]}}", header.payload_hash())
    );
    assert_eq!(
      branch_body(header.hash()),
      format!("{{\"lower\":[],\"upper\":[\"{}\"]}}", header.hash())
    );
  }
}

//! A node's REST API: the cut, the peers it knows, `POST header/branch`
//! and `GET header` for headers, and `POST payload/outputs/batch` and `GET
//! payload/<hash>/outputs` for payloads, each request paced by [`Pacer`].
//! The P2P API and the service API share these endpoints; the P2P API
//! pages 20 headers at a time and batches no payloads. [`RestSource`] is a
//! node's API as a block source.

use std::collections::BTreeMap;
use std::fmt::{self, Write};
use std::time::{Duration, Instant, SystemTime};

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use kda_chainweb_version::ChainId;
use kda_pact_crypto::decode_base64url;
use kda_pact_value::json::{Json, array, string};

use crate::cut::CutHashes;
use crate::pacer::{Observed, Pacer};
use crate::peer::{NetworkId, PeerInfo, parse_peer_page};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
  Get,
  Post,
  Put,
}

/// What a node's API has been sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Requests {
  pub sent: u64,
  /// Refused for their rate, then sent again.
  pub refused: u64,
}

/// A node's REST API, `<url>/chainweb/0.0/<version>`: the endpoints the
/// P2P and service APIs share, each request paced by [`Pacer`].
pub struct NodeApi {
  agent: ureq::Agent,
  base: String,
  pacer: Pacer,
  requests: Requests,
  /// The node answered a payload batch with 404, as a P2P API does
  /// (`p2pPayloadBatchLimit` is 0), so payloads are fetched one by one.
  no_batches: bool,
}

impl NodeApi {
  /// The node at `url`, through ureq's own TLS, paced by what it says.
  #[must_use]
  pub fn new(url: &str, version: &str) -> Self {
    let agent = ureq::Agent::config_builder()
      .http_status_as_error(false)
      .timeout_global(Some(Duration::from_secs(60)))
      .build()
      .into();
    Self::with_agent(agent, url, version, Pacer::new())
  }

  #[must_use]
  pub fn with_agent(agent: ureq::Agent, url: &str, version: &str, pacer: Pacer) -> Self {
    Self {
      agent,
      base: format!("{}/chainweb/0.0/{version}", url.trim_end_matches('/')),
      pacer,
      requests: Requests::default(),
      no_batches: false,
    }
  }

  #[must_use]
  pub fn requests(&self) -> Requests {
    self.requests
  }

  fn request(&mut self, path: &str, body: Option<&str>) -> Result<String, RestError> {
    match body {
      None => self.call(Method::Get, path, None),
      Some(b) => self.call(Method::Post, path, Some(b)),
    }
  }

  /// A request to `<version>/<path>`, paced, sent again while the node
  /// refuses it for its rate; the body of the answer.
  ///
  /// # Errors
  ///
  /// The request failing, still refused after every attempt, or answered
  /// with a status other than success.
  pub fn call(&mut self, method: Method, path: &str, body: Option<&str>) -> Result<String, RestError> {
    let url = format!("{}/{path}", self.base);
    for _ in 0..ATTEMPTS {
      std::thread::sleep(self.pacer.delay(Instant::now()));
      self.pacer.sent(Instant::now());
      self.requests.sent += 1;
      let json = "application/json";
      let sent = match (method, body) {
        (Method::Get, _) => self.agent.get(&url).header("accept", json).call(),
        (Method::Post, b) => self
          .agent
          .post(&url)
          .header("accept", json)
          .header("content-type", json)
          .send(b.unwrap_or("")),
        (Method::Put, b) => self
          .agent
          .put(&url)
          .header("accept", json)
          .header("content-type", json)
          .send(b.unwrap_or("")),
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
        self.requests.refused += 1;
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

  /// `GET cut`, limited to the cut height `max_height` (Chainweb's
  /// `maxheight`: the node answers with its cut's ancestor at that cut
  /// height divided by the number of chains on every chain above it).
  ///
  /// # Errors
  ///
  /// The request failing or a response that is not a cut.
  pub fn cut(&mut self, max_height: Option<u64>) -> Result<CutHashes, RestError> {
    let path = match max_height {
      Some(h) => format!("cut?maxheight={h}"),
      None => "cut".to_owned(),
    };
    let text = self.request(&path, None)?;
    CutHashes::parse(&text).ok_or_else(|| RestError::Malformed {
      url: path,
      what: "not a cut".to_owned(),
    })
  }

  /// `PUT cut`: offers the node a cut, which names the peer it comes from.
  ///
  /// # Errors
  ///
  /// The request failing or the node refusing the cut.
  pub fn put_cut(&mut self, cut: &CutHashes) -> Result<(), RestError> {
    self.call(Method::Put, "cut", Some(&cut.to_json())).map(drop)
  }

  /// `PUT <network>/peer`: tells the node of a peer on a P2P network.
  ///
  /// # Errors
  ///
  /// The request failing or the node refusing the peer.
  pub fn put_peer(&mut self, network: NetworkId, peer: &PeerInfo) -> Result<(), RestError> {
    self
      .call(Method::Put, &format!("{}/peer", network.path()), Some(&peer.to_json()))
      .map(drop)
  }

  /// `GET <network>/peer`: the peers the node knows on a P2P network.
  ///
  /// # Errors
  ///
  /// The request failing or a response that is not a page of peers.
  pub fn peers(&mut self, network: NetworkId) -> Result<Vec<PeerInfo>, RestError> {
    let path = format!("{}/peer", network.path());
    let text = self.request(&path, None)?;
    parse_peer_page(&text).ok_or_else(|| RestError::Malformed {
      url: path,
      what: "not a page of peers".to_owned(),
    })
  }

  /// Every header the node has on `chain` at heights `min` to `max`,
  /// orphans included, in the order the node lists them: `GET header`,
  /// paged.
  ///
  /// # Errors
  ///
  /// A request failing or a response that is not a page of headers.
  pub fn headers(&mut self, chain: ChainId, min: u64, max: u64) -> Result<Vec<BlockHeader>, RestError> {
    self.pages(&format!("chain/{chain}/header?minheight={min}&maxheight={max}"), None)
  }

  /// `POST header/branch`, every page: the headers that are ancestors of
  /// one of `upper` (inclusive) and of none of `lower`, between heights
  /// `min` and `max`, ascending by height.
  ///
  /// # Errors
  ///
  /// A request failing or a response that is not a page of headers.
  pub fn branch(
    &mut self,
    chain: ChainId,
    lower: &[BlockHash],
    upper: &[BlockHash],
    min: Option<u64>,
    max: Option<u64>,
  ) -> Result<Vec<BlockHeader>, RestError> {
    let mut path = format!("chain/{chain}/header/branch");
    let mut sep = '?';
    for (name, bound) in [("minheight", min), ("maxheight", max)] {
      if let Some(bound) = bound {
        write!(path, "{sep}{name}={bound}").ok();
        sep = '&';
      }
    }
    let mut headers = self.pages(&path, Some(&branch_body(lower, upper)))?;
    headers.sort_by_key(BlockHeader::height);
    Ok(headers)
  }

  fn pages(&mut self, path: &str, body: Option<&str>) -> Result<Vec<BlockHeader>, RestError> {
    let mut out = Vec::new();
    let mut next: Option<String> = None;
    loop {
      let mut page = path.to_owned();
      page.push(if path.contains('?') { '&' } else { '?' });
      write!(page, "limit={PAGE_LIMIT}").ok();
      if let Some(n) = &next {
        page.push_str("&next=");
        page.push_str(n);
      }
      let text = self.request(&page, body)?;
      let malformed = || RestError::Malformed {
        url: page.clone(),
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

  /// The payloads with outputs of blocks on `chain`, by payload hash:
  /// `POST payload/outputs/batch`, then `GET payload/<hash>/outputs` for
  /// each the batch left out. Each is keyed by the hash its contents
  /// hash to, so a payload the node did not have, or answered with another
  /// one, is missing from the result.
  ///
  /// # Errors
  ///
  /// A request failing, other than for a payload the node does not have,
  /// or a response that is not a payload.
  pub fn payloads(
    &mut self,
    chain: ChainId,
    wanted: &[(u64, PayloadHash)],
  ) -> Result<BTreeMap<PayloadHash, PayloadWithOutputs>, RestError> {
    let mut found = BTreeMap::new();
    if wanted.is_empty() {
      return Ok(found);
    }
    if !self.no_batches {
      let path = format!("chain/{chain}/payload/outputs/batch");
      match self.request(&path, Some(&batch_body(wanted))) {
        Ok(text) => {
          found = parse_payload_batch(&text).ok_or_else(|| RestError::Malformed {
            url: path.clone(),
            what: "not a list of payloads".to_owned(),
          })?;
        },
        Err(RestError::Status { status: 404, .. }) => self.no_batches = true,
        Err(e) => return Err(e),
      }
    }
    for (height, hash) in wanted {
      if found.contains_key(hash) {
        continue;
      }
      let path = format!("chain/{chain}/payload/{hash}/outputs?height={height}");
      let text = match self.request(&path, None) {
        Ok(text) => text,
        Err(RestError::Status { status: 404, .. }) => continue,
        Err(e) => return Err(e),
      };
      let payload = PayloadWithOutputs::parse(&text).map_err(|e| RestError::Malformed {
        url: path,
        what: e.to_string(),
      })?;
      found.insert(payload.payload.hash, payload);
    }
    Ok(found)
  }
}

/// A node's REST API as a block source.
pub struct RestSource {
  api: NodeApi,
  /// Each chain's head as the last cut reported it.
  heads: BTreeMap<ChainId, (u64, BlockHash)>,
}

impl RestSource {
  /// A source reading `version`'s chains from the node at `url`.
  #[must_use]
  pub fn new(url: &str, version: &str) -> Self {
    Self::over(NodeApi::new(url, version))
  }

  /// A source reading from a node's API already set up, such as a peer
  /// dialled over its P2P API.
  #[must_use]
  pub fn over(api: NodeApi) -> Self {
    Self {
      api,
      heads: BTreeMap::new(),
    }
  }

  /// The node's API, for what a block source does not cover.
  pub fn api(&mut self) -> &mut NodeApi {
    &mut self.api
  }

  /// The node's cut: each chain's head height and hash.
  ///
  /// # Errors
  ///
  /// The request failing or a response that is not a cut.
  pub fn cut(&mut self) -> Result<BTreeMap<ChainId, (u64, BlockHash)>, RestError> {
    self.heads = self.api.cut(None)?.hashes;
    Ok(self.heads.clone())
  }
}

impl BlockSource for RestSource {
  type Error = RestError;

  fn blocks(&mut self, chain: ChainId, after: u64, limit: usize) -> Result<Vec<SourcedBlock>, RestError> {
    if self.heads.get(&chain).is_none_or(|(h, _)| *h <= after) {
      self.cut()?;
    }
    let Some(&(head_height, head)) = self.heads.get(&chain).filter(|(h, _)| *h > after) else {
      return Ok(Vec::new());
    };
    let top = head_height.min(after.saturating_add(limit.max(1) as u64));
    let headers = self.api.branch(chain, &[], &[head], Some(after + 1), Some(top))?;
    let wanted: Vec<(u64, PayloadHash)> = headers.iter().map(|h| (h.height(), h.payload_hash())).collect();
    let mut payloads = self.api.payloads(chain, &wanted)?;
    headers
      .into_iter()
      .map(|h| {
        let payload = payloads
          .remove(&h.payload_hash())
          .ok_or(RestError::MissingPayload(h.payload_hash()))?;
        Ok((h, payload))
      })
      .collect()
  }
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

fn branch_body(lower: &[BlockHash], upper: &[BlockHash]) -> String {
  let mut out = String::from("{\"lower\":");
  array(&mut out, lower, |out, h| string(out, &h.to_string()));
  out.push_str(",\"upper\":");
  array(&mut out, upper, |out, h| string(out, &h.to_string()));
  out.push('}');
  out
}

fn batch_body(wanted: &[(u64, PayloadHash)]) -> String {
  let mut out = String::from("{\"heights\":");
  array(&mut out, wanted, |out, (h, _)| out.push_str(&h.to_string()));
  out.push_str(",\"hashes\":");
  array(&mut out, wanted, |out, (_, p)| string(out, &p.to_string()));
  out.push('}');
  out
}

#[cfg(test)]
mod tests {
  use kda_chainweb_genesis::genesis_payload;
  use kda_chainweb_header::genesis_header;
  use kda_chainweb_version::ChainwebVersion;
  use kda_pact_crypto::encode_base64url;

  use super::*;

  #[test]
  fn reads_a_nodes_responses() {
    let v = ChainwebVersion::mainnet01();
    let payload = genesis_payload(&v, ChainId(3)).expect("recorded").expect("valid");
    let header = genesis_header(&v, ChainId(3), payload.payload.hash).expect("header");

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
      batch_body(&[(0, header.payload_hash())]),
      format!("{{\"heights\":[0],\"hashes\":[\"{}\"]}}", header.payload_hash())
    );
    assert_eq!(
      branch_body(&[header.parent()], &[header.hash()]),
      format!(
        "{{\"lower\":[\"{}\"],\"upper\":[\"{}\"]}}",
        header.parent(),
        header.hash()
      )
    );
  }
}

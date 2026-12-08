//! A node's REST API: the cut, the peers it knows, `POST header/branch`
//! and `GET header` for headers, and `POST payload/outputs/batch` and `GET
//! payload/<hash>/outputs` for payloads, each request paced by [`Pacer`].
//! The P2P API and the service API share these endpoints; the P2P API
//! pages 20 headers at a time and batches no payloads. [`RestSource`] is a
//! node's API as a block source.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::Duration;

use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_payload::{MinimalPayload, PayloadHash, PayloadWithOutputs};
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::decode_base64url;
use pactbox_value::json::{Json, array, string};

use crate::call::{Call, Fetch, Method, Requests, RestError, Step};
use crate::cut::CutHashes;
use crate::pacer::{Pacer, monotonic_ms, unix_seconds};
use crate::peer::{NetworkId, PeerInfo, parse_peer_page};
use crate::route::{Route, api_url};
use crate::stream::{BlockSource, SourcedBlock};

/// The most entries a node returns in a page (`defaultEntryLimit`).
pub const PAGE_LIMIT: usize = 360;
/// Maximum HTTP response body read from a peer (16 MiB).
const MAX_RESPONSE_BODY: u64 = 16 * 1024 * 1024;
/// Maximum pages fetched in a single `pages()` loop before rejecting a peer.
const MAX_HEADER_PAGES: usize = 10_000;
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
      base: api_url(url, version),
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
    let mut call = Call::new(method, format!("{}/{path}", self.base), body.map(str::to_owned));
    let result = loop {
      match call.next(&mut self.pacer, monotonic_ms()) {
        Step::Wait(ms) => std::thread::sleep(Duration::from_millis(ms)),
        Step::Fetch(fetch) => self.fetch(&mut call, &fetch),
        Step::Done(result) => break result,
      }
    };
    let requests = call.requests();
    self.requests.sent += requests.sent;
    self.requests.refused += requests.refused;
    result
  }

  fn fetch(&mut self, call: &mut Call, fetch: &Fetch) {
    fn headers<B>(mut request: ureq::RequestBuilder<B>, fetch: &Fetch) -> ureq::RequestBuilder<B> {
      for (name, value) in fetch.headers() {
        request = request.header(*name, *value);
      }
      request
    }
    let body = fetch.body.as_deref().unwrap_or_default();
    let sent = match fetch.method {
      Method::Get => headers(self.agent.get(&fetch.url), fetch).call(),
      Method::Post => headers(self.agent.post(&fetch.url), fetch).send(body),
      Method::Put => headers(self.agent.put(&fetch.url), fetch).send(body),
    };
    let mut response = match sent {
      Ok(response) => response,
      Err(e) => return call.fail(e),
    };
    let (now, unix) = (monotonic_ms(), unix_seconds());
    let status = response.status().as_u16();
    let text = response
      .body_mut()
      .with_config()
      .limit(MAX_RESPONSE_BODY)
      .read_to_string()
      .map_err(|e| e.to_string());
    let headers = response.headers();
    call.answer(
      &mut self.pacer,
      now,
      unix,
      status,
      |name| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned),
      text,
    );
  }

  /// `GET cut`, limited to the cut height `max_height` (Chainweb's
  /// `maxheight`: the node answers with its cut's ancestor at that cut
  /// height divided by the number of chains on every chain above it).
  ///
  /// # Errors
  ///
  /// The request failing or a response that is not a cut.
  pub fn cut(&mut self, max_height: Option<u64>) -> Result<CutHashes, RestError> {
    let path = Route::Cut(max_height).path();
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
    self
      .call(Method::Put, &Route::Cut(None).path(), Some(&cut.to_json()))
      .map(drop)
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
    let mut seen_cursors = std::collections::BTreeSet::new();
    for _ in 0..MAX_HEADER_PAGES {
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
      match &next {
        None => return Ok(out),
        Some(cursor) => {
          if !seen_cursors.insert(cursor.clone()) {
            return Err(RestError::Malformed {
              url: page,
              what: format!("repeating pagination cursor {cursor:?}"),
            });
          }
        },
      }
    }
    Err(RestError::Malformed {
      url: path.to_owned(),
      what: format!("header pagination exceeded {MAX_HEADER_PAGES} pages"),
    })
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

impl NodeApi {
  /// The Minimal payloads the node has of `wanted`, by height and hash,
  /// through the Chainweb Revolution branch's payload batch, a page at a
  /// time, then one by one for any a batch left out. Each is keyed by the
  /// hash its contents hash to, so a payload the node did not have, or
  /// answered with another one, is missing from the result.
  ///
  /// # Errors
  ///
  /// A request failing, other than for a payload the node does not have,
  /// or a response that is not a Minimal payload.
  pub fn minimal_payloads(
    &mut self,
    chain: ChainId,
    wanted: &[(u64, PayloadHash)],
  ) -> Result<BTreeMap<PayloadHash, MinimalPayload>, RestError> {
    let mut found = BTreeMap::new();
    let path = format!("chain/{chain}/payload/batch");
    for page in wanted.chunks(MINIMAL_BATCH) {
      let text = match self.request(&path, Some(&ranked_body(page))) {
        Ok(text) => text,
        Err(RestError::Status { status: 404, .. }) => break,
        Err(e) => return Err(e),
      };
      let malformed = |what: &str| RestError::Malformed {
        url: path.clone(),
        what: what.to_owned(),
      };
      let json = Json::parse(&text).ok_or_else(|| malformed("not JSON"))?;
      for item in json.as_array().ok_or_else(|| malformed("not a list of payloads"))? {
        let payload = MinimalPayload::from_json(&item.to_text()).map_err(|e| malformed(&e.to_string()))?;
        found.insert(payload.hash(), payload);
      }
    }
    for (height, hash) in wanted {
      if found.contains_key(hash) {
        continue;
      }
      let path = format!("chain/{chain}/height/{height}/payload/{hash}");
      let text = match self.request(&path, None) {
        Ok(text) => text,
        Err(RestError::Status { status: 404, .. }) => continue,
        Err(e) => return Err(e),
      };
      let payload = MinimalPayload::from_json(&text).map_err(|e| RestError::Malformed {
        url: path,
        what: e.to_string(),
      })?;
      found.insert(payload.hash(), payload);
    }
    found.retain(|hash, _| wanted.iter().any(|(_, w)| w == hash));
    Ok(found)
  }

  /// Raw JSON representations of EVM payloads the node has of `wanted`,
  /// fetched via `POST chain/<c>/payload/batch` (up to 20 per page) and
  /// falling back to `GET chain/<c>/height/<h>/payload/<hash>` when a page
  /// returns 404 or fewer items than requested.
  ///
  /// # Errors
  ///
  /// A request failing other than 404, or a malformed JSON batch response.
  pub fn evm_payloads(&mut self, chain: ChainId, wanted: &[(u64, PayloadHash)]) -> Result<Vec<String>, RestError> {
    let mut found = Vec::new();
    let path = format!("chain/{chain}/payload/batch");
    let mut fallback = Vec::new();
    for page in wanted.chunks(MINIMAL_BATCH) {
      match self.request(&path, Some(&ranked_body(page))) {
        Ok(text) => {
          let malformed = |what: &str| RestError::Malformed {
            url: path.clone(),
            what: what.to_owned(),
          };
          let json = Json::parse(&text).ok_or_else(|| malformed("not JSON"))?;
          let items = json.as_array().ok_or_else(|| malformed("not a list of payloads"))?;
          for item in items {
            found.push(item.to_text());
          }
          if items.len() < page.len() {
            fallback.extend_from_slice(page);
          }
        },
        Err(RestError::Status { status: 404, .. }) => {
          fallback.extend_from_slice(page);
        },
        Err(e) => return Err(e),
      }
    }
    for (height, hash) in fallback {
      let path = format!("chain/{chain}/height/{height}/payload/{hash}");
      match self.request(&path, None) {
        Ok(text) => found.push(text),
        Err(RestError::Status { status: 404, .. }) => {},
        Err(e) => return Err(e),
      }
    }
    Ok(found)
  }
}

/// The most payloads a Chainweb Revolution node answers a batch with.
const MINIMAL_BATCH: usize = 20;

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

/// The Chainweb Revolution branch's payload batch body.
fn ranked_body(wanted: &[(u64, PayloadHash)]) -> String {
  let mut out = String::new();
  array(&mut out, wanted, |out, (h, p)| {
    out.push_str("{\"height\":");
    out.push_str(&h.to_string());
    out.push_str(",\"hash\":");
    string(out, &p.to_string());
    out.push('}');
  });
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
  use pactbox_chainweb_genesis::genesis_payload;
  use pactbox_chainweb_header::genesis_header;
  use pactbox_chainweb_version::ChainwebVersion;
  use pactbox_crypto::encode_base64url;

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
      ranked_body(&[(0, header.payload_hash())]),
      format!("[{{\"height\":0,\"hash\":\"{}\"}}]", header.payload_hash())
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

//! A node's mining API as a miner uses it: `/info` for the network and
//! its chains, then `mining/work`, `mining/solved` and the
//! `mining/updates` event stream under `/chainweb/0.0/<network>`. Work
//! and solutions are paced by what the node says of its rate
//! ([`Pacer`]); the update stream is held open without a timeout.

use std::fmt;
use std::io::{BufRead, BufReader, Read};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use pactbox_chainweb_header::{Work, WorkHeader, encode_chain};
use pactbox_chainweb_sync::{Observed, Pacer, api_url, info_url, monotonic_ms, unix_seconds};
use pactbox_chainweb_version::ChainId;
use pactbox_value::json::Json;
use ureq::Agent;
use ureq::tls::TlsConfig;

#[derive(Debug)]
pub enum ClientError {
  Http(String),
  /// A response other than success.
  Status {
    url: String,
    status: u16,
    body: String,
  },
  Malformed {
    url: String,
    what: String,
  },
}

impl fmt::Display for ClientError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Http(e) => f.write_str(e),
      Self::Status { url, status, body } => write!(f, "{url}: {status} {body}"),
      Self::Malformed { url, what } => write!(f, "{url}: {what}"),
    }
  }
}

impl std::error::Error for ClientError {}

/// What `/info` says of the node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
  pub version: String,
  pub chains: u64,
  /// Whether the node runs a Chainweb Revolution network (bodyless
  /// `GET mining/work`).
  pub revolution: bool,
}

/// How to reach a node.
#[derive(Clone, Debug)]
pub struct Connection {
  /// `host:port`.
  pub node: String,
  pub tls: bool,
  /// Accept any certificate the node presents.
  pub insecure: bool,
  /// The longest a request other than the update stream may take.
  pub timeout: Duration,
}

pub struct Client {
  agent: Agent,
  origin: String,
  /// `<origin>/chainweb/0.0/<network>`, once the network is known.
  base: String,
  revolution: bool,
  pacer: Mutex<Pacer>,
}

impl Client {
  #[must_use]
  pub fn new(c: &Connection) -> Self {
    let agent: Agent = Agent::config_builder()
      .http_status_as_error(false)
      .timeout_global(Some(c.timeout))
      .tls_config(TlsConfig::builder().disable_verification(c.insecure).build())
      .build()
      .into();
    let scheme = if c.tls { "https" } else { "http" };
    let origin = format!("{scheme}://{}", c.node);
    Self {
      agent,
      base: origin.clone(),
      origin,
      revolution: false,
      pacer: Mutex::new(Pacer::new()),
    }
  }

  /// `GET /info`, which also tells the client the network's name.
  ///
  /// # Errors
  ///
  /// The request failing or an answer without the network or its chains.
  pub fn info(&mut self) -> Result<Info, ClientError> {
    let url = info_url(&self.origin);
    let body = self.send(&url, Request::Get, None)?;
    let malformed = |what: &str| ClientError::Malformed {
      url: url.clone(),
      what: what.to_owned(),
    };
    let json = std::str::from_utf8(&body)
      .ok()
      .and_then(Json::parse)
      .ok_or_else(|| malformed("not JSON"))?;
    let version = json
      .get("nodeVersion")
      .and_then(Json::as_str)
      .ok_or_else(|| malformed("failed to parse chainweb version from node info"))?
      .to_owned();
    let chains = match json.get("nodeNumberOfChains") {
      Some(Json::Number(n)) => n.split('.').next().and_then(|n| n.parse().ok()),
      _ => None,
    }
    .ok_or_else(|| malformed("failed to parse chain count from node info"))?;
    let revolution = json.get("nodePayloadProviders").is_some();
    self.base = api_url(&self.origin, &version);
    self.revolution = revolution;
    Ok(Info {
      version,
      chains,
      revolution,
    })
  }

  /// `GET mining/work` for `miner`, a miner's JSON (omitted on Revolution
  /// nodes, where miner identities live in provider configuration).
  ///
  /// # Errors
  ///
  /// The request failing or an answer that is not work.
  pub fn work(&self, miner: &str) -> Result<WorkHeader, ClientError> {
    self.work_on(miner, None)
  }

  /// `GET mining/work`, optionally requesting work on `chain` (`?chain=<id>`).
  ///
  /// # Errors
  ///
  /// The request failing or an answer that is not work.
  pub fn work_on(&self, miner: &str, chain: Option<ChainId>) -> Result<WorkHeader, ClientError> {
    let url = match chain {
      Some(c) => format!("{}/mining/work?chain={}", self.base, c.0),
      None => format!("{}/mining/work", self.base),
    };
    let body = if self.revolution || miner.is_empty() {
      self.send(&url, Request::Get, None)?
    } else {
      self.send(&url, Request::Work, Some(miner.as_bytes()))?
    };
    WorkHeader::decode(&body).ok_or_else(|| ClientError::Malformed {
      url,
      what: format!("failed to decode work: {} bytes", body.len()),
    })
  }

  /// `POST mining/solved`.
  ///
  /// # Errors
  ///
  /// The request failing.
  pub fn solved(&self, work: &Work) -> Result<(), ClientError> {
    let url = format!("{}/mining/solved", self.base);
    self.send(&url, Request::Solved, Some(work.as_bytes())).map(|_| ())
  }

  /// `mining/updates` for `chain`: the stream, read until it closes.
  ///
  /// # Errors
  ///
  /// The request failing.
  pub fn updates(&self, chain: ChainId) -> Result<Updates, ClientError> {
    let url = format!("{}/mining/updates", self.base);
    let response = self
      .agent
      .get(&url)
      .config()
      .timeout_global(None)
      .build()
      .force_send_body()
      .send(&encode_chain(chain)[..])
      .map_err(|e| ClientError::Http(format!("{url}: {e}")))?;
    let status = response.status().as_u16();
    let mut body = response.into_body().into_reader();
    if !(200..300).contains(&status) {
      let mut text = String::new();
      // The status is the error; the body only explains it.
      let _ = body.read_to_string(&mut text);
      return Err(ClientError::Status {
        url,
        status,
        body: text,
      });
    }
    Ok(Updates {
      lines: BufReader::new(Box::new(body)),
    })
  }

  fn send(&self, url: &str, request: Request, body: Option<&[u8]>) -> Result<Vec<u8>, ClientError> {
    let wait = self
      .pacer
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .delay(monotonic_ms());
    std::thread::sleep(wait);
    self
      .pacer
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .sent(monotonic_ms());
    let sent = match request {
      Request::Get => self.agent.get(url).call(),
      Request::Work => self
        .agent
        .get(url)
        .header("content-type", "application/json")
        .force_send_body()
        .send(body.unwrap_or_default()),
      Request::Solved => self.agent.post(url).send(body.unwrap_or_default()),
    };
    let mut response = sent.map_err(|e| ClientError::Http(format!("{url}: {e}")))?;
    let status = response.status().as_u16();
    let unix_now = unix_seconds();
    let headers = response.headers();
    let observed = Observed::read(
      status,
      |name| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned),
      unix_now,
    );
    self
      .pacer
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .observe(monotonic_ms(), observed);
    let bytes = response
      .body_mut()
      .read_to_vec()
      .map_err(|e| ClientError::Http(format!("{url}: {e}")))?;
    if !(200..300).contains(&status) {
      return Err(ClientError::Status {
        url: url.to_owned(),
        status,
        body: String::from_utf8_lossy(&bytes).into_owned(),
      });
    }
    Ok(bytes)
  }
}

#[derive(Clone, Copy)]
enum Request {
  Get,
  Work,
  Solved,
}

/// An update stream: server-sent events, each a block of `field: value`
/// lines ended by an empty line.
pub struct Updates {
  lines: BufReader<Box<dyn Read + Send>>,
}

impl Updates {
  /// Waits for the next event; `None` once the stream closes.
  ///
  /// # Errors
  ///
  /// The connection failing.
  pub fn next_event(&mut self) -> Result<Option<String>, ClientError> {
    let mut name = None;
    let mut fields = false;
    loop {
      let mut line = String::new();
      let n = self
        .lines
        .read_line(&mut line)
        .map_err(|e| ClientError::Http(e.to_string()))?;
      if n == 0 {
        return Ok(None);
      }
      let line = line.trim_end_matches(['\r', '\n']);
      if line.is_empty() {
        if fields {
          return Ok(Some(name.unwrap_or_default()));
        }
        continue;
      }
      if line.starts_with(':') {
        continue;
      }
      let (field, value) = line.split_once(':').unwrap_or((line, ""));
      match field {
        "event" => {
          name = Some(value.trim_start().to_owned());
          fields = true;
        },
        "data" | "id" => fields = true,
        _ => {},
      }
    }
  }
}

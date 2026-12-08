//! Shadow mode: the node beside a reference chainweb-node, compared over
//! both service APIs. For every block both have on a chain the header
//! hashes and the payloads with their outputs must be equal; request keys
//! sampled from those blocks must `/poll` the same, and queries run with
//! `/local` at the same block must answer the same. A block the node's
//! Pact service refuses is a divergence too, reported with what the
//! reference recorded for it.

use std::collections::BTreeMap;
use std::fmt::{self, Write};
use std::path::{Path, PathBuf};

use pactbox_api::{ApiPublicMeta, ApiRequest, Command, LocalOptions, Payload, SigSchemes};
use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_mempool::Transaction;
use pactbox_chainweb_pact::{Difference, first_difference};
use pactbox_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use pactbox_chainweb_sync::{Method, NodeApi, RestError, Route};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_crypto::decode_base64url;
use pactbox_num::{Decimal, Integer};
use pactbox_value::Time;
use pactbox_value::json::Json;

use crate::serve::{Failure, Progress};

/// Blocks compared on a chain in one round, so that a node far behind the
/// reference catches up over several rounds rather than one long one.
const ROUND_BLOCKS: u64 = 1000;
/// Blocks below the reference's head before they are compared: the
/// network's tip reorganises, and a block the reference orphans there is
/// not one the node must have.
const CONFIRMATIONS: u64 = 6;

/// A `/local` query given to the shadow.
#[derive(Clone, Debug)]
pub struct Query {
  pub chain: ChainId,
  pub command: Command,
  /// Where it came from, for reports.
  pub origin: String,
}

impl Query {
  /// A query read from a file: a command's JSON (`.json`), as `pact -a -l`
  /// prints one, or a request YAML file, signed with its key pairs.
  ///
  /// # Errors
  ///
  /// An unreadable file, a malformed command or request, or a command
  /// whose payload names no chain.
  pub fn read(path: &Path) -> Result<Self, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let command = if path.extension().is_some_and(|e| e == "json") {
      Command::from_json(&text).map_err(|e| format!("{}: {e}", path.display()))?
    } else {
      let request = ApiRequest::from_yaml(&text).map_err(|e| format!("{}: {e}", path.display()))?;
      let dir = path.parent().unwrap_or(Path::new("."));
      request
        .signed_command(dir, now())
        .map_err(|e| format!("{}: {e}", path.display()))?
    };
    let payload = Payload::from_json(&command.cmd).map_err(|e| format!("{}: {e}", path.display()))?;
    let chain = payload.meta.chain_id.parse().map(ChainId).map_err(|_| {
      format!(
        "{}: chain id {:?} is not a chain",
        path.display(),
        payload.meta.chain_id
      )
    })?;
    Ok(Self {
      chain,
      command,
      origin: path.display().to_string(),
    })
  }
}

/// How the node and the reference differ.
#[derive(Clone, Debug)]
pub enum Divergence {
  /// The branches hold different blocks at a height both have.
  Header {
    chain: ChainId,
    height: u64,
    ours: Option<BlockHash>,
    reference: Option<BlockHash>,
  },
  /// A block both have whose payloads differ.
  Payload {
    chain: ChainId,
    height: u64,
    block: BlockHash,
    ours: Option<PayloadSummary>,
    reference: Option<PayloadSummary>,
    first: Option<Difference>,
  },
  /// A block the node's Pact service refused.
  Refused {
    chain: ChainId,
    failure: Failure,
    /// The block as the reference has it, when it has it.
    reference: Option<Box<(BlockHeader, PayloadWithOutputs)>>,
  },
  /// A `/poll` or `/local` answered differently.
  Response {
    chain: ChainId,
    request: String,
    body: String,
    ours: (u16, String),
    reference: (u16, String),
  },
}

/// A payload's hashes and the output where it differs from the other
/// side's.
#[derive(Clone, Debug)]
pub struct PayloadSummary {
  pub payload: PayloadHash,
  pub outputs: PayloadHash,
  /// The differing output, coinbase or transaction, with the request key
  /// of its transaction.
  pub differing: Option<(Option<String>, String)>,
}

impl PayloadSummary {
  fn of(p: &PayloadWithOutputs, first: Option<Difference>) -> Self {
    Self {
      payload: p.payload.hash,
      outputs: p.payload.outputs_hash,
      differing: first.map(|d| output_at(p, d)),
    }
  }
}

/// The output at `d` and its transaction's request key.
fn output_at(p: &PayloadWithOutputs, d: Difference) -> (Option<String>, String) {
  match d {
    Difference::Coinbase => (None, String::from_utf8_lossy(&p.outputs.coinbase).into_owned()),
    Difference::Output(i) => (
      p.transactions
        .transactions
        .get(i)
        .and_then(|t| Transaction::decode(t, SigSchemes::PostQuantum).ok())
        .map(|t| t.hash().to_text()),
      p.outputs
        .outputs
        .get(i)
        .map_or_else(|| "(none)".to_owned(), |o| String::from_utf8_lossy(o).into_owned()),
    ),
  }
}

fn hash_or_none<T: fmt::Display>(h: Option<&T>) -> String {
  h.map_or_else(|| "(none)".to_owned(), ToString::to_string)
}

fn difference_text(d: Option<Difference>) -> String {
  match d {
    None => "unknown".to_owned(),
    Some(Difference::Coinbase) => "the coinbase".to_owned(),
    Some(Difference::Output(i)) => format!("transaction {i}"),
  }
}

impl fmt::Display for PayloadSummary {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "payload {}, outputs {}", self.payload, self.outputs)?;
    if let Some((key, output)) = &self.differing {
      if let Some(key) = key {
        write!(f, "\n    request key {key}")?;
      }
      write!(f, "\n    output {output}")?;
    }
    Ok(())
  }
}

impl fmt::Display for Divergence {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Header {
        chain,
        height,
        ours,
        reference,
      } => write!(
        f,
        "chain {chain} height {height}: block {} here, {} on the reference",
        hash_or_none(ours.as_ref()),
        hash_or_none(reference.as_ref())
      ),
      Self::Payload {
        chain,
        height,
        block,
        ours,
        reference,
        first,
      } => write!(
        f,
        "chain {chain} height {height} block {block}: payloads differ, first at {}\n  here: {}\n  reference: {}",
        difference_text(*first),
        ours.as_ref().map_or_else(|| "(none)".to_owned(), ToString::to_string),
        reference
          .as_ref()
          .map_or_else(|| "(none)".to_owned(), ToString::to_string),
      ),
      Self::Refused {
        chain,
        failure,
        reference,
      } => {
        write!(f, "chain {chain}: Pact refused a block the reference has: {failure}")?;
        if let Some(r) = reference {
          let (header, payload) = &**r;
          write!(
            f,
            "\n  reference: height {} block {} payload {} outputs {}",
            header.height(),
            header.hash(),
            payload.payload.hash,
            payload.payload.outputs_hash
          )?;
          if let Some(d) = failure.difference {
            let (key, output) = output_at(payload, d);
            write!(f, "\n  first difference at {}", difference_text(Some(d)))?;
            if let Some(key) = key {
              write!(f, "\n    request key {key}")?;
            }
            write!(f, "\n    reference output {output}")?;
          }
        }
        Ok(())
      },
      Self::Response {
        chain,
        request,
        body,
        ours,
        reference,
      } => {
        write!(f, "chain {chain}: {request} answered differently")?;
        if let (Some(a), Some(b)) = (Json::parse(&ours.1), Json::parse(&reference.1)) {
          let mut path = String::new();
          if first_path(&a, &b, &mut path) {
            write!(f, ", first at {}", if path.is_empty() { "the top" } else { &path })?;
          }
        }
        write!(
          f,
          "\n  request: {body}\n  here ({}): {}\n  reference ({}): {}",
          ours.0, ours.1, reference.0, reference.1
        )
      },
    }
  }
}

/// Appends to `path` where `ours` and `theirs` first differ, in key
/// order; whether they do.
fn first_path(ours: &Json, theirs: &Json, path: &mut String) -> bool {
  match (ours, theirs) {
    (Json::Object(left), Json::Object(right)) => {
      let mut keys: Vec<&String> = left.keys().chain(right.keys()).collect();
      keys.sort();
      keys.dedup();
      keys
        .into_iter()
        .any(|key| step(left.get(key), right.get(key), path, |p| write!(p, ".{key}")))
    },
    (Json::Array(left), Json::Array(right)) => (0..left.len().max(right.len()))
      .any(|index| step(left.get(index), right.get(index), path, |p| write!(p, "[{index}]"))),
    _ => ours != theirs,
  }
}

/// One member of both documents: equal, or the path extended to it and
/// what differs below it.
fn step(
  ours: Option<&Json>,
  theirs: Option<&Json>,
  path: &mut String,
  name: impl FnOnce(&mut String) -> fmt::Result,
) -> bool {
  if ours == theirs {
    return false;
  }
  let _ = name(path);
  match (ours, theirs) {
    (Some(o), Some(t)) => first_path(o, t, path),
    _ => true,
  }
}

/// What the shadow has compared so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Compared {
  pub blocks: u64,
  pub polls: u64,
  pub locals: u64,
}

/// The node's service API beside the reference's.
pub struct Shadow {
  ours: NodeApi,
  reference: NodeApi,
  version: ChainwebVersion,
  /// The next height to compare on each chain.
  next: BTreeMap<ChainId, u64>,
  /// Request keys polled per chain and round.
  polls: usize,
  queries: Vec<Query>,
  /// A sender seen on each chain, whose account `/local` reads.
  senders: BTreeMap<ChainId, String>,
  compared: Compared,
}

/// A response's status and body.
type Answer = (u16, String);

/// The answer to a request, whatever its status, as both nodes must agree on
/// failures too.
fn answer(r: Result<String, RestError>) -> Result<Answer, RestError> {
  match r {
    Ok(body) => Ok((200, body)),
    Err(RestError::Status { status, body, .. }) => Ok((status, body)),
    Err(e) => Err(e),
  }
}

fn now() -> Time {
  let micros = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX));
  Time::from_posix_micros(micros)
}

impl Shadow {
  /// The node's API `ours` beside the reference's, compared from `from`,
  /// each chain's first height both should have.
  #[must_use]
  pub fn new(
    ours: NodeApi,
    reference: NodeApi,
    version: ChainwebVersion,
    from: BTreeMap<ChainId, u64>,
    polls: usize,
    queries: Vec<Query>,
  ) -> Self {
    Self {
      ours,
      reference,
      version,
      next: from,
      polls,
      queries,
      senders: BTreeMap::new(),
      compared: Compared::default(),
    }
  }

  #[must_use]
  pub fn compared(&self) -> Compared {
    self.compared
  }

  /// Whether every chain is compared up to `height`.
  #[must_use]
  pub fn reached(&self, height: u64) -> bool {
    self
      .version
      .graph
      .chains()
      .all(|c| self.next.get(&c).is_some_and(|n| *n > height))
  }

  /// The blocks Pact refused in `progress`, as divergences carrying the
  /// reference's block.
  pub fn refused(&mut self, progress: &Progress) -> Vec<Divergence> {
    progress
      .iter()
      .filter_map(|(chain, r)| r.as_ref().err().map(|f| (*chain, f)))
      .filter(|(_, f)| f.refused.is_some())
      .map(|(chain, failure)| Divergence::Refused {
        chain,
        reference: failure
          .refused
          .and_then(|hash| self.reference_block(chain, hash).ok().flatten())
          .map(Box::new),
        failure: failure.clone(),
      })
      .collect()
  }

  fn reference_block(
    &mut self,
    chain: ChainId,
    hash: BlockHash,
  ) -> Result<Option<(BlockHeader, PayloadWithOutputs)>, RestError> {
    let text = match self
      .reference
      .call(Method::Get, &format!("chain/{chain}/header/{hash}"), None)
    {
      Ok(text) => text,
      Err(RestError::Status { status: 404, .. }) => return Ok(None),
      Err(e) => return Err(e),
    };
    let Some(header) = Json::parse(&text)
      .as_ref()
      .and_then(Json::as_str)
      .and_then(|s| decode_base64url(s.as_bytes()).ok())
      .and_then(|b| BlockHeader::decode(&b))
      .map(|(h, _)| h)
    else {
      return Ok(None);
    };
    let mut payloads = self
      .reference
      .payloads(chain, &[(header.height(), header.payload_hash())])?;
    Ok(payloads.remove(&header.payload_hash()).map(|p| (header, p)))
  }

  /// One round: both cuts, then on every chain the blocks both have past
  /// the last round's, up to the reference's confirmed blocks, their
  /// sampled request keys, and the queries at the highest of them.
  ///
  /// # Errors
  ///
  /// Either node failing to answer.
  pub fn compare(&mut self) -> Result<Vec<Divergence>, RestError> {
    let ours = self.ours.cut(None)?;
    let reference = self.reference.cut(None)?;
    let mut found = Vec::new();
    let chains: Vec<ChainId> = self.version.graph.chains().collect();
    for chain in chains {
      let (Some(&(oh, ohash)), Some(&(rh, rhash))) = (ours.hashes.get(&chain), reference.hashes.get(&chain)) else {
        continue;
      };
      let Some(&from) = self.next.get(&chain) else {
        continue;
      };
      let to = oh
        .min(rh.saturating_sub(CONFIRMATIONS))
        .min(from.saturating_add(ROUND_BLOCKS - 1));
      if from > to {
        continue;
      }
      let (diverged, keys) = self.blocks(chain, (ohash, rhash), from, to, &mut found)?;
      if diverged {
        continue;
      }
      self.poll(chain, &keys, &mut found)?;
      self.locals(chain, to, &mut found)?;
    }
    Ok(found)
  }

  /// Compares the blocks at heights `from` to `to` on both branches; whether
  /// they diverged, and the request keys sampled from them.
  fn blocks(
    &mut self,
    chain: ChainId,
    (ohead, rhead): (BlockHash, BlockHash),
    from: u64,
    to: u64,
    found: &mut Vec<Divergence>,
  ) -> Result<(bool, Vec<String>), RestError> {
    let by_height =
      |hs: Vec<BlockHeader>| -> BTreeMap<u64, BlockHeader> { hs.into_iter().map(|h| (h.height(), h)).collect() };
    let ours = by_height(self.ours.branch(chain, &[], &[ohead], Some(from), Some(to))?);
    let reference = by_height(self.reference.branch(chain, &[], &[rhead], Some(from), Some(to))?);
    let mut same = Vec::new();
    for height in from..=to {
      let (o, r) = (ours.get(&height), reference.get(&height));
      if o.map(BlockHeader::hash) != r.map(BlockHeader::hash) || o.is_none() {
        found.push(Divergence::Header {
          chain,
          height,
          ours: o.map(BlockHeader::hash),
          reference: r.map(BlockHeader::hash),
        });
        return Ok((true, Vec::new()));
      }
      same.extend(o.cloned());
    }
    let wanted: Vec<(u64, PayloadHash)> = same.iter().map(|h| (h.height(), h.payload_hash())).collect();
    let our_payloads = self.ours.payloads(chain, &wanted)?;
    let reference_payloads = self.reference.payloads(chain, &wanted)?;
    let mut keys = Vec::new();
    for header in &same {
      let (o, r) = (
        our_payloads.get(&header.payload_hash()),
        reference_payloads.get(&header.payload_hash()),
      );
      if o != r || o.is_none() {
        let first = o.zip(r).and_then(|(o, r)| first_difference(&o.outputs, &r.outputs));
        found.push(Divergence::Payload {
          chain,
          height: header.height(),
          block: header.hash(),
          ours: o.map(|p| PayloadSummary::of(p, first)),
          reference: r.map(|p| PayloadSummary::of(p, first)),
          first,
        });
        return Ok((true, Vec::new()));
      }
      for tx in r.iter().flat_map(|p| &p.transactions.transactions) {
        if let Ok(t) = Transaction::decode(tx, SigSchemes::PostQuantum) {
          keys.push(t.hash().to_text());
          self.senders.insert(chain, t.payload().meta.sender.clone());
        }
      }
    }
    self.compared.blocks += to - from + 1;
    self.next.insert(chain, to + 1);
    Ok((false, keys))
  }

  /// Asks both nodes the same thing; a difference is asked again once,
  /// as either node may have moved between its answer and the other's.
  fn ask_both(
    &mut self,
    ask: impl Fn(&mut NodeApi) -> Result<String, RestError>,
  ) -> Result<Option<(Answer, Answer)>, RestError> {
    let mut differs = None;
    for attempt in 0..2 {
      if attempt > 0 {
        std::thread::sleep(std::time::Duration::from_millis(500));
      }
      let ours = answer(ask(&mut self.ours))?;
      let reference = answer(ask(&mut self.reference))?;
      if ours == reference {
        return Ok(None);
      }
      differs = Some((ours, reference));
    }
    Ok(differs)
  }

  fn poll(&mut self, chain: ChainId, keys: &[String], found: &mut Vec<Divergence>) -> Result<(), RestError> {
    if keys.is_empty() || self.polls == 0 {
      return Ok(());
    }
    let step = keys.len().div_ceil(self.polls);
    let sampled: Vec<&String> = keys.iter().step_by(step.max(1)).collect();
    let mut body = String::from("{\"requestKeys\":");
    pactbox_value::json::array(&mut body, &sampled, |out, k| pactbox_value::json::string(out, k));
    body.push('}');
    let path = Route::Poll(chain).path();
    let sent = body.clone();
    let differs = self.ask_both(|api| api.call(Method::Post, &path, Some(&sent)))?;
    self.compared.polls += sampled.len() as u64;
    if let Some((ours, reference)) = differs {
      found.push(Divergence::Response {
        chain,
        request: format!("POST {path}"),
        body,
        ours,
        reference,
      });
    }
    Ok(())
  }

  /// Runs the queries on `chain`, and a read of a sender's account seen
  /// there, on both nodes at `height`: `/local` at the depth below each
  /// node's own head that reaches it.
  fn locals(&mut self, chain: ChainId, height: u64, found: &mut Vec<Divergence>) -> Result<(), RestError> {
    let mut commands: Vec<(String, Command)> = self
      .queries
      .iter()
      .filter(|q| q.chain == chain)
      .map(|q| (q.origin.clone(), q.command.clone()))
      .collect();
    if let Some(sender) = self.senders.get(&chain) {
      commands.push((format!("coin.details of {sender}"), self.account_query(chain, sender)?));
    }
    for (origin, command) in commands {
      let body = command.to_json();
      let differs = self.ask_both(|api| {
        let head = api.cut(None)?.hashes.get(&chain).map_or(height, |(h, _)| *h);
        let options = LocalOptions {
          rewind_depth: head.saturating_sub(height),
          ..LocalOptions::default()
        };
        api.call(Method::Post, &Route::Local(chain, options).path(), Some(&body))
      })?;
      self.compared.locals += 1;
      if let Some((ours, reference)) = differs {
        found.push(Divergence::Response {
          chain,
          request: format!("POST /local at height {height} ({origin})"),
          body,
          ours,
          reference,
        });
      }
    }
    Ok(())
  }

  fn account_query(&self, chain: ChainId, sender: &str) -> Result<Command, RestError> {
    let mut data = String::from("{\"account\":");
    pactbox_value::json::string(&mut data, sender);
    data.push('}');
    let request = ApiRequest {
      code: Some("(coin.details (read-string \"account\"))".to_owned()),
      data: Json::parse(&data),
      nonce: Some(format!("shadow-{chain}")),
      network_id: Some(self.version.name.clone()),
      public_meta: Some(ApiPublicMeta {
        chain_id: Some(chain.to_string()),
        sender: Some(sender.to_owned()),
        gas_limit: Some(10_000),
        gas_price: Some(Decimal::new(8, Integer::from(1))),
        ttl: Some(Integer::from(600)),
        creation_time: Some(Integer::from(now().posix_micros() / 1_000_000)),
      }),
      ..ApiRequest::default()
    };
    request
      .signed_command(Path::new("."), now())
      .map_err(|e| RestError::Http(format!("building the account query: {e}")))
  }
}

/// Reads every query file.
///
/// # Errors
///
/// The first file that does not read as a query.
pub fn read_queries(paths: &[PathBuf]) -> Result<Vec<Query>, String> {
  paths.iter().map(|p| Query::read(p)).collect()
}

/// The service API of a node listening on `address`, reached locally when
/// it listens on every interface.
#[must_use]
pub fn local_api(address: std::net::SocketAddr, version: &str) -> NodeApi {
  let ip = if address.ip().is_unspecified() {
    std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
  } else {
    address.ip()
  };
  NodeApi::new(
    &format!("http://{}", std::net::SocketAddr::new(ip, address.port())),
    version,
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn names_where_two_documents_first_differ() {
    let a = Json::parse(r#"{"k":{"result":{"status":"success","data":[1,2]},"gas":5}}"#).unwrap_or(Json::Null);
    let b = Json::parse(r#"{"k":{"result":{"status":"success","data":[1,3]},"gas":5}}"#).unwrap_or(Json::Null);
    let mut path = String::new();
    assert!(first_path(&a, &b, &mut path));
    assert_eq!(path, ".k.result.data[1]");
    let mut path = String::new();
    assert!(!first_path(&a, &a.clone(), &mut path));
    let c = Json::parse(r#"{"k":{"result":{"status":"success","data":[1,2]}}}"#).unwrap_or(Json::Null);
    let mut path = String::new();
    assert!(first_path(&a, &c, &mut path));
    assert_eq!(path, ".k.gas");
  }
}

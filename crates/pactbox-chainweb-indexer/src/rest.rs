//! chainweb-data's REST endpoints that have consumers, over the queries
//! GraphQL uses: `/txs/account/<account>`, `/txs/events`, `/txs/txs`,
//! `/txs/search`, `/txs/recent` and `/stats`, mounted at chainweb-data's
//! paths, which the service API does not use.
//!
//! Responses keep chainweb-data's JSON: keys sorted as aeson 2 writes
//! them (nested JSON values re-sorted too), `null` for absent fields,
//! numbers and amounts as aeson and Haskell's `show` write a `Scientific`,
//! times as aeson writes a `UTCTime`, a coinbase's request key as
//! `<coinbase>`, its default page of 10 and limit of 250, `offset`, and
//! `Chainweb-Next` on a full page. The token is our own cursor, which
//! clients pass back unread. Errors are text without a `Content-Type`.
//!
//! Left out: `/txs/tx`, `/coins`, `/richlist.csv` and `/cwd-spec`, which
//! no consumer calls, and the `Chainweb-Execution-Strategy` header, which
//! protects Postgres. Searching code is FTS5's trigram match, which
//! ignores case and takes the text literally, where chainweb-data's
//! `LIKE` minded case and read `%` and `_` as wildcards.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use pactbox_api::{Command, CommandResult, PactResult, Payload, UserSig};
use pactbox_chainweb_rest::AccessLog;
use pactbox_chainweb_rest::http::{logged, natural, plain, query};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_crypto::{decode_base64url, encode_base64url};
use pactbox_num::Decimal;
use pactbox_value::json::{Json, array, decimal_from_number, number, string, utc_time};
use pactbox_value::{Time, show};
use rusqlite::Connection;

use crate::index::IndexError;
use crate::query::{self, EventFilter, EventRow, TransferFilter, TransferRow, TxFilter, TxRow};
use crate::read::{Key, Reader, Window};

const DEFAULT_LIMIT: usize = 10;
const MAX_LIMIT: usize = 250;
/// `/txs/search?pactid=` answers up to this many, without paging.
const PACT_LIMIT: usize = 50;
const JSON_UTF8: &str = "application/json;charset=utf-8";

#[derive(Clone)]
struct Rest {
  reader: Arc<Reader>,
  version: ChainwebVersion,
  log: Arc<AccessLog>,
}

/// The routes, through the host's CORS policy and access log.
pub fn router(reader: Arc<Reader>, version: ChainwebVersion, log: Arc<AccessLog>) -> Router {
  let rest = Rest { reader, version, log };
  Router::new()
    .route("/txs/account/{account}", axum::routing::get(account).options(account))
    .route("/txs/events", axum::routing::get(events).options(events))
    .route("/txs/txs", axum::routing::get(txs).options(txs))
    .route("/txs/search", axum::routing::get(search).options(search))
    .route("/txs/recent", axum::routing::get(recent).options(recent))
    .route("/stats", axum::routing::get(stats).options(stats))
    .with_state(rest)
}

/// The status and text of a refusal.
type Refusal = (StatusCode, String);

/// An answer, or a refusal.
type Answer = Result<Response, Refusal>;

fn refused(status: StatusCode, text: impl Into<String>) -> Refusal {
  (status, text.into())
}

async fn serve<F>(rest: &Rest, peer: SocketAddr, req: Request, f: F) -> Response
where
  F: FnOnce(Rest, Vec<(String, String)>) -> Answer + Send + 'static,
{
  let params = query(&req);
  let r = rest.clone();
  logged(&rest.log, peer, req, |_| async move {
    let answer = tokio::task::spawn_blocking(move || f(r, params))
      .await
      .unwrap_or_else(|e| Err(refused(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())));
    let mut response = answer.unwrap_or_else(|(status, text)| plain(status, text));
    response.headers_mut().insert(
      HeaderName::from_static("access-control-expose-headers"),
      HeaderValue::from_static("Chainweb-Next"),
    );
    response
  })
  .await
}

fn json_response(body: String, next: Option<String>) -> Response {
  let mut r = Response::new(Body::from(body));
  r.headers_mut()
    .insert(axum::http::header::CONTENT_TYPE, HeaderValue::from_static(JSON_UTF8));
  if let Some(token) = next.and_then(|t| HeaderValue::from_str(&t).ok()) {
    r.headers_mut().insert(HeaderName::from_static("chainweb-next"), token);
  }
  r
}

fn param<'q>(q: &'q [(String, String)], name: &str) -> Option<&'q str> {
  q.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// A query parameter as servant parses an `Integer`, with its error text.
fn integer(q: &[(String, String)], name: &str) -> Result<Option<i64>, Refusal> {
  param(q, name)
    .map(|v| {
      let (negative, digits) = v.strip_prefix('-').map_or((false, v), |d| (true, d));
      natural(digits)
        .and_then(|n| i64::try_from(n).map_err(|_| format!("could not parse: `{v}'")))
        .map(|n| if negative { -n } else { n })
        .map_err(|e| {
          refused(
            StatusCode::BAD_REQUEST,
            format!("Error parsing query parameter {name} failed: {e}"),
          )
        })
    })
    .transpose()
}

fn height(q: &[(String, String)], name: &str) -> Result<Option<u64>, Refusal> {
  Ok(integer(q, name)?.map(|h| u64::try_from(h).unwrap_or(0)))
}

/// The page `limit`, `offset` and `next` name, and its size.
fn page(q: &[(String, String)], cap: usize) -> Result<(Window, usize), Refusal> {
  let limit = integer(q, "limit")?.map_or(DEFAULT_LIMIT, |l| usize::try_from(l).unwrap_or(0).min(cap));
  let offset = integer(q, "offset")?.filter(|&o| o > 0);
  let next = param(q, "next");
  if next.is_some() && offset.is_some() {
    return Err(refused(
      StatusCode::BAD_REQUEST,
      "next token query parameter not allowed with offset",
    ));
  }
  let after = next
    .map(|t| token(t).ok_or_else(|| refused(StatusCode::BAD_REQUEST, format!("Invalid next token: {t}"))))
    .transpose()?;
  Ok((
    Window {
      first: Some(limit),
      after,
      skip: offset.map_or(0, |o| usize::try_from(o).unwrap_or(0)),
      ..Window::default()
    },
    limit,
  ))
}

fn token(t: &str) -> Option<Key> {
  let text = String::from_utf8(decode_base64url(t.as_bytes()).ok()?).ok()?;
  let (a, b) = text.split_once(',')?;
  Some(Key(a.parse().ok()?, b.parse().ok()?))
}

/// The token of a page's last row, when the page is full.
fn next_token(keys: &[Key], limit: usize) -> Option<String> {
  if limit == 0 || keys.len() < limit {
    return None;
  }
  keys
    .last()
    .map(|k| encode_base64url(format!("{},{}", k.0, k.1).as_bytes()))
}

fn keys<T>(rows: &[(Key, T)]) -> Vec<Key> {
  rows.iter().map(|(k, _)| *k).collect()
}

fn internal(e: &IndexError) -> Refusal {
  refused(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

fn read<T>(rest: &Rest, f: impl FnOnce(&Connection) -> Result<T, IndexError>) -> Result<T, Refusal> {
  rest.reader.read(f).map_err(|e| internal(&e))
}

/// A JSON value as aeson writes a `Value`: keys sorted, numbers as a
/// `Scientific`.
fn value(out: &mut String, j: &Json) {
  match j {
    Json::Null => out.push_str("null"),
    Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
    Json::Number(n) => match decimal_from_number(n) {
      Some(d) => number(out, &d),
      None => out.push_str(n),
    },
    Json::String(s) => string(out, s),
    Json::Array(items) => array(out, items, value),
    Json::Object(members) => {
      out.push('{');
      for (i, (k, v)) in members.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        string(out, k);
        out.push(':');
        value(out, v);
      }
      out.push('}');
    },
  }
}

fn json_text(out: &mut String, text: &str) {
  match Json::parse(text) {
    Some(j) => value(out, &j),
    None => out.push_str("null"),
  }
}

/// Writes an object's members, given in aeson's (sorted) order.
struct Object<'a> {
  out: &'a mut String,
  first: bool,
}

impl<'a> Object<'a> {
  fn new(out: &'a mut String) -> Self {
    out.push('{');
    Self { out, first: true }
  }

  fn key(&mut self, k: &str) -> &mut String {
    if !self.first {
      self.out.push(',');
    }
    self.first = false;
    string(self.out, k);
    self.out.push(':');
    self.out
  }

  fn str(&mut self, k: &str, v: &str) {
    string(self.key(k), v);
  }

  fn opt_str(&mut self, k: &str, v: Option<&str>) {
    match v {
      Some(v) => self.str(k, v),
      None => self.key(k).push_str("null"),
    }
  }

  fn int(&mut self, k: &str, v: impl std::fmt::Display) {
    let s = v.to_string();
    self.key(k).push_str(&s);
  }

  fn finish(self) {
    self.out.push('}');
  }
}

fn time(micros: i64) -> String {
  utc_time(Time::from_posix_micros(micros))
}

fn coinbase_key(key: Option<&[u8]>) -> String {
  key.map_or_else(|| "<coinbase>".to_owned(), encode_base64url)
}

async fn account(
  State(rest): State<Rest>,
  ConnectInfo(peer): ConnectInfo<SocketAddr>,
  Path(account): Path<String>,
  req: Request,
) -> Response {
  serve(&rest.clone(), peer, req, move |rest, q| {
    let (w, limit) = page(&q, MAX_LIMIT)?;
    let filter = TransferFilter {
      account: Some(account),
      module: Some(param(&q, "token").unwrap_or("coin").to_owned()),
      chain: integer(&q, "chain")?.map(|c| ChainId(u32::try_from(c).unwrap_or(u32::MAX))),
      min_height: height(&q, "minheight")?,
      max_height: height(&q, "maxheight")?,
      ..TransferFilter::default()
    };
    let (rows, sides) = read(&rest, |c| {
      let page = query::transfers(c, &filter, &w)?;
      let mut sides = Vec::with_capacity(page.rows.len());
      for (_, t) in &page.rows {
        sides.push(
          t.counterpart
            .map(|id| query::transfer_by_id(c, id))
            .transpose()?
            .flatten(),
        );
      }
      Ok((page.rows, sides))
    })?;
    let mut out = String::new();
    array(&mut out, rows.iter().zip(&sides), |out, ((_, t), other)| {
      transfer_detail(out, t, other.as_ref());
    });
    Ok(json_response(out, next_token(&keys(&rows), limit)))
  })
  .await
}

fn transfer_detail(out: &mut String, t: &TransferRow, other: Option<&TransferRow>) {
  let mut o = Object::new(out);
  let amount = Decimal::parse(&t.amount).map_or_else(|| t.amount.clone(), |d| show::scientific(&d));
  o.str("amount", &amount);
  o.str("blockHash", &t.block_hash.to_string());
  o.str("blockTime", &time(t.block_time));
  o.int("chain", t.chain.0);
  let (account, chain) = match other {
    Some(x) if t.receiver.is_empty() => (Some(x.receiver.as_str()), Some(x.chain)),
    Some(x) if t.sender.is_empty() => (Some(x.sender.as_str()), Some(x.chain)),
    _ => (None, None),
  };
  o.opt_str("crossChainAccount", account);
  match chain {
    Some(c) => o.int("crossChainId", c.0),
    None => o.key("crossChainId").push_str("null"),
  }
  o.str("fromAccount", &t.sender);
  o.int("height", t.height);
  o.int("idx", t.position);
  o.str("requestKey", &coinbase_key(t.request_key.as_deref()));
  o.str("toAccount", &t.receiver);
  o.str("token", &t.module);
  o.finish();
}

async fn events(State(rest): State<Rest>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
  serve(&rest.clone(), peer, req, move |rest, q| {
    let (w, limit) = page(&q, MAX_LIMIT)?;
    let around = |p: &str| format!("%{p}%");
    let filter = EventFilter {
      search_like: param(&q, "search").map(around),
      name_like: param(&q, "name").map(around),
      params_like: param(&q, "param").map(around),
      module: param(&q, "modulename").map(str::to_owned),
      min_height: height(&q, "minheight")?,
      max_height: height(&q, "maxheight")?,
      ..EventFilter::default()
    };
    let rows = read(&rest, |c| Ok(query::events(c, &filter, &w)?.rows))?;
    let mut out = String::new();
    array(&mut out, &rows, |out, (_, e)| event_detail(out, e));
    Ok(json_response(out, next_token(&keys(&rows), limit)))
  })
  .await
}

fn event_detail(out: &mut String, e: &EventRow) {
  let mut o = Object::new(out);
  o.str("blockHash", &e.block_hash.to_string());
  o.str("blockTime", &time(e.block_time));
  o.int("chain", e.chain.0);
  o.int("height", e.height);
  o.int("idx", e.position);
  o.str("moduleHash", &encode_base64url(&e.module_hash));
  o.str("name", &e.qualified);
  json_text(o.key("params"), &e.params);
  o.str("requestKey", &coinbase_key(e.request_key.as_deref()));
  o.finish();
}

/// A transaction decoded for the REST answers.
struct Decoded {
  payload: Option<Payload>,
  cmd: Option<Json>,
  command: Option<Command>,
  output: Option<Json>,
  result: Option<CommandResult>,
}

impl Decoded {
  fn of(t: &TxRow) -> Self {
    let command = Command::from_json(&t.command).ok();
    Self {
      payload: command.as_ref().and_then(|c| Payload::from_json(c.cmd.as_bytes()).ok()),
      cmd: command.as_ref().and_then(|c| Json::parse(&c.cmd)),
      output: std::str::from_utf8(&t.output).ok().and_then(Json::parse),
      result: CommandResult::from_json(&t.output).ok(),
      command,
    }
  }

  fn code(&self) -> Option<&str> {
    match self.payload.as_ref().map(|p| &p.rpc) {
      Some(pactbox_api::PactRpc::Exec(e)) => Some(&e.code),
      _ => None,
    }
  }

  fn continued(&self) -> Option<&pactbox_api::ContMsg> {
    match self.payload.as_ref().map(|p| &p.rpc) {
      Some(pactbox_api::PactRpc::Continuation(c)) => Some(c),
      _ => None,
    }
  }

  fn out(&self, key: &str) -> Option<&Json> {
    self.output.as_ref()?.get(key).filter(|j| !matches!(j, Json::Null))
  }

  fn created(&self) -> String {
    time(
      self
        .payload
        .as_ref()
        .map_or(0, |p| p.meta.creation_time.wrapping_to_i64().saturating_mul(1_000_000)),
    )
  }

  fn succeeded(&self) -> bool {
    matches!(self.result.as_ref().map(|r| &r.result), Some(PactResult::Success(_)))
  }
}

/// A continuation's history: the code of the transaction that started
/// its defpact, and the request keys of its steps so far.
struct History {
  initial: Option<String>,
  steps: Option<Vec<String>>,
}

fn history(c: &Connection, t: &TxRow, d: &Decoded) -> Result<History, IndexError> {
  let Some(pact_id) = d.continued().map(|c| c.pact_id.0.to_string()) else {
    return Ok(History {
      initial: None,
      steps: None,
    });
  };
  let filter = TxFilter {
    pact_id: Some(pact_id),
    ..TxFilter::default()
  };
  let mut steps = query::transactions(c, &filter, &Window::first(crate::read::MAX_PAGE))?.rows;
  steps.reverse();
  let initial = steps.iter().find_map(|(_, s)| Decoded::of(s).code().map(str::to_owned));
  let keys = steps
    .iter()
    .filter(|(_, s)| s.id != t.id && s.height <= t.height)
    .map(|(_, s)| encode_base64url(&s.request_key))
    .collect();
  Ok(History {
    steps: initial.as_ref().map(|_| keys),
    initial,
  })
}

fn summary(out: &mut String, row: &TxRow, dec: &Decoded, hist: &History) {
  let mut o = Object::new(out);
  o.str("blockHash", &row.block_hash.to_string());
  o.int("chain", row.chain.0);
  o.opt_str("code", dec.code());
  match dec.out("continuation") {
    Some(c) => value(o.key("continuation"), c),
    None => o.key("continuation").push_str("null"),
  }
  o.str("creationTime", &dec.created());
  o.int("height", row.height);
  o.opt_str("initialCode", hist.initial.as_deref());
  match &hist.steps {
    Some(s) => array(o.key("previousSteps"), s, |out, k| string(out, k)),
    None => o.key("previousSteps").push_str("null"),
  }
  o.str("requestKey", &encode_base64url(&row.request_key));
  o.str("result", if dec.succeeded() { "TxSucceeded" } else { "TxFailed" });
  o.str("sender", &row.sender);
  o.finish();
}

fn tx_detail(out: &mut String, row: &TxRow, dec: &Decoded, hist: &History, events: &[EventRow]) {
  let mut o = Object::new(out);
  let meta = dec.payload.as_ref().map(|p| &p.meta);
  let rpc = dec
    .cmd
    .as_ref()
    .and_then(|c| c.get("payload"))
    .and_then(|p| p.get("exec").or_else(|| p.get("cont")));
  o.str("blockHash", &row.block_hash.to_string());
  o.str("blockTime", &time(row.block_time));
  o.int("chain", row.chain.0);
  o.opt_str("code", dec.code());
  match dec.out("continuation") {
    Some(c) => value(o.key("continuation"), c),
    None => o.key("continuation").push_str("null"),
  }
  o.str("creationTime", &dec.created());
  match rpc.and_then(|r| r.get("data")) {
    Some(data) => value(o.key("data"), data),
    None => o.key("data").push_str("null"),
  }
  array(o.key("events"), events, |out, e| {
    let mut ev = Object::new(out);
    ev.str("name", &e.qualified);
    json_text(ev.key("params"), &e.params);
    ev.finish();
  });
  o.int("gas", row.gas);
  o.int("gasLimit", meta.map_or(0, |m| m.gas_limit));
  number(
    o.key("gasPrice"),
    &meta.map_or_else(Decimal::default, |m| m.gas_price.clone()),
  );
  o.int("height", row.height);
  o.opt_str("initialCode", hist.initial.as_deref());
  o.str(
    "logs",
    &dec
      .result
      .as_ref()
      .and_then(|r| r.logs)
      .map_or_default(pactbox_crypto::PactHash::to_text),
  );
  match dec.out("metaData") {
    Some(m) => value(o.key("metadata"), m),
    None => o.key("metadata").push_str("null"),
  }
  o.str("nonce", dec.payload.as_ref().map_or("", |p| p.nonce.as_str()));
  o.opt_str("pactId", row.pact_id.as_deref());
  match &hist.steps {
    Some(s) => array(o.key("previousSteps"), s, |out, k| string(out, k)),
    None => o.key("previousSteps").push_str("null"),
  }
  o.opt_str("proof", dec.continued().and_then(|c| c.proof.as_deref()));
  o.str("requestKey", &encode_base64url(&row.request_key));
  let result = dec.out("result");
  match result.and_then(|r| r.get("data").or_else(|| r.get("error"))) {
    Some(r) => value(o.key("result"), r),
    None => o.key("result").push_str("null"),
  }
  match dec.continued() {
    Some(c) => o.key("rollback").push_str(if c.rollback { "true" } else { "false" }),
    None => o.key("rollback").push_str("null"),
  }
  o.str("sender", &row.sender);
  signers(&mut o, dec);
  match row.step {
    Some(s) if dec.continued().is_some() => o.int("step", s),
    _ => o.key("step").push_str("null"),
  }
  o.key("success")
    .push_str(if dec.succeeded() { "true" } else { "false" });
  o.key("ttl")
    .push_str(&meta.map_or_else(|| "0".to_owned(), |m| m.ttl.to_string()));
  o.int("txid", dec.result.as_ref().and_then(|r| r.tx_id).unwrap_or(0));
  o.finish();
}

/// A command's signers and signatures, as chainweb-data lists them.
fn signers(o: &mut Object<'_>, dec: &Decoded) {
  let signers = dec
    .cmd
    .as_ref()
    .and_then(|c| c.get("signers"))
    .and_then(Json::as_array)
    .unwrap_or_default();
  array(o.key("signers"), signers, |out, s| {
    let mut so = Object::new(out);
    if let Some(addr) = s.get("addr").and_then(Json::as_str) {
      so.str("addr", addr);
    }
    let clist = s.get("clist").and_then(Json::as_array).unwrap_or_default();
    array(so.key("clist"), clist, |out, cap| {
      let mut co = Object::new(out);
      match cap.get("args") {
        Some(a) => value(co.key("args"), a),
        None => co.key("args").push_str("[]"),
      }
      co.str("name", cap.get("name").and_then(Json::as_str).unwrap_or_default());
      co.finish();
    });
    so.str("pubKey", s.get("pubKey").and_then(Json::as_str).unwrap_or_default());
    if let Some(scheme) = s.get("scheme").and_then(Json::as_str) {
      so.str("scheme", scheme);
    }
    so.finish();
  });
  let sigs = dec.command.as_ref().map_or(&[][..], |c| c.sigs.as_slice());
  array(o.key("sigs"), sigs, |out, s| {
    let mut so = Object::new(out);
    match s {
      UserSig::Ed25519(text) | UserSig::Ed448(text) | UserSig::SlhDsa(text) => so.str("sig", text),
      UserSig::WebAuthn(w) => so.str("sig", &w.to_json()),
    }
    so.finish();
  });
}

async fn txs(State(rest): State<Rest>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
  serve(&rest.clone(), peer, req, move |rest, q| {
    let Some(key) = param(&q, "requestkey") else {
      return Err(refused(StatusCode::NOT_FOUND, "You must specify a search string"));
    };
    let Ok(key) = decode_base64url(key.as_bytes()) else {
      return Err(refused(StatusCode::NOT_FOUND, "Tx not found"));
    };
    let filter = TxFilter {
      request_key: Some(key),
      ..TxFilter::default()
    };
    let found = read(&rest, |c| {
      let rows = query::transactions(c, &filter, &Window::first(crate::read::MAX_PAGE))?.rows;
      let mut out = Vec::with_capacity(rows.len());
      for (_, t) in rows {
        let d = Decoded::of(&t);
        let h = history(c, &t, &d)?;
        let ev = EventFilter {
          tx: Some(t.id),
          ..EventFilter::default()
        };
        let mut events = query::events(c, &ev, &Window::first(crate::read::MAX_PAGE))?.rows;
        events.reverse();
        out.push((t, d, h, events.into_iter().map(|(_, e)| e).collect::<Vec<_>>()));
      }
      Ok(out)
    })?;
    if found.is_empty() {
      return Err(refused(StatusCode::NOT_FOUND, "Tx not found"));
    }
    let mut out = String::new();
    array(&mut out, &found, |out, (t, d, h, e)| tx_detail(out, t, d, h, e));
    Ok(json_response(out, None))
  })
  .await
}

fn summaries(rest: &Rest, filter: &TxFilter, w: &Window) -> Result<(String, Vec<Key>), Refusal> {
  let rows = read(rest, |c| {
    let rows = query::transactions(c, filter, w)?.rows;
    let mut out = Vec::with_capacity(rows.len());
    for (k, t) in rows {
      let d = Decoded::of(&t);
      let h = history(c, &t, &d)?;
      out.push((k, t, d, h));
    }
    Ok(out)
  })?;
  let mut out = String::new();
  array(&mut out, &rows, |out, (_, t, d, h)| summary(out, t, d, h));
  Ok((out, rows.iter().map(|(k, ..)| *k).collect()))
}

async fn search(State(rest): State<Rest>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
  serve(&rest.clone(), peer, req, move |rest, q| {
    match (param(&q, "search"), param(&q, "pactid")) {
      (None, None) => Err(refused(StatusCode::NOT_FOUND, "You must specify a search string")),
      (Some(_), Some(_)) => Err(refused(
        StatusCode::BAD_REQUEST,
        "You should only specify a pactid or a search string, not both!",
      )),
      (None, Some(pact_id)) => {
        let limit = integer(&q, "limit")?.map_or(PACT_LIMIT, |l| usize::try_from(l).unwrap_or(0).min(PACT_LIMIT));
        let filter = TxFilter {
          pact_id: Some(pact_id.to_owned()),
          ..TxFilter::default()
        };
        let (body, _) = summaries(&rest, &filter, &Window::first(limit))?;
        Ok(json_response(body, None))
      },
      (Some(text), None) => {
        let (w, limit) = page(&q, MAX_LIMIT)?;
        let filter = TxFilter {
          code: Some(text.to_owned()),
          min_height: height(&q, "minheight")?,
          max_height: height(&q, "maxheight")?,
          ..TxFilter::default()
        };
        let (body, keys) = summaries(&rest, &filter, &w)?;
        Ok(json_response(body, next_token(&keys, limit)))
      },
    }
  })
  .await
}

async fn recent(State(rest): State<Rest>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
  serve(&rest.clone(), peer, req, move |rest, _| {
    let (body, _) = summaries(&rest, &TxFilter::default(), &Window::first(DEFAULT_LIMIT))?;
    Ok(json_response(body, None))
  })
  .await
}

async fn stats(State(rest): State<Rest>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
  serve(&rest.clone(), peer, req, move |rest, _| {
    let version = rest.version.clone();
    let (chains, supply) = read(&rest, |c| {
      Ok((query::chains(c)?, crate::supply::circulating(c, &version)?))
    })?;
    if chains.iter().all(|c| c.head.is_none()) {
      return Err(refused(StatusCode::NOT_FOUND, "Server database is empty"));
    }
    let transactions: u64 = chains.iter().map(|c| c.transactions).sum();
    let mut out = format!("{{\"transactionCount\":{transactions},\"coinsInCirculation\":");
    number(&mut out, &supply);
    out.push('}');
    Ok(json_response(out, None))
  })
  .await
}

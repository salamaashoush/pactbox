//! Calls to a node's service API (`docs/plans/js-layer.md` section 4.3):
//! each a [`pactbox_chainweb_sync::Call`] over the route it names, paced by the
//! one pacer its [`NodeClient`] keeps, and decoded here when it ends. The
//! host's transport only waits, fetches and answers.

use std::cell::RefCell;
use std::rc::Rc;

use pactbox_api::{
  CommandResult, LocalOptions, PactResult, PollRequest, PollResponse, RequestKeys, SpvRequest, SubmitBatch, UserSig,
};
use pactbox_chainweb_sync::{Call, Method, Pacer, RestError, Route, Step};
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::PactHash;
use pactbox_db::DefPactExec;
use pactbox_value::json::Json;

use super::command::{estimating_command, read_command};
use crate::js::{BindingError, ErrorTag, Js, Result};
use crate::values::to_js;

pub struct NodeClient {
  url: String,
  network: String,
  pacer: Rc<RefCell<Pacer>>,
}

#[derive(Clone, Copy)]
enum Decode {
  Send,
  Local { preflight: bool },
  Poll,
  Listen,
  Spv,
  Cut,
}

pub struct ClientCall {
  exchange: Exchange,
  decode: Decode,
  chain: Option<String>,
  network: String,
}

/// One request in flight: its `Call` and the pacer it shares with every
/// other request to the node.
pub(crate) struct Exchange {
  call: Call,
  pacer: Rc<RefCell<Pacer>>,
}

/// Where an exchange is: a step for the transport, or its end.
pub(crate) enum Exchanged {
  Step(Js),
  Done(std::result::Result<String, RestError>),
}

impl Exchange {
  pub(crate) fn new(pacer: Rc<RefCell<Pacer>>, method: Method, url: String, body: Option<String>) -> Self {
    Self {
      call: Call::new(method, url, body),
      pacer,
    }
  }

  pub(crate) fn next(&mut self, now_ms: u64) -> Exchanged {
    match self.call.next(&mut self.pacer.borrow_mut(), now_ms) {
      Step::Wait(ms) => Exchanged::Step(wait_js(ms)),
      Step::Fetch(fetch) => Exchanged::Step(Js::object([
        ("kind", Js::string("fetch")),
        (
          "method",
          Js::string(match fetch.method {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
          }),
        ),
        ("url", Js::string(fetch.url.clone())),
        (
          "headers",
          Js::object(fetch.headers().iter().map(|(k, v)| (*k, Js::string(*v)))),
        ),
        ("body", Js::optional_string(fetch.body.clone())),
      ])),
      Step::Done(result) => Exchanged::Done(result),
    }
  }

  pub(crate) fn answer(&mut self, now_ms: &Js, unix_s: &Js, status: &Js, headers: &Js, body: &Js) -> Result<Js> {
    let status = u16::try_from(status.whole("status")?.unwrap_or(0))
      .map_err(|_| BindingError::value("status: not an HTTP status"))?;
    let headers = headers.strings("headers")?;
    self.call.answer(
      &mut self.pacer.borrow_mut(),
      now_ms.whole("nowMs")?.unwrap_or(0),
      unix_s.whole("unixS")?.unwrap_or(0),
      status,
      |name| {
        headers
          .iter()
          .find(|(k, _)| k.eq_ignore_ascii_case(name))
          .map(|(_, v)| v.clone())
      },
      Ok(body.text("body")?.to_owned()),
    );
    Ok(Js::Undefined)
  }

  pub(crate) fn fail(&mut self, message: &Js) -> Result<Js> {
    self.call.fail(message.text("message")?);
    Ok(Js::Undefined)
  }
}

pub(crate) fn wait_js(ms: u64) -> Js {
  Js::object([("kind", Js::string("wait")), ("ms", Js::count(ms))])
}

/// A request's failure as the error its tag names; a 400 from `/send` or
/// `/local` is the node refusing the command, with its own text.
pub(crate) fn rest_error(e: RestError, refusable: bool) -> BindingError {
  let message = e.to_string();
  match e {
    RestError::Status { url, status, body } => {
      let refused = status == 400 && refusable;
      let tag = if refused {
        ErrorTag::CommandRefused
      } else {
        ErrorTag::HttpError
      };
      BindingError::new(tag, if refused { body.clone() } else { message })
        .with("status", Js::count(u64::from(status)))
        .with("url", Js::String(url))
        .with("body", Js::String(body))
    },
    RestError::Throttled(url) => BindingError::new(ErrorTag::Throttled, message).with("url", Js::String(url)),
    RestError::Http(_) => BindingError::new(ErrorTag::NetworkError, message),
    RestError::Malformed { url, .. } => BindingError::new(ErrorTag::HttpError, message).with("url", Js::String(url)),
    RestError::MissingPayload(_) => BindingError::new(ErrorTag::HttpError, message),
  }
}

impl NodeClient {
  /// # Errors
  ///
  /// Arguments that are not strings.
  pub fn new(url: &Js, network_id: &Js) -> Result<Self> {
    Ok(Self {
      url: url.text("url")?.to_owned(),
      network: network_id.text("networkId")?.to_owned(),
      pacer: Rc::new(RefCell::new(Pacer::new())),
    })
  }

  fn call(&self, route: Route, body: Option<String>, decode: Decode, chain: Option<String>) -> ClientCall {
    let method = if body.is_some() { Method::Post } else { Method::Get };
    ClientCall {
      exchange: Exchange::new(self.pacer.clone(), method, route.url(&self.url, &self.network), body),
      decode,
      chain,
      network: self.network.clone(),
    }
  }

  /// # Errors
  ///
  /// A chain that is not a chain id, or a command whose text, hash or signatures do not hold.
  pub fn local(&mut self, chain: &Js, command: &Js, options: &Js) -> Result<ClientCall> {
    let (id, text) = chain_id(chain)?;
    let data = read_command(command, "command")?;
    let preflight = matches!(options.get("preflight"), Js::Bool(true));
    let skip_signatures = matches!(options.get("signatureVerification"), Js::Bool(false));
    let cmd = if preflight && skip_signatures {
      estimating_command(&data)
    } else {
      pactbox_api::Command {
        cmd: data.cmd.clone().unwrap_or_default(),
        hash: data.hash,
        sigs: data
          .sigs
          .iter()
          .filter_map(|(_, s)| s.as_deref().map(UserSig::parse))
          .collect(),
      }
    };
    let route = Route::Local(
      id,
      LocalOptions {
        preflight,
        skip_signatures,
        rewind_depth: options.get("rewindDepth").whole("options.rewindDepth")?.unwrap_or(0),
      },
    );
    Ok(self.call(route, Some(cmd.to_json()), Decode::Local { preflight }, Some(text)))
  }

  /// # Errors
  ///
  /// A chain that is not a chain id, or a command not signed by every signer (`SignatureError`).
  pub fn send(&mut self, chain: &Js, commands: &Js) -> Result<ClientCall> {
    let (id, text) = chain_id(chain)?;
    let cmds = commands
      .items("commands")?
      .iter()
      .enumerate()
      .map(|(i, c)| {
        read_command(c, &format!("commands.{i}"))?
          .command()
          .map_err(|e| BindingError::new(ErrorTag::SignatureError, format!("commands.{i}: {e}")))
      })
      .collect::<Result<Vec<_>>>()?;
    Ok(self.call(
      Route::Send(id),
      Some(SubmitBatch { cmds }.to_json()),
      Decode::Send,
      Some(text),
    ))
  }

  /// # Errors
  ///
  /// A chain that is not a chain id, or a key that is not a request key.
  pub fn poll(&mut self, chain: &Js, request_keys: &Js) -> Result<ClientCall> {
    let (id, text) = chain_id(chain)?;
    let keys = request_keys
      .items("requestKeys")?
      .iter()
      .enumerate()
      .map(|(i, k)| request_key(k, &format!("requestKeys.{i}")))
      .collect::<Result<Vec<_>>>()?;
    let body = PollRequest { request_keys: keys }.to_json();
    Ok(self.call(Route::Poll(id), Some(body), Decode::Poll, Some(text)))
  }

  /// # Errors
  ///
  /// A chain that is not a chain id, or a key that is not a request key.
  pub fn listen(&mut self, chain: &Js, key: &Js) -> Result<ClientCall> {
    let (id, text) = chain_id(chain)?;
    let body = pactbox_api::ListenRequest {
      listen: request_key(key, "requestKey")?,
    }
    .to_json();
    Ok(self.call(Route::Listen(id), Some(body), Decode::Listen, Some(text)))
  }

  /// # Errors
  ///
  /// A chain that is not a chain id, or a key that is not a request key.
  pub fn spv(&mut self, chain: &Js, key: &Js, target: &Js) -> Result<ClientCall> {
    let (id, text) = chain_id(chain)?;
    let body = SpvRequest {
      request_key: request_key(key, "requestKey")?.to_text(),
      target_chain_id: target.text("targetChain")?.to_owned(),
    }
    .to_json();
    Ok(self.call(Route::Spv(id), Some(body), Decode::Spv, Some(text)))
  }

  /// # Errors
  ///
  /// A height that is not a whole number.
  pub fn cut(&mut self, max_height: &Js) -> Result<ClientCall> {
    let height = max_height.whole("maxHeight")?;
    Ok(self.call(Route::Cut(height), None, Decode::Cut, None))
  }
}

fn chain_id(chain: &Js) -> Result<(ChainId, String)> {
  let text = chain.text("chain")?;
  text
    .parse()
    .map(|c| (ChainId(c), text.to_owned()))
    .map_err(|_| BindingError::value(format!("chain: {text:?} is not a chain id")))
}

fn request_key(key: &Js, path: &str) -> Result<PactHash> {
  let text = key.text(path)?;
  pactbox_crypto::decode_base64url(text.as_bytes())
    .ok()
    .and_then(|b| <[u8; 32]>::try_from(b).ok())
    .map(PactHash::from_bytes)
    .ok_or_else(|| BindingError::value(format!("{path}: {text:?} is not a request key")))
}

impl ClientCall {
  /// # Errors
  ///
  /// The call's end in an error: `CommandRefused`, `HttpError`, `Throttled` or `NetworkError`, with the node's status, URL and body where there are some.
  pub fn next(&mut self, now_ms: &Js) -> Result<Js> {
    match self.exchange.next(now_ms.whole("nowMs")?.unwrap_or(0)) {
      Exchanged::Step(step) => Ok(step),
      Exchanged::Done(Ok(text)) => Ok(Js::object([
        ("kind", Js::string("done")),
        ("value", self.decode(&text)?),
      ])),
      Exchanged::Done(Err(e)) => Err(rest_error(
        e,
        matches!(self.decode, Decode::Send | Decode::Local { .. }),
      )),
    }
  }

  /// # Errors
  ///
  /// Arguments of the wrong shape.
  pub fn answer(&mut self, now_ms: &Js, unix_s: &Js, status: &Js, headers: &Js, body: &Js) -> Result<Js> {
    self.exchange.answer(now_ms, unix_s, status, headers, body)
  }

  /// # Errors
  ///
  /// A message that is not a string.
  pub fn fail(&mut self, message: &Js) -> Result<Js> {
    self.exchange.fail(message)
  }

  fn decode(&self, text: &str) -> Result<Js> {
    let malformed = |e: String| BindingError::new(ErrorTag::HttpError, format!("not the node's answer: {e}"));
    Ok(match self.decode {
      Decode::Send => {
        let keys = RequestKeys::from_json(text).map_err(|e| malformed(e.to_string()))?;
        Js::Array(
          keys
            .request_keys
            .iter()
            .map(|k| {
              Js::object([
                ("requestKey", Js::String(k.to_text())),
                ("chainId", Js::optional_string(self.chain.clone())),
                ("networkId", Js::string(self.network.clone())),
              ])
            })
            .collect(),
        )
      },
      Decode::Local { preflight } => {
        let result = if preflight {
          CommandResult::from_preflight_json(text)
        } else {
          CommandResult::from_json(text)
        };
        result_js(&result.map_err(|e| malformed(e.to_string()))?)
      },
      Decode::Poll => {
        let polled = PollResponse::from_json(text).map_err(|e| malformed(e.to_string()))?;
        Js::Object(
          polled
            .results
            .iter()
            .map(|r| (r.req_key.to_text(), result_js(r)))
            .collect(),
        )
      },
      Decode::Listen => result_js(&CommandResult::from_json(text).map_err(|e| malformed(e.to_string()))?),
      Decode::Spv => match &Json::parse(text) {
        Some(Json::String(proof)) => Js::String(proof.clone()),
        _ => return Err(malformed("an SPV proof is a JSON string".to_owned())),
      },
      Decode::Cut => Js::from_plain_json(&Json::parse(text).ok_or_else(|| malformed("not JSON".to_owned()))?),
    })
  }
}

/// A command's result as JavaScript; values without their types, which
/// `retype` gives a generated call's result. `json` is the result as the
/// node encodes it, for a host that hands it back to Rust.
pub(crate) fn result_js(r: &CommandResult) -> Js {
  let result = match &r.result {
    PactResult::Success(v) => Js::object([("status", Js::string("success")), ("data", to_js(v, None))]),
    PactResult::Failure(e) => Js::object([
      ("status", Js::string("failure")),
      (
        "error",
        Js::object([
          ("type", Js::string(e.error_type.clone())),
          ("message", Js::string(e.message.clone())),
          ("info", Js::String(e.info.to_string())),
        ]),
      ),
    ]),
  };
  Js::object([
    ("requestKey", Js::String(r.req_key.to_text())),
    ("result", result),
    ("gas", Js::count(r.gas)),
    ("txId", r.tx_id.map_or(Js::Null, Js::count)),
    ("logs", Js::optional_string(r.logs.map(PactHash::to_text))),
    ("continuation", r.continuation.as_ref().map_or(Js::Null, continuation)),
    ("metaData", r.meta_data.as_ref().map_or(Js::Null, Js::from_plain_json)),
    (
      "events",
      Js::Array(
        r.events
          .iter()
          .map(|e| {
            Js::object([
              ("name", Js::string(e.name.clone())),
              ("module", Js::String(e.module.to_string())),
              ("moduleHash", Js::String(e.module_hash.to_string())),
              ("params", Js::Array(e.params.iter().map(|p| to_js(p, None)).collect())),
            ])
          })
          .collect(),
      ),
    ),
    ("json", Js::String(r.to_json())),
  ])
}

fn continuation(e: &DefPactExec) -> Js {
  Js::object([
    ("pactId", Js::String(e.id.0.to_string())),
    ("step", Js::count(u64::from(e.step))),
    ("stepCount", Js::count(u64::from(e.step_count))),
    ("stepHasRollback", Js::Bool(e.step_has_rollback)),
    (
      "continuation",
      Js::object([
        ("def", Js::String(e.continuation.name.to_string())),
        (
          "args",
          Js::Array(e.continuation.args.iter().map(|a| to_js(a, None)).collect()),
        ),
      ]),
    ),
    (
      "yield",
      e.yield_.as_ref().map_or(Js::Null, |y| {
        Js::object([
          ("data", to_js(&pactbox_value::PactValue::Object(y.data.clone()), None)),
          (
            "provenance",
            y.provenance.as_ref().map_or(Js::Null, |p| {
              Js::object([
                ("targetChainId", Js::String(p.target_chain.to_string())),
                ("moduleHash", Js::String(p.module_hash.to_string())),
              ])
            }),
          ),
          (
            "source",
            Js::optional_string(y.source_chain.as_ref().map(ToString::to_string)),
          ),
        ])
      }),
    ),
  ])
}

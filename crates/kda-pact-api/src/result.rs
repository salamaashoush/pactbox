//! Command results as the reference's request API and chainweb encode them.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use kda_pact_crypto::PactHash;
use kda_pact_db::codec::defpact_exec_from_json;
use kda_pact_db::{DefPactContinuation, DefPactExec, NestedDefPactExec, Yield};
use kda_pact_value::PactValue;
use kda_pact_value::json::Json;
use kda_pact_value::names::{DefPactId, FullyQualifiedName, ModuleHash, ModuleName, NamespaceName, QualifiedName};
#[cfg(feature = "vm")]
use kda_pact_vm::{ErrorKind, EvalError, PactError, TxResult};

use crate::command::decode_hash;
use crate::json::{self, At, DecodeError, Decoded, ObjectWriter, array, fail, optional_string, string, write_json};

/// A result's request key: the hash of the command it ran, or the key
/// Chainweb gives a block's coinbase, which is the text of the parent
/// block's hash taken as bytes. Written as unpadded base64url of its bytes.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestKey(Arc<[u8]>);

impl RequestKey {
  #[must_use]
  pub fn from_bytes(bytes: impl Into<Arc<[u8]>>) -> Self {
    Self(bytes.into())
  }

  #[must_use]
  pub fn as_bytes(&self) -> &[u8] {
    &self.0
  }

  /// The command hash the key is, unless it is not 32 bytes.
  #[must_use]
  pub fn hash(&self) -> Option<PactHash> {
    <[u8; 32]>::try_from(&*self.0).ok().map(PactHash::from_bytes)
  }

  #[must_use]
  pub fn to_text(&self) -> String {
    kda_pact_crypto::encode_base64url(&self.0)
  }
}

impl From<PactHash> for RequestKey {
  fn from(h: PactHash) -> Self {
    Self(Arc::from(&h.as_bytes()[..]))
  }
}

impl PartialEq<PactHash> for RequestKey {
  fn eq(&self, other: &PactHash) -> bool {
    *self.0 == other.as_bytes()[..]
  }
}

impl fmt::Display for RequestKey {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.to_text())
  }
}

impl fmt::Debug for RequestKey {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "RequestKey({self})")
  }
}

/// The outcome of running one command.
#[derive(Clone, Debug)]
pub struct CommandResult {
  pub req_key: RequestKey,
  pub tx_id: Option<u64>,
  pub result: PactResult,
  pub gas: u64,
  /// The hash of the transaction's write log.
  pub logs: Option<PactHash>,
  /// The defpact the command started or continued.
  pub continuation: Option<DefPactExec>,
  /// Platform data chainweb attaches (block height, hash and time).
  pub meta_data: Option<Json>,
  pub events: Vec<PactEvent>,
}

#[derive(Clone, Debug)]
pub enum PactResult {
  Success(PactValue),
  Failure(OnChainError),
}

/// A failed transaction's error as it is recorded on chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnChainError {
  /// `SyntaxError`, `EvalError` or `TxFailure`.
  pub error_type: String,
  /// The error text, already bounded to the reference's 256 characters.
  pub message: String,
  pub info: ErrorInfo,
}

/// Where an error happened: the innermost user function on the call stack
/// (or the top level) and a line number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorInfo {
  pub origin: Option<FullyQualifiedName>,
  pub line: u64,
}

/// An event a transaction emitted.
#[derive(Clone, Debug)]
pub struct PactEvent {
  pub name: String,
  pub params: Vec<PactValue>,
  pub module: ModuleName,
  pub module_hash: ModuleHash,
}

/// How a host reports a transaction that failed, where the reference's
/// server and Chainweb differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureReport {
  /// `pact -s`: a failure reports no gas. A program that ran no top-level
  /// form fails with `empty input` but keeps its gas, logs and
  /// transaction id.
  Server,
  /// Chainweb: a failure, an empty program's included, reports the whole
  /// gas limit and nothing else.
  Chain { gas_limit: u64 },
}

impl CommandResult {
  /// The result of the transaction `tx` ran for the command `req_key`.
  #[cfg(feature = "vm")]
  #[must_use]
  pub fn from_tx_result(req_key: impl Into<RequestKey>, tx: TxResult, report: FailureReport) -> Self {
    let req_key = req_key.into();
    let failure_gas = match report {
      FailureReport::Server => 0,
      FailureReport::Chain { gas_limit } => gas_limit,
    };
    let logs = tx.logs_hash();
    let values = match tx.result {
      Ok(values) => values,
      Err(e) => return Self::failure(req_key, &e, failure_gas),
    };
    let result = match (values.last(), report) {
      (Some(v), _) => PactResult::Success(v.to_pact_value()),
      (None, FailureReport::Server) => PactResult::Failure(OnChainError::of(&empty_input())),
      (None, FailureReport::Chain { .. }) => return Self::failure(req_key, &empty_input(), failure_gas),
    };
    Self {
      req_key,
      tx_id: tx.tx_id.map(|t| t.0),
      result,
      gas: tx.gas,
      logs,
      continuation: tx.continuation,
      meta_data: None,
      events: tx
        .events
        .into_iter()
        .map(|e| PactEvent {
          name: e.name.to_string(),
          params: e.args,
          module: e.module,
          module_hash: e.module_hash,
        })
        .collect(),
    }
  }

  /// A command that failed: `gas` and nothing else besides the error.
  #[cfg(feature = "vm")]
  #[must_use]
  pub fn failure(req_key: impl Into<RequestKey>, e: &PactError, gas: u64) -> Self {
    Self {
      req_key: req_key.into(),
      tx_id: None,
      result: PactResult::Failure(OnChainError::of(e)),
      gas,
      logs: None,
      continuation: None,
      meta_data: None,
      events: Vec::new(),
    }
  }

  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::new();
    self.write_json(&mut out);
    out
  }

  /// Reads back what [`to_json`](Self::to_json) writes, as block outputs
  /// and `/poll` answers hold it. The error's call stack, always written
  /// empty, is not read.
  ///
  /// # Errors
  ///
  /// Text that is not such a result, with aeson's message and path.
  pub fn from_json(text: impl AsRef<[u8]>) -> Result<Self, DecodeError> {
    json::decode(text.as_ref(), Self::decode)
  }

  /// The result in a preflight `/local` answer,
  /// `{"preflightResult": ..., "preflightWarnings": [...]}`.
  ///
  /// # Errors
  ///
  /// Text that is not such an answer, with aeson's message and path.
  pub fn from_preflight_json(text: impl AsRef<[u8]>) -> Result<Self, DecodeError> {
    json::decode(text.as_ref(), |at| {
      let o = at.object("LocalResult")?;
      Self::decode(o.required("preflightResult")?.at())
    })
  }

  pub(crate) fn decode(at: At<'_>) -> Decoded<Self> {
    {
      let o = at.object("CommandResult")?;
      let optional = |key| o.optional(key);
      Ok(Self {
        req_key: request_key(o.required("reqKey")?.at())?,
        tx_id: optional("txId").map(|m| word(m.at())).transpose()?,
        result: pact_result(o.required("result")?.at())?,
        gas: word(o.required("gas")?.at())?,
        logs: optional("logs").map(|m| decode_hash(m.at())).transpose()?,
        continuation: optional("continuation")
          .map(|m| match defpact_exec_from_json(m.json) {
            Some(exec) => Ok(exec),
            None => fail(&m.path, "parsing DefPactExec failed"),
          })
          .transpose()?,
        meta_data: optional("metaData").map(|m| m.json.clone()),
        events: optional("events")
          .map(|m| m.at().list(event))
          .transpose()?
          .unwrap_or_default(),
      })
    }
  }

  pub(crate) fn write_json(&self, out: &mut String) {
    let mut o = ObjectWriter::new(out);
    o.key("gas").push_str(&self.gas.to_string());
    self.result.write_json(o.key("result"));
    string(o.key("reqKey"), &self.req_key.to_text());
    optional_string(o.key("logs"), self.logs.map(PactHash::to_text).as_deref());
    if !self.events.is_empty() {
      array(o.key("events"), &self.events, |out, e| e.write_json(out));
    }
    match &self.meta_data {
      Some(j) => write_json(o.key("metaData"), j),
      None => o.key("metaData").push_str("null"),
    }
    match &self.continuation {
      Some(c) => defpact_exec(o.key("continuation"), c),
      None => o.key("continuation").push_str("null"),
    }
    match self.tx_id {
      Some(t) => o.key("txId").push_str(&t.to_string()),
      None => o.key("txId").push_str("null"),
    }
    o.finish();
  }
}

/// What `describe-module` answers for a module or interface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleDescription {
  /// The hash in base64url.
  pub hash: String,
  /// The form's source as it was deployed.
  pub code: String,
}

impl ModuleDescription {
  /// Reads the result of `(describe-module "<name>")`: `None` when the
  /// chain has no such module, which it says with `Cannot find module`.
  ///
  /// # Errors
  ///
  /// Any other failure, or a value that is not a description.
  pub fn from_result(result: &PactResult) -> Result<Option<Self>, String> {
    match result {
      PactResult::Failure(e) if e.message.starts_with("Cannot find module") => Ok(None),
      PactResult::Failure(e) => Err(e.message.clone()),
      PactResult::Success(PactValue::Object(o)) => {
        let text = |field: &str| match o.get(field) {
          Some(PactValue::String(s)) => Some(s.to_string()),
          _ => None,
        };
        Ok(Some(Self {
          hash: text("hash").ok_or("describe-module gave no hash")?,
          code: text("code").ok_or("describe-module gave no code")?,
        }))
      },
      PactResult::Success(v) => Err(format!("describe-module gave {}", v.render_show())),
    }
  }
}

impl PactResult {
  fn write_json(&self, out: &mut String) {
    let mut o = ObjectWriter::new(out);
    match self {
      Self::Success(v) => {
        string(o.key("status"), "success");
        o.key("data").push_str(&v.to_stable_json());
      },
      Self::Failure(e) => {
        string(o.key("status"), "failure");
        e.write_json(o.key("error"));
      },
    }
    o.finish();
  }
}

impl OnChainError {
  /// How the chain records `e`.
  #[cfg(feature = "vm")]
  #[must_use]
  pub fn of(e: &PactError) -> Self {
    Self {
      error_type: e.on_chain_type().to_owned(),
      message: e.on_chain_message(),
      info: ErrorInfo {
        origin: e.stack.last().map(|f| f.name.clone()),
        line: u64::from(e.span.start.line),
      },
    }
  }

  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::new();
    self.write_json(&mut out);
    out
  }

  /// The call stack is always written empty.
  fn write_json(&self, out: &mut String) {
    let mut o = ObjectWriter::new(out);
    o.key("callStack").push_str("[]");
    string(o.key("type"), &self.error_type);
    string(o.key("message"), &self.message);
    string(o.key("info"), &self.info.to_string());
    o.finish();
  }
}

/// `<toplevel>:<line>` or `<ns.module.name.{hash}>:<line>`.
impl std::fmt::Display for ErrorInfo {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match &self.origin {
      None => write!(f, "<toplevel>:{}", self.line),
      Some(fqn) => write!(f, "{fqn}.{{{}}}:{}", fqn.hash, self.line),
    }
  }
}

impl PactEvent {
  fn write_json(&self, out: &mut String) {
    let mut o = ObjectWriter::new(out);
    array(o.key("params"), &self.params, |out, v| {
      out.push_str(&v.to_stable_json());
    });
    string(o.key("name"), &self.name);
    o.key("module").push_str(&self.module.to_stable_json());
    string(o.key("moduleHash"), &self.module_hash.to_string());
    o.finish();
  }
}

/// The fields a running defpact and a nested one share.
struct ExecFields<'a> {
  step_count: u32,
  yield_: Option<&'a Yield>,
  step: u32,
  id: &'a DefPactId,
  continuation: &'a DefPactContinuation,
  step_has_rollback: Option<bool>,
  nested: &'a BTreeMap<DefPactId, NestedDefPactExec>,
}

fn defpact_exec(out: &mut String, e: &DefPactExec) {
  exec_fields(
    out,
    &ExecFields {
      step_count: e.step_count,
      yield_: e.yield_.as_ref(),
      step: e.step,
      id: &e.id,
      continuation: &e.continuation,
      step_has_rollback: Some(e.step_has_rollback),
      nested: &e.nested,
    },
  );
}

fn nested_exec(out: &mut String, e: &NestedDefPactExec) {
  exec_fields(
    out,
    &ExecFields {
      step_count: e.step_count,
      yield_: e.yield_.as_ref(),
      step: e.step,
      id: &e.id,
      continuation: &e.continuation,
      step_has_rollback: None,
      nested: &e.nested,
    },
  );
}

/// `executed` is a compatibility field, always `null`.
fn exec_fields(out: &mut String, e: &ExecFields<'_>) {
  let mut o = ObjectWriter::new(out);
  if !e.nested.is_empty() {
    let mut n = ObjectWriter::new(o.key("nested"));
    for (id, nested) in e.nested {
      nested_exec(n.key(&id.0), nested);
    }
    n.finish();
  }
  o.key("executed").push_str("null");
  string(o.key("pactId"), &e.id.0);
  if let Some(r) = e.step_has_rollback {
    o.key("stepHasRollback").push_str(if r { "true" } else { "false" });
  }
  o.key("step").push_str(&e.step.to_string());
  match e.yield_ {
    Some(y) => yield_json(o.key("yield"), y),
    None => o.key("yield").push_str("null"),
  }
  {
    let mut c = ObjectWriter::new(o.key("continuation"));
    array(c.key("args"), &e.continuation.args, |out, v| {
      out.push_str(&v.to_stable_json());
    });
    string(c.key("def"), &e.continuation.name.to_string());
    c.finish();
  }
  o.key("stepCount").push_str(&e.step_count.to_string());
  o.finish();
}

fn yield_json(out: &mut String, y: &Yield) {
  let mut o = ObjectWriter::new(out);
  o.key("data")
    .push_str(&PactValue::Object(y.data.clone()).to_stable_json());
  match &y.provenance {
    Some(p) => {
      let mut po = ObjectWriter::new(o.key("provenance"));
      string(po.key("targetChainId"), &p.target_chain);
      string(po.key("moduleHash"), &p.module_hash.to_string());
      po.finish();
    },
    None => o.key("provenance").push_str("null"),
  }
  if let Some(s) = &y.source_chain {
    string(o.key("source"), s);
  }
  o.finish();
}

#[cfg(feature = "vm")]
fn empty_input() -> PactError {
  PactError::new(
    ErrorKind::Eval(EvalError::Unhandled("empty input".into())),
    Vec::new(),
    kda_pact_ir::Span::default(),
  )
}

/// A `Word` or `Word64`, which reach 2^64 - 1, past an `Int`.
fn word(at: At<'_>) -> Decoded<u64> {
  if let Json::Number(n) = at.json
    && let Some(d) = kda_pact_value::json::decimal_from_number(n)
    && let whole = d.normalize()
    && whole.places() == 0
    && let Ok(w) = u64::try_from(whole.mantissa().to_big())
  {
    return Ok(w);
  }
  let n = json::int(at)?;
  fail(at.path, format!("parsing Word failed, negative {n}"))
}

fn pact_result(at: At<'_>) -> Decoded<PactResult> {
  let o = at.object("PactResult")?;
  match o.required("status")?.at().text()? {
    "success" => Ok(PactResult::Success(json::pact_value(o.required("data")?.at())?)),
    "failure" => {
      let e = o.required("error")?;
      let e = e.at().object("OnChainError")?;
      let info = e.required("info")?;
      Ok(PactResult::Failure(OnChainError {
        error_type: e.required("type")?.at().text()?.to_owned(),
        message: e.required("message")?.at().text()?.to_owned(),
        info: match error_info(info.at().text()?) {
          Some(i) => i,
          None => return fail(&info.path, "parsing ErrorInfo failed"),
        },
      }))
    },
    _ => fail(at.path, "parsing PactResult failed"),
  }
}

/// The inverse of [`ErrorInfo`]'s `Display`.
fn error_info(text: &str) -> Option<ErrorInfo> {
  let (origin, line) = text.rsplit_once(':')?;
  let line = line.parse().ok()?;
  if origin == "<toplevel>" {
    return Some(ErrorInfo { origin: None, line });
  }
  let (qualified, hash) = origin.strip_suffix('}')?.rsplit_once(".{")?;
  let qn = QualifiedName::parse(qualified)?;
  Some(ErrorInfo {
    origin: Some(FullyQualifiedName {
      module: qn.module,
      name: qn.name,
      hash: module_hash(PactHash::parse(hash)?),
    }),
    line,
  })
}

fn event(at: At<'_>) -> Decoded<PactEvent> {
  let o = at.object("PactEvent")?;
  let module = o.required("module")?;
  let m = module.at().object("ModuleName")?;
  let namespace = m
    .optional("namespace")
    .map(|n| n.at().text().map(|t| NamespaceName(t.into())))
    .transpose()?;
  Ok(PactEvent {
    name: o.required("name")?.at().text()?.to_owned(),
    params: o.required("params")?.at().list(json::pact_value)?,
    module: ModuleName::new(m.required("name")?.at().text()?, namespace),
    module_hash: module_hash(decode_hash(o.required("moduleHash")?.at())?),
  })
}

fn module_hash(h: PactHash) -> ModuleHash {
  ModuleHash(kda_pact_value::Hash(h.as_bytes().to_vec().into()))
}

/// A hash of any length, as Pact reads a request key.
fn request_key(at: At<'_>) -> Decoded<RequestKey> {
  let text = at.text_named("Hash")?;
  match kda_pact_crypto::decode_base64url(text.as_bytes()) {
    Ok(bytes) => Ok(RequestKey::from_bytes(bytes)),
    Err(e) => fail(at.path, e.to_string()),
  }
}

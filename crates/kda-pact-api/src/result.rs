//! Command results as the reference's request API and chainweb encode them.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_crypto::PactHash;
use kda_pact_value::json::Json;
use kda_pact_value::names::QualifiedName;
use kda_pact_value::names::{DefPactId, FullyQualifiedName, ModuleHash, ModuleName};
use kda_pact_value::value::Object;
use kda_pact_value::{PactValue, Text};

use crate::json::{ObjectWriter, array, optional_string, string, write_json};

/// The outcome of running one command.
#[derive(Clone, Debug)]
pub struct CommandResult {
  pub req_key: PactHash,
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

impl CommandResult {
  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::new();
    self.write_json(&mut out);
    out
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

/// The state of the defpact a command started or continued.
#[derive(Clone, Debug)]
pub struct DefPactExec {
  pub step_count: u32,
  pub yield_: Option<Yield>,
  pub step: u32,
  pub id: DefPactId,
  pub continuation: DefPactContinuation,
  pub step_has_rollback: bool,
  pub nested: BTreeMap<DefPactId, NestedDefPactExec>,
}

/// A nested defpact's state, kept inside its parent's.
#[derive(Clone, Debug)]
pub struct NestedDefPactExec {
  pub step_count: u32,
  pub yield_: Option<Yield>,
  pub step: u32,
  pub id: DefPactId,
  pub continuation: DefPactContinuation,
  pub nested: BTreeMap<DefPactId, NestedDefPactExec>,
}

/// The defpact being run and the arguments it started with.
#[derive(Clone, Debug)]
pub struct DefPactContinuation {
  pub name: QualifiedName,
  pub args: Vec<PactValue>,
}

/// What a step yields, and for a cross-chain yield where it may resume.
#[derive(Clone, Debug)]
pub struct Yield {
  pub data: Arc<Object>,
  pub provenance: Option<Provenance>,
  pub source_chain: Option<Text>,
}

#[derive(Clone, Debug)]
pub struct Provenance {
  pub target_chain: Text,
  pub module_hash: ModuleHash,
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

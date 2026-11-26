//! The one writer: a thread that owns the evaluator and its database and
//! runs commands in the order requests submit them, recording each result
//! before the request that submitted it is answered.

use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use kda_pact_api::{Command, CommandResult, ErrorInfo, OnChainError, PactEvent, PactResult, PactRpc, Signer, Verifier};
use kda_pact_crypto::PactHash;
use kda_pact_db::{DbError, ExecutionMode, PactDb};
use kda_pact_db_sqlite::{Pragmas, SqliteDb};
use kda_pact_ir::{Locations, Span};
use kda_pact_value::{Hash, Text};
use kda_pact_vm::state::{DefPactStep, QualCap};
use kda_pact_vm::{ErrorKind, EvalError, Machine, PactError, TxEnv, TxResult};
use tokio::sync::oneshot;

use crate::history::{History, HistoryWriter, ResultJson};

/// Why a submission was not recorded.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Refusal {
  /// The request key already has a result. The command has run anyway,
  /// and in a `/send` its writes are kept, as in the reference.
  Submitted(PactHash),
  /// The executor is gone or its history table failed.
  Internal,
}

pub(crate) enum Job {
  /// Runs each command transactionally, stopping at the first whose key
  /// already has a result; the commands before it stay recorded.
  Send {
    cmds: Vec<Command>,
    reply: oneshot::Sender<Result<Vec<PactHash>, Refusal>>,
  },
  /// Runs a command in local mode; its result is recorded all the same.
  Local {
    cmd: Command,
    reply: oneshot::Sender<Result<ResultJson, Refusal>>,
  },
}

/// Where the Pact database lives.
#[derive(Clone, Debug)]
pub(crate) enum Store {
  Memory,
  /// The database file, `pactdb.sqlite` in the persistence directory.
  File(PathBuf),
}

/// Starts the executor over `store` and returns its queue once the
/// database is open.
///
/// # Errors
///
/// The database or its history table failing to open.
pub(crate) fn spawn(store: Store, history: Arc<History>) -> Result<mpsc::Sender<Job>, String> {
  let (jobs, queue) = mpsc::channel::<Job>();
  let (ready, opened) = mpsc::channel::<Result<(), String>>();
  std::thread::Builder::new()
    .name("pact-executor".to_owned())
    .spawn(move || {
      let opened = open(&store, history);
      let (mut machine, writer) = match opened {
        Ok(state) => {
          let _ = ready.send(Ok(()));
          state
        },
        Err(e) => {
          let _ = ready.send(Err(e));
          return;
        },
      };
      while let Ok(job) = queue.recv() {
        run(&mut machine, &writer, job);
      }
    })
    .map_err(|e| e.to_string())?;
  opened.recv().map_err(|e| e.to_string())??;
  Ok(jobs)
}

fn open(store: &Store, history: Arc<History>) -> Result<(Machine, HistoryWriter), String> {
  let db_error = |e: DbError| format!("{e:?}");
  let (db, writer) = match store {
    Store::Memory => (
      SqliteDb::open_in_memory(Locations::Line).map_err(db_error)?,
      HistoryWriter::in_memory(history),
    ),
    Store::File(path) => (
      SqliteDb::open(path, Pragmas::Unchanged, Locations::Line).map_err(db_error)?,
      HistoryWriter::open(history, path).map_err(|e| e.to_string())?,
    ),
  };
  let db: Box<dyn PactDb> = Box::new(db);
  Ok((Machine::new(db, TxEnv::new(Hash(Vec::new().into()))), writer))
}

fn run(machine: &mut Machine, writer: &HistoryWriter, job: Job) {
  match job {
    Job::Send { cmds, reply } => {
      let mut keys = Vec::with_capacity(cmds.len());
      for cmd in &cmds {
        match record(writer, &execute(machine, cmd, ExecutionMode::Transactional)) {
          Ok(_) => keys.push(cmd.hash),
          Err(refusal) => {
            let _ = reply.send(Err(refusal));
            return;
          },
        }
      }
      let _ = reply.send(Ok(keys));
    },
    Job::Local { cmd, reply } => {
      let _ = reply.send(record(writer, &execute(machine, &cmd, ExecutionMode::Local)));
    },
  }
}

fn record(writer: &HistoryWriter, result: &CommandResult) -> Result<ResultJson, Refusal> {
  let json: ResultJson = result.to_json().into();
  match writer.insert(result.req_key, json.clone()) {
    Ok(true) => Ok(json),
    Ok(false) => Err(Refusal::Submitted(result.req_key)),
    Err(_) => Err(Refusal::Internal),
  }
}

/// Runs one command on `machine` as the reference's server does, and
/// returns the result it records.
///
/// The command is verified first (payload, code, hash, signatures); a
/// failure is an `EvalError` result and nothing runs. Otherwise its exec
/// code or continuation step runs as one transaction in `mode`, with the
/// command's data, signers and verifiers, free gas, default public data,
/// the simple namespace policy and no execution flags; a continuation that
/// carries a proof fails, as no SPV support is configured. The result's
/// request key is the hash the command claims, even when verification
/// rejected it. A failed result reports no gas, logs, events, continuation
/// or transaction id; one whose code held no top-level form fails with
/// `empty input` but keeps its logs and transaction id.
///
/// `machine` keeps its database between calls; its transaction
/// environment is replaced on each.
pub fn execute(machine: &mut Machine, cmd: &Command, mode: ExecutionMode) -> CommandResult {
  let verified = match cmd.verify() {
    Ok(v) => v,
    Err(e) => return failed(cmd.hash, &unhandled(e.to_string())),
  };
  let payload = verified.payload;
  let mut env = TxEnv::new(Hash(cmd.hash.as_bytes().to_vec().into()));
  env.mode = mode;
  env.signers = payload.signers.into_iter().map(signer).collect();
  for v in payload.verifiers.into_iter().flatten() {
    let Verifier { name, clist, .. } = v;
    let caps = env.verifiers.entry(name.into()).or_default();
    for cap in clist {
      let cap = QualCap {
        name: cap.name,
        args: cap.args,
      };
      if !caps.contains(&cap) {
        caps.push(cap);
      }
    }
  }
  let tx = match payload.rpc {
    PactRpc::Exec(e) => {
      env.data = e.data;
      machine.set_tx_env(env);
      machine.exec(&e.code)
    },
    PactRpc::Continuation(c) => {
      if c.proof.is_some() {
        let e = PactError::new(
          ErrorKind::Eval(EvalError::Continuation(
            "Cross-chain continuations not supported".into(),
          )),
          Vec::new(),
          Span::default(),
        );
        return failed(cmd.hash, &e);
      }
      env.data = c.data;
      machine.set_tx_env(env);
      machine.continue_pact(
        DefPactStep {
          step: c.step,
          rollback: c.rollback,
          id: c.pact_id,
          resume: None,
        },
        None,
      )
    },
  };
  command_result(cmd.hash, tx)
}

/// A signer's key and the capabilities it signed for; a later signer with
/// the same key replaces an earlier one.
fn signer(s: Signer) -> (Text, Vec<QualCap>) {
  let mut caps: Vec<QualCap> = Vec::with_capacity(s.clist.len());
  for c in s.clist {
    let cap = QualCap {
      name: c.name,
      args: c.args,
    };
    if !caps.contains(&cap) {
      caps.push(cap);
    }
  }
  (s.pub_key.into(), caps)
}

fn unhandled(message: String) -> PactError {
  PactError::new(
    ErrorKind::Eval(EvalError::Unhandled(message.into())),
    Vec::new(),
    Span::default(),
  )
}

/// The result of a transaction that ran. One that ran no top-level form
/// fails with `empty input` but keeps its logs and transaction id.
fn command_result(req_key: PactHash, tx: TxResult) -> CommandResult {
  let logs = tx.logs_hash();
  let values = match tx.result {
    Ok(values) => values,
    Err(e) => return failed(req_key, &e),
  };
  let result = match values.last() {
    Some(v) => PactResult::Success(v.to_pact_value()),
    None => PactResult::Failure(on_chain(&unhandled("empty input".to_owned()))),
  };
  CommandResult {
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

/// A failed command reports no gas, logs, events, continuation or
/// transaction id.
fn failed(req_key: PactHash, e: &PactError) -> CommandResult {
  CommandResult {
    req_key,
    tx_id: None,
    result: PactResult::Failure(on_chain(e)),
    gas: 0,
    logs: None,
    continuation: None,
    meta_data: None,
    events: Vec::new(),
  }
}

fn on_chain(e: &PactError) -> OnChainError {
  OnChainError {
    error_type: e.on_chain_type().to_owned(),
    message: e.on_chain_message(),
    info: ErrorInfo {
      origin: e.stack.last().map(|f| f.name.clone()),
      line: u64::from(e.span.start.line),
    },
  }
}

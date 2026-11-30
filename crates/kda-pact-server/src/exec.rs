//! The Pact writer for `pact -s`: a dedicated thread owns the evaluator and
//! its database, running `/send` and `/local` commands one at a time in order
//! while HTTP serving, `/poll`, `/listen` and `/version` run concurrently on
//! the multi-threaded Tokio runtime.

use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use kda_pact_api::{Command, CommandResult, FailureReport, PactRpc, Signer, Verifier};
use kda_pact_crypto::PactHash;
use kda_pact_db::{DbError, ExecutionMode, MemoryDb, PactDb, WriteSemantics};
use kda_pact_db_sqlite::{Pragmas, SqliteDb};
use kda_pact_ir::{Locations, Span};
use kda_pact_value::{Hash, Text};
use kda_pact_vm::state::{DefPactStep, QualCap};
use kda_pact_vm::{ErrorKind, EvalError, Machine, PactError, TxEnv};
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

/// Where the Pact database lives.
#[derive(Clone, Debug)]
pub(crate) enum Store {
  Memory,
  /// The database file, `pactdb.sqlite` in the persistence directory.
  File(PathBuf),
}

enum Work {
  Send(Vec<Command>, oneshot::Sender<Result<Vec<PactHash>, Refusal>>),
  Local(Command, oneshot::Sender<Result<ResultJson, Refusal>>),
}

/// Cloneable handle to the dedicated `pact -s` evaluator thread.
#[derive(Clone)]
pub(crate) struct ExecutorHandle {
  tx: mpsc::Sender<Work>,
}

impl ExecutorHandle {
  pub(crate) async fn send(&self, cmds: Vec<Command>) -> Result<Vec<PactHash>, Refusal> {
    let (reply_tx, reply_rx) = oneshot::channel();
    self
      .tx
      .send(Work::Send(cmds, reply_tx))
      .map_err(|_| Refusal::Internal)?;
    reply_rx.await.map_err(|_| Refusal::Internal)?
  }

  pub(crate) async fn local(&self, cmd: Command) -> Result<ResultJson, Refusal> {
    let (reply_tx, reply_rx) = oneshot::channel();
    self
      .tx
      .send(Work::Local(cmd, reply_tx))
      .map_err(|_| Refusal::Internal)?;
    reply_rx.await.map_err(|_| Refusal::Internal)?
  }
}

/// Starts the dedicated evaluator thread over `store`.
///
/// # Errors
///
/// The database or its history table failing to open.
pub(crate) fn spawn(store: Store, history: Arc<History>) -> Result<ExecutorHandle, String> {
  let (tx, rx) = mpsc::channel::<Work>();
  let (ready, opened) = mpsc::channel::<Result<(), String>>();
  std::thread::Builder::new()
    .name("pact-server-exec".to_owned())
    .spawn(move || {
      let (mut machine, writer) = match open(&store, history) {
        Ok(opened) => {
          let _ = ready.send(Ok(()));
          opened
        },
        Err(e) => {
          let _ = ready.send(Err(e));
          return;
        },
      };
      while let Ok(work) = rx.recv() {
        match work {
          Work::Send(cmds, reply) => {
            let mut keys = Vec::with_capacity(cmds.len());
            let mut res = Ok(());
            for cmd in &cmds {
              match record(
                &writer,
                cmd.hash,
                &execute(&mut machine, cmd, ExecutionMode::Transactional),
              ) {
                Ok(_) => keys.push(cmd.hash),
                Err(e) => {
                  res = Err(e);
                  break;
                },
              }
            }
            let _ = reply.send(res.map(|()| keys));
          },
          Work::Local(cmd, reply) => {
            let res = record(&writer, cmd.hash, &execute(&mut machine, &cmd, ExecutionMode::Local));
            let _ = reply.send(res);
          },
        }
      }
    })
    .map_err(|e| e.to_string())?;
  opened.recv().map_err(|e| e.to_string())??;
  Ok(ExecutorHandle { tx })
}

fn open(store: &Store, history: Arc<History>) -> Result<(Machine, HistoryWriter), String> {
  let db_error = |e: DbError| format!("{e:?}");
  let (db, writer): (Box<dyn PactDb>, HistoryWriter) = match store {
    Store::Memory => (
      Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)),
      HistoryWriter::in_memory(history),
    ),
    Store::File(path) => (
      Box::new(SqliteDb::open(path, Pragmas::Wal, Locations::Line).map_err(db_error)?),
      HistoryWriter::open(history, path).map_err(|e| e.to_string())?,
    ),
  };
  Ok((Machine::new(db, TxEnv::new(Hash(Vec::new().into()))), writer))
}

/// Records a result under the hash its command claims.
fn record(writer: &HistoryWriter, key: PactHash, result: &CommandResult) -> Result<ResultJson, Refusal> {
  let json: ResultJson = result.to_json().into();
  match writer.insert(key, json.clone()) {
    Ok(true) => Ok(json),
    Ok(false) => Err(Refusal::Submitted(key)),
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
    Err(e) => return CommandResult::failure(cmd.hash, &unhandled(e.to_string()), 0),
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
      match &verified.code {
        Some(parsed) => machine.exec_parsed(&e.code, parsed),
        None => machine.exec(&e.code),
      }
    },
    PactRpc::Continuation(c) => {
      env.data = c.data;
      machine.set_tx_env(env);
      let step = DefPactStep {
        step: c.step,
        rollback: c.rollback,
        id: c.pact_id,
        resume: None,
      };
      machine.continue_pact(step, c.proof.as_deref())
    },
  };
  CommandResult::from_tx_result(cmd.hash, tx, FailureReport::Server)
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

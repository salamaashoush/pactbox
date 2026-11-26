//! The one writer: the server's thread owns the evaluator and its
//! database, and runs each command inline in the request that submits it,
//! recording the result before the request is answered.
//!
//! HTTP is served on that same thread, a single-threaded runtime, so a
//! request costs no hand-off between threads: handing each command to a
//! dedicated executor thread and its result back cost two thread wake-ups,
//! about 40 us, ten times the work of a trivial command. Commands run one
//! at a time either way; while one runs, other requests wait for it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use axum::Router;
use kda_pact_api::{Command, CommandResult, FailureReport, PactRpc, Signer, Verifier};
use kda_pact_crypto::PactHash;
use kda_pact_db::{DbError, ExecutionMode, PactDb};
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

struct Executor {
  machine: Machine,
  writer: HistoryWriter,
}

thread_local! {
  static EXECUTOR: RefCell<Option<Executor>> = const { RefCell::new(None) };
}

/// What the server thread serves once it is given its socket: the routes,
/// and where to report how serving ended.
pub(crate) type Serve = (std::net::TcpListener, Router, oneshot::Sender<std::io::Result<()>>);

/// Starts the server thread over `store` and returns, once the database is
/// open, where to hand it the socket to serve.
///
/// # Errors
///
/// The database or its history table failing to open.
pub(crate) fn spawn(store: Store, history: Arc<History>) -> Result<mpsc::Sender<Serve>, String> {
  spawn_server(
    move || {
      let (machine, writer) = open(&store, history)?;
      EXECUTOR.set(Some(Executor { machine, writer }));
      Ok(())
    },
    Box::new(|| {}),
  )
}

/// What a server starts on its runtime before it serves, such as a timer.
pub(crate) type Startup = Box<dyn FnOnce() + Send>;

/// Starts a server thread, runs `init` on it (which puts whatever the
/// requests use in its thread-local state) and returns, once that has
/// succeeded, where to hand it the socket to serve.
///
/// # Errors
///
/// `init`'s error, or the thread failing to start.
pub(crate) fn spawn_server(
  init: impl FnOnce() -> Result<(), String> + Send + 'static,
  startup: Startup,
) -> Result<mpsc::Sender<Serve>, String> {
  let (serve, socket) = mpsc::channel::<Serve>();
  let (ready, opened) = mpsc::channel::<Result<(), String>>();
  std::thread::Builder::new()
    .name("pact-server".to_owned())
    .spawn(move || {
      if let Err(e) = init() {
        let _ = ready.send(Err(e));
        return;
      }
      let _ = ready.send(Ok(()));
      let Ok((listener, router, done)) = socket.recv() else {
        return;
      };
      let _ = done.send(serve_here(listener, router, startup));
    })
    .map_err(|e| e.to_string())?;
  opened.recv().map_err(|e| e.to_string())??;
  Ok(serve)
}

fn serve_here(listener: std::net::TcpListener, router: Router, startup: Startup) -> std::io::Result<()> {
  tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()?
    .block_on(async {
      startup();
      axum::serve(
        tokio::net::TcpListener::from_std(listener)?,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
      )
      .await
    })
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

fn with_executor<T>(f: impl FnOnce(&mut Executor) -> Result<T, Refusal>) -> Result<T, Refusal> {
  EXECUTOR.with_borrow_mut(|e| e.as_mut().map_or(Err(Refusal::Internal), f))
}

/// Runs each command transactionally, stopping at the first whose key
/// already has a result; the commands before it stay recorded.
pub(crate) fn send(cmds: &[Command]) -> Result<Vec<PactHash>, Refusal> {
  with_executor(|e| {
    let mut keys = Vec::with_capacity(cmds.len());
    for cmd in cmds {
      record(
        &e.writer,
        cmd.hash,
        &execute(&mut e.machine, cmd, ExecutionMode::Transactional),
      )?;
      keys.push(cmd.hash);
    }
    Ok(keys)
  })
}

/// Runs a command in local mode; its result is recorded all the same.
pub(crate) fn local(cmd: &Command) -> Result<ResultJson, Refusal> {
  with_executor(|e| record(&e.writer, cmd.hash, &execute(&mut e.machine, cmd, ExecutionMode::Local)))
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

//! Our side of the comparison: what the reference server does with a
//! request, minus HTTP and its request-history table. The command is
//! decoded from JSON, verified (payload, code, hash, signatures), run as
//! one transaction, and its result encoded as JSON.

use kda_pact_api::{Command, CommandResult, FailureReport, PactResult, PactRpc};
use kda_pact_crypto::PactHash;
use kda_pact_db::{ExecutionMode, MemoryDb, PactDb, WriteSemantics};
use kda_pact_db_sqlite::SqliteDb;
use kda_pact_ir::Locations;
use kda_pact_value::{DefPactId, Hash};
use kda_pact_vm::state::{DefPactStep, QualCap};
use kda_pact_vm::{GasModel, Machine, TxEnv, TxResult};

use crate::request::Endpoint;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
  /// SQLite in memory, as the reference server without `persistDir`.
  Sqlite,
  /// The in-memory backend, which keeps rows and modules decoded.
  Memory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gas {
  /// Nothing is metered, as in the reference server.
  Free,
  /// The chain's table model with a limit no workload reaches.
  Table,
}

pub struct Node {
  machine: Machine,
  gas: Gas,
}

/// A command's outcome: whether it succeeded, and its result JSON.
#[derive(Debug)]
pub struct Outcome {
  pub ok: bool,
  pub json: String,
}

impl Node {
  /// # Errors
  ///
  /// SQLite failing to open.
  pub fn new(backend: Backend, gas: Gas) -> Result<Self, String> {
    let db: Box<dyn PactDb> = match backend {
      Backend::Sqlite => Box::new(SqliteDb::open_in_memory(Locations::Line).map_err(|e| format!("{e:?}"))?),
      Backend::Memory => Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)),
    };
    Ok(Self {
      machine: Machine::new(db, TxEnv::new(Hash(Vec::new().into()))),
      gas,
    })
  }

  /// Runs the command JSON `json` at `endpoint`. A command that fails
  /// verification yields a failed outcome, as the reference's server
  /// records one.
  #[must_use]
  pub fn submit(&mut self, json: &str, endpoint: Endpoint) -> Outcome {
    let command = match Command::from_json(json) {
      Ok(c) => c,
      Err(e) => return rejected(&e.to_string()),
    };
    let verified = match command.verify() {
      Ok(v) => v,
      Err(e) => return rejected(&e.to_string()),
    };
    let payload = verified.payload;
    let mut env = TxEnv::new(Hash(command.hash.as_bytes().to_vec().into()));
    env.mode = match endpoint {
      Endpoint::Send => ExecutionMode::Transactional,
      Endpoint::Local => ExecutionMode::Local,
    };
    if self.gas == Gas::Table {
      env.gas_model = GasModel::Table;
      env.gas_limit = Some(u64::MAX / 4);
    }
    for s in payload.signers {
      let caps = s
        .clist
        .into_iter()
        .map(|c| QualCap {
          name: c.name,
          args: c.args,
        })
        .collect();
      env.signers.insert(s.pub_key.into(), caps);
    }
    let result = match payload.rpc {
      PactRpc::Exec(e) => {
        env.data = e.data;
        self.machine.set_tx_env(env);
        match &verified.code {
          Some(parsed) => self.machine.exec_parsed(&e.code, parsed),
          None => self.machine.exec(&e.code),
        }
      },
      PactRpc::Continuation(c) => {
        env.data = c.data;
        self.machine.set_tx_env(env);
        let step = DefPactStep {
          step: c.step,
          rollback: c.rollback,
          id: DefPactId(c.pact_id.0),
          resume: None,
        };
        self.machine.continue_pact(step, None)
      },
    };
    outcome(command.hash, result)
  }

  #[must_use]
  pub fn gas(&self) -> Gas {
    self.gas
  }
}

fn outcome(req_key: PactHash, r: TxResult) -> Outcome {
  let result = CommandResult::from_tx_result(req_key, r, FailureReport::Server);
  Outcome {
    ok: matches!(result.result, PactResult::Success(_)),
    json: result.to_json(),
  }
}

fn rejected(message: &str) -> Outcome {
  Outcome {
    ok: false,
    json: message.to_owned(),
  }
}

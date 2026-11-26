//! Signed commands, built once and run unchanged by every driver.

use std::fmt::Write;

use kda_pact_api::{Command, ContMsg, ExecMsg, PactRpc, Payload, PublicMeta, SigCapability, Signer, UserSig};
use kda_pact_value::names::{DefPactId, QualifiedName};
use kda_pact_value::{PactValue, Text};

use crate::keys::Key;

/// Where a command is submitted: `/send` commits it, `/local` discards its
/// writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Endpoint {
  Send,
  Local,
}

/// A transaction to sign: its code or continuation, message data and the
/// keys that sign it with the capabilities each signature is scoped to.
#[derive(Clone, Debug)]
pub struct Tx {
  pub rpc: Rpc,
  /// Message data as JSON, which the REPL also reads as an object literal.
  pub data: String,
  pub signers: Vec<(Key, Vec<Cap>)>,
  pub endpoint: Endpoint,
}

#[derive(Clone, Debug)]
pub enum Rpc {
  Exec(String),
  Cont { pact_id: Text, step: i64 },
}

/// A capability a signature is scoped to.
#[derive(Clone, Debug)]
pub struct Cap {
  pub name: String,
  pub args: Vec<PactValue>,
}

impl Cap {
  #[must_use]
  pub fn new(name: &str, args: Vec<PactValue>) -> Self {
    Self {
      name: name.to_owned(),
      args,
    }
  }
}

impl Tx {
  /// `/send` of `code` with no data or signers.
  #[must_use]
  pub fn exec(code: impl Into<String>) -> Self {
    Self {
      rpc: Rpc::Exec(code.into()),
      data: "{}".to_owned(),
      signers: Vec::new(),
      endpoint: Endpoint::Send,
    }
  }

  /// `/send` of a continuation step of the defpact `pact_id`.
  #[must_use]
  pub fn cont(pact_id: Text, step: i64) -> Self {
    Self {
      rpc: Rpc::Cont { pact_id, step },
      data: "{}".to_owned(),
      signers: Vec::new(),
      endpoint: Endpoint::Send,
    }
  }

  #[must_use]
  pub fn data(mut self, data: String) -> Self {
    self.data = data;
    self
  }

  #[must_use]
  pub fn signer(mut self, key: &Key, caps: Vec<Cap>) -> Self {
    self.signers.push((key.clone(), caps));
    self
  }

  #[must_use]
  pub fn local(mut self) -> Self {
    self.endpoint = Endpoint::Local;
    self
  }
}

/// A command ready to submit, with the transaction it came from.
#[derive(Clone, Debug)]
pub struct Request {
  pub tx: Tx,
  pub command: Command,
  /// The command as submitted to `/local`, and inside `/send`'s batch.
  pub json: String,
}

/// Signs transactions with nonces unique to one run, so the reference
/// server's request history never sees a request key twice.
#[derive(Debug)]
pub struct Signing {
  prefix: String,
  next: u64,
}

impl Signing {
  #[must_use]
  pub fn new(prefix: impl Into<String>) -> Self {
    Self {
      prefix: prefix.into(),
      next: 0,
    }
  }

  /// Signs `tx` with every one of its signers' keys.
  ///
  /// # Errors
  ///
  /// A capability name that is not a qualified name.
  pub fn sign(&mut self, tx: Tx) -> Result<Request, String> {
    self.next += 1;
    let data = PactValue::from_stable_json(&tx.data).ok_or_else(|| format!("message data {}", tx.data))?;
    let rpc = match &tx.rpc {
      Rpc::Exec(code) => PactRpc::Exec(ExecMsg {
        code: code.clone(),
        data: data.clone(),
      }),
      Rpc::Cont { pact_id, step } => PactRpc::Continuation(ContMsg {
        pact_id: DefPactId(pact_id.clone()),
        step: *step,
        rollback: false,
        data,
        proof: None,
      }),
    };
    let mut signers = Vec::with_capacity(tx.signers.len());
    for (key, caps) in &tx.signers {
      let mut clist = Vec::with_capacity(caps.len());
      for c in caps {
        let name = QualifiedName::parse(&c.name).ok_or_else(|| format!("capability name {}", c.name))?;
        clist.push(SigCapability {
          name,
          args: c.args.clone(),
        });
      }
      signers.push(Signer {
        scheme: None,
        pub_key: key.public().to_owned(),
        address: None,
        clist,
      });
    }
    let payload = Payload {
      rpc,
      nonce: format!("{}-{}", self.prefix, self.next),
      meta: PublicMeta::default(),
      signers,
      verifiers: None,
      network_id: None,
    };
    let unsigned = Command::new(payload.to_json(), Vec::new());
    let sigs = tx
      .signers
      .iter()
      .map(|(key, _)| UserSig::Ed25519(key.sign(unsigned.hash.as_bytes())))
      .collect();
    let command = Command::new(unsigned.cmd, sigs);
    Ok(Request {
      json: command.to_json(),
      command,
      tx,
    })
  }
}

/// A `keys-all` keyset over `keys`, as message data writes one.
#[must_use]
pub fn keyset_json(keys: &[&Key]) -> String {
  let keys: Vec<String> = keys.iter().map(|k| format!("\"{}\"", k.public())).collect();
  format!("{{\"keys\":[{}],\"pred\":\"keys-all\"}}", keys.join(","))
}

/// The transactions as a REPL script: each one's data, signers and hash,
/// then its code between `begin-tx` and `commit-tx` (`rollback-tx` for
/// `/local`). The REPL checks no signatures, so none are written.
#[must_use]
pub fn repl_script<'a>(requests: impl IntoIterator<Item = &'a Request>) -> String {
  let mut out = String::new();
  for r in requests {
    let sigs: Vec<String> = r
      .tx
      .signers
      .iter()
      .map(|(key, caps)| {
        let caps: Vec<String> = caps
          .iter()
          .map(|c| {
            let args: Vec<String> = c.args.iter().map(ToString::to_string).collect();
            format!("({} {})", c.name, args.join(" "))
          })
          .collect();
        format!("{{\"key\": \"{}\", \"caps\": [{}]}}", key.public(), caps.join(", "))
      })
      .collect();
    let _ = write!(
      out,
      "(env-data {})\n(env-sigs [{}])\n(env-hash \"{}\")\n(begin-tx)\n",
      r.tx.data,
      sigs.join(", "),
      r.command.hash
    );
    match &r.tx.rpc {
      Rpc::Exec(code) => out.push_str(code),
      Rpc::Cont { pact_id, step } => {
        let _ = write!(out, "(continue-pact {step} false \"{pact_id}\")");
      },
    }
    out.push_str(match r.tx.endpoint {
      Endpoint::Send => "\n(commit-tx)\n",
      Endpoint::Local => "\n(rollback-tx)\n",
    });
  }
  out
}

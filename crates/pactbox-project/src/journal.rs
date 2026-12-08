//! The deploy journal (`docs/plans/project-and-deploy.md` section 2.5): an
//! append-only list of records, one JSON object a line, of what each run
//! planned, prepared, sent and got back. Signed commands and results are
//! public on chain; the journal holds no secret.

use std::collections::BTreeMap;
use std::fmt;

use pactbox_chainweb_version::ChainId;
use pactbox_crypto::PactHash;
use pactbox_value::json::Json;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
  /// Which network the records after it are about: its id and the hash
  /// of chain 0's genesis header.
  Network {
    network_id: String,
    genesis: String,
  },
  /// Resolved namespace bindings (home namespace -> deployed target
  /// namespace, including derived principal namespaces).
  Namespaces {
    namespaces: BTreeMap<String, String>,
  },
  Plan {
    steps: Vec<(String, String)>,
  },
  /// Written before the command is sent.
  Prepared {
    step: String,
    chain: ChainId,
    digest: String,
    key: PactHash,
    command: String,
    /// When the command's TTL runs out, in POSIX seconds.
    expires: i64,
  },
  Sent {
    step: String,
    chain: ChainId,
    key: PactHash,
  },
  /// An unsigned command waiting for signatures gathered offline.
  Awaiting {
    step: String,
    chain: ChainId,
    digest: String,
    key: PactHash,
    command: String,
    expires: i64,
  },
  Result {
    step: String,
    chain: ChainId,
    digest: String,
    key: PactHash,
    ok: bool,
    result: String,
  },
  Refused {
    step: String,
    chain: ChainId,
    message: String,
  },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalError {
  pub line: usize,
  pub message: String,
}

impl fmt::Display for JournalError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "journal line {}: {}", self.line, self.message)
  }
}

impl std::error::Error for JournalError {}

fn string(s: &str) -> Json {
  Json::String(s.to_owned())
}

fn number(n: impl std::fmt::Display) -> Json {
  Json::Number(format!("{n}"))
}

impl Record {
  #[must_use]
  pub fn to_line(&self) -> String {
    let value = match self {
      Self::Network { network_id, genesis } => Json::object([
        ("type", string("network")),
        ("network-id", string(network_id)),
        ("genesis", string(genesis)),
      ]),
      Self::Namespaces { namespaces } => Json::object([
        ("type", string("namespaces")),
        (
          "namespaces",
          Json::Object(namespaces.iter().map(|(k, v)| (k.clone(), string(v))).collect()),
        ),
      ]),
      Self::Plan { steps } => Json::object([
        ("type", string("plan")),
        (
          "steps",
          Json::Array(
            steps
              .iter()
              .map(|(name, digest)| Json::object([("name", string(name)), ("digest", string(digest))]))
              .collect(),
          ),
        ),
      ]),
      Self::Prepared {
        step,
        chain,
        digest,
        key,
        command,
        expires,
      } => Json::object([
        ("type", string("prepared")),
        ("step", string(step)),
        ("chain", number(chain.0)),
        ("digest", string(digest)),
        ("request-key", string(&key.to_text())),
        ("command", string(command)),
        ("expires", number(expires)),
      ]),
      Self::Awaiting {
        step,
        chain,
        digest,
        key,
        command,
        expires,
      } => Json::object([
        ("type", string("awaiting")),
        ("step", string(step)),
        ("chain", number(chain.0)),
        ("digest", string(digest)),
        ("request-key", string(&key.to_text())),
        ("command", string(command)),
        ("expires", number(expires)),
      ]),
      Self::Sent { step, chain, key } => Json::object([
        ("type", string("sent")),
        ("step", string(step)),
        ("chain", number(chain.0)),
        ("request-key", string(&key.to_text())),
      ]),
      Self::Result {
        step,
        chain,
        digest,
        key,
        ok,
        result,
      } => Json::object([
        ("type", string("result")),
        ("step", string(step)),
        ("chain", number(chain.0)),
        ("digest", string(digest)),
        ("request-key", string(&key.to_text())),
        ("ok", Json::Bool(*ok)),
        ("result", string(result)),
      ]),
      Self::Refused { step, chain, message } => Json::object([
        ("type", string("refused")),
        ("step", string(step)),
        ("chain", number(chain.0)),
        ("message", string(message)),
      ]),
    };
    value.encode()
  }

  /// # Errors
  ///
  /// A line that is not a record.
  pub fn from_line(line: &str) -> Result<Self, String> {
    let v = Json::parse(line).ok_or("not JSON")?;
    let text = |key: &str| {
      v.get(key)
        .and_then(Json::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("no `{key}`"))
    };
    let integer = |key: &str| match v.get(key) {
      Some(Json::Number(n)) => n.parse::<i64>().map_err(|_| format!("a malformed `{key}`")),
      _ => Err(format!("no `{key}`")),
    };
    let chain = || {
      integer("chain")
        .and_then(|c| u32::try_from(c).map_err(|_| "a malformed `chain`".to_owned()))
        .map(ChainId)
    };
    let key = || PactHash::parse(&text("request-key")?).ok_or_else(|| "a malformed `request-key`".to_owned());
    match text("type")?.as_str() {
      "network" => Ok(Self::Network {
        network_id: text("network-id")?,
        genesis: text("genesis")?,
      }),
      "namespaces" => {
        let Some(Json::Object(map)) = v.get("namespaces") else {
          return Err("no `namespaces`".to_owned());
        };
        let mut namespaces = BTreeMap::new();
        for (k, val) in map {
          let Some(s) = val.as_str() else {
            return Err(format!("a malformed namespace target for `{k}`"));
          };
          namespaces.insert(k.clone(), s.to_owned());
        }
        Ok(Self::Namespaces { namespaces })
      },
      "plan" => Ok(Self::Plan {
        steps: v
          .get("steps")
          .and_then(Json::as_array)
          .ok_or("no `steps`")?
          .iter()
          .map(|s| {
            let field = |k: &str| s.get(k).and_then(Json::as_str).map(str::to_owned);
            field("name")
              .zip(field("digest"))
              .ok_or_else(|| "a malformed step".to_owned())
          })
          .collect::<Result<_, _>>()?,
      }),
      "prepared" => Ok(Self::Prepared {
        step: text("step")?,
        chain: chain()?,
        digest: text("digest")?,
        key: key()?,
        command: text("command")?,
        expires: integer("expires")?,
      }),
      "awaiting" => Ok(Self::Awaiting {
        step: text("step")?,
        chain: chain()?,
        digest: text("digest")?,
        key: key()?,
        command: text("command")?,
        expires: integer("expires")?,
      }),
      "sent" => Ok(Self::Sent {
        step: text("step")?,
        chain: chain()?,
        key: key()?,
      }),
      "result" => Ok(Self::Result {
        step: text("step")?,
        chain: chain()?,
        digest: text("digest")?,
        key: key()?,
        ok: match v.get("ok") {
          Some(Json::Bool(b)) => *b,
          _ => return Err("no `ok`".to_owned()),
        },
        result: text("result")?,
      }),
      "refused" => Ok(Self::Refused {
        step: text("step")?,
        chain: chain()?,
        message: text("message")?,
      }),
      other => Err(format!("unknown record type `{other}`")),
    }
  }
}

/// A journal's records, read back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Journal {
  pub records: Vec<Record>,
}

/// A command a run prepared and never saw the result of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
  pub key: PactHash,
  pub command: String,
  pub digest: String,
  pub expires: i64,
}

impl Journal {
  /// # Errors
  ///
  /// A line that is not a record.
  pub fn parse(text: &str) -> Result<Self, JournalError> {
    let records = text
      .lines()
      .enumerate()
      .filter(|(_, l)| !l.trim().is_empty())
      .map(|(i, l)| Record::from_line(l).map_err(|message| JournalError { line: i + 1, message }))
      .collect::<Result<_, _>>()?;
    Ok(Self { records })
  }

  /// The genesis the journal's records are about.
  #[must_use]
  pub fn network(&self) -> Option<(&str, &str)> {
    self.records.iter().rev().find_map(|r| match r {
      Record::Network { network_id, genesis } => Some((network_id.as_str(), genesis.as_str())),
      _ => None,
    })
  }

  /// The most recent resolved namespace bindings recorded in the journal.
  #[must_use]
  pub fn namespaces(&self) -> BTreeMap<String, String> {
    self
      .records
      .iter()
      .rev()
      .find_map(|r| match r {
        Record::Namespaces { namespaces } => Some(namespaces.clone()),
        _ => None,
      })
      .unwrap_or_default()
  }

  /// The step's last prepared command on `chain` if no result or refusal
  /// came after it.
  #[must_use]
  pub fn pending(&self, step: &str, chain: ChainId) -> Option<Pending> {
    let mut pending = None;
    for r in &self.records {
      match r {
        Record::Prepared {
          step: s,
          chain: c,
          digest,
          key,
          command,
          expires,
        } if s == step && *c == chain => {
          pending = Some(Pending {
            key: *key,
            command: command.clone(),
            digest: digest.clone(),
            expires: *expires,
          });
        },
        Record::Result { step: s, chain: c, .. } | Record::Refused { step: s, chain: c, .. }
          if s == step && *c == chain =>
        {
          pending = None;
        },
        _ => {},
      }
    }
    pending
  }

  /// The step's last command on `chain` waiting for signatures, unless it
  /// was prepared, refused or landed since.
  #[must_use]
  pub fn awaiting(&self, step: &str, chain: ChainId) -> Option<Pending> {
    let mut awaiting = None;
    for r in &self.records {
      match r {
        Record::Awaiting {
          step: s,
          chain: c,
          digest,
          key,
          command,
          expires,
        } if s == step && *c == chain => {
          awaiting = Some(Pending {
            key: *key,
            command: command.clone(),
            digest: digest.clone(),
            expires: *expires,
          });
        },
        Record::Prepared { step: s, chain: c, .. }
        | Record::Result { step: s, chain: c, .. }
        | Record::Refused { step: s, chain: c, .. }
          if s == step && *c == chain =>
        {
          awaiting = None;
        },
        _ => {},
      }
    }
    awaiting
  }

  /// The digest the step last succeeded with on `chain`.
  #[must_use]
  pub fn succeeded(&self, step: &str, chain: ChainId) -> Option<&str> {
    self.records.iter().rev().find_map(|r| match r {
      Record::Result {
        step: s,
        chain: c,
        digest,
        ok: true,
        ..
      } if s == step && *c == chain => Some(digest.as_str()),
      _ => None,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn records_read_back_as_written() {
    let key = PactHash::of(b"command");
    let records = [
      Record::Network {
        network_id: "testnet04".to_owned(),
        genesis: "g\"1".to_owned(),
      },
      Record::Plan {
        steps: vec![("namespace".to_owned(), "d".to_owned())],
      },
      Record::Prepared {
        step: "pact/todos.pact".to_owned(),
        chain: ChainId(19),
        digest: "d".to_owned(),
        key,
        command: "{\"cmd\":\"x\"}".to_owned(),
        expires: 1_700_003_600,
      },
      Record::Sent {
        step: "s".to_owned(),
        chain: ChainId(0),
        key,
      },
      Record::Awaiting {
        step: "s".to_owned(),
        chain: ChainId(2),
        digest: "d".to_owned(),
        key,
        command: "{}".to_owned(),
        expires: 5,
      },
      Record::Result {
        step: "s".to_owned(),
        chain: ChainId(0),
        digest: "d".to_owned(),
        key,
        ok: false,
        result: "{}".to_owned(),
      },
      Record::Refused {
        step: "s".to_owned(),
        chain: ChainId(1),
        message: "no".to_owned(),
      },
    ];
    let text: String = records.iter().map(|r| r.to_line() + "\n").collect();
    assert_eq!(Journal::parse(&text).map(|j| j.records), Ok(records.to_vec()));
  }
}

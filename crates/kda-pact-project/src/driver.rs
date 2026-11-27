//! The native driver: the engine run against a node's REST API through
//! `kda-chainweb-sync`'s `NodeApi`, signing with keys held in the process,
//! and the journal kept in the project (`deployments/<network>/` for a
//! remote network, `.pact/deployments/<network>/` for a local one).

use std::fmt;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use kda_chainweb_sync::{NodeApi, RestError};
use kda_pact_api::{LocalOptions, UserSig};
use kda_pact_crypto::PactHash;
use kda_pact_value::Time;

use crate::engine::{Engine, Next, Report, Request, Response};
use crate::files::ProjectFiles;
use crate::journal::{Journal, Record};
use crate::keys::{KeyError, KeyRing, dev_accounts};
use crate::manifest::NetworkKind;
use crate::plan::{Plan, PlanError, PlanOptions};

#[derive(Clone, Debug)]
pub struct DeployOptions {
  pub dry_run: bool,
  pub plan: PlanOptions,
  /// The node to talk to, when not the network's own (`pact dev` binds a
  /// port of its choosing).
  pub url: Option<String>,
  /// The wait between polls for a result not yet in a block.
  pub poll_interval: Duration,
}

impl Default for DeployOptions {
  fn default() -> Self {
    Self {
      dry_run: false,
      plan: PlanOptions::default(),
      url: None,
      poll_interval: Duration::from_millis(100),
    }
  }
}

#[derive(Debug)]
pub enum DeployError {
  Keys(KeyError),
  Plan(PlanError),
  Node(RestError),
  Journal(String),
}

impl fmt::Display for DeployError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Keys(e) => write!(f, "{e}"),
      Self::Plan(e) => write!(f, "{e}"),
      Self::Node(e) => write!(f, "{e}"),
      Self::Journal(e) => write!(f, "{e}"),
    }
  }
}

impl std::error::Error for DeployError {}

fn now() -> Time {
  Time::from_posix_micros(
    SystemTime::now()
      .duration_since(SystemTime::UNIX_EPOCH)
      .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX)),
  )
}

/// Deploys `project` to its network `network`; `env` reads the
/// environment variables signers name.
///
/// # Errors
///
/// A key, the plan, the node before the engine starts, or the journal.
/// What happens to each step afterwards is in the report.
pub fn deploy(
  project: &ProjectFiles,
  network: &str,
  options: &DeployOptions,
  env: &dyn Fn(&str) -> Option<String>,
) -> Result<Report, DeployError> {
  let manifest = &project.manifest;
  let net = manifest
    .networks
    .get(network)
    .ok_or_else(|| DeployError::Plan(PlanError::NoNetwork(network.to_owned())))?;
  let name = manifest.project.as_ref().map_or("", |p| p.name.as_str());
  let mut keys = KeyRing::load(name, net, options.dry_run, env).map_err(DeployError::Keys)?;
  // A local network's genesis accounts pay for gas and administer `ns`
  // there, whether or not the manifest names them.
  for account in dev_accounts(name, net) {
    keys.insert(format!("development account {}", account.name), account.key());
  }
  let plan = Plan::build(project, network, &keys, options.plan.clone()).map_err(DeployError::Plan)?;
  let url = match (&options.url, &net.kind) {
    (Some(url), _) => url.clone(),
    (None, NetworkKind::Remote(r)) => r.url.clone(),
    (None, NetworkKind::Local(l)) => format!("http://127.0.0.1:{}", l.port),
  };
  let mut api = NodeApi::new(&url, &plan.network_id);
  let first = plan.chains.first().copied().unwrap_or(kda_chainweb_version::ChainId(0));
  let genesis = api
    .headers(first, 0, 0)
    .map_err(DeployError::Node)?
    .first()
    .map(|h| h.hash().to_string())
    .unwrap_or_default();
  let dir = journal_dir(&project.root, network, plan.local);
  let (mut file, journal) = if options.dry_run {
    (None, read_journal(&dir, &plan.network_id, &genesis)?)
  } else {
    let (file, journal) = JournalFile::open(&dir, &plan.network_id, &genesis, plan.local)?;
    (Some(file), journal)
  };
  let mut engine = Engine::new(plan, journal, options.dry_run, now());
  loop {
    let wanted = engine.next(now());
    if let Some(file) = &mut file {
      file.append(&engine.take_records())?;
    }
    match wanted {
      Next::Done(report) => return Ok(report),
      Next::Request(request) => {
        let response = perform(&mut api, &keys, request, options.poll_interval);
        engine.answer(response);
      },
    }
  }
}

fn perform(api: &mut NodeApi, keys: &KeyRing, request: Request, poll_interval: Duration) -> Response {
  match request {
    Request::Local {
      chain,
      command,
      preflight,
    } => Response::Local(
      api
        .local(
          chain,
          &command,
          LocalOptions {
            preflight,
            skip_signatures: true,
            rewind_depth: 0,
          },
        )
        .map(Box::new)
        .map_err(|e| e.to_string()),
    ),
    Request::Send { chain, command } => Response::Sent(api.send(chain, &[command]).map_err(|e| e.to_string())),
    Request::Poll { chain, keys, attempt } => {
      if attempt > 0 {
        std::thread::sleep(poll_interval);
      }
      Response::Polled(api.poll(chain, &keys).map_err(|e| e.to_string()))
    },
    Request::Sign {
      hash,
      payload,
      keys: wanted,
    } => Response::Signed(sign(keys, &hash, &payload, &wanted)),
  }
}

/// Signs what the engine asks for, after checking that the hash is the
/// payload's: a signer never signs a hash it did not compute.
fn sign(keys: &KeyRing, hash: &PactHash, payload: &str, wanted: &[String]) -> Result<Vec<UserSig>, String> {
  if PactHash::of(payload.as_bytes()) != *hash {
    return Err("the hash to sign is not the payload's".to_owned());
  }
  wanted
    .iter()
    .map(|public| {
      keys
        .secret(public)
        .map(|k| UserSig::Ed25519(k.sign(hash)))
        .ok_or_else(|| format!("no secret key for {public}"))
    })
    .collect()
}

/// Where a network's journal lives.
#[must_use]
pub fn journal_dir(root: &Path, network: &str, local: bool) -> PathBuf {
  if local {
    root.join(".pact").join("deployments").join(network)
  } else {
    root.join("deployments").join(network)
  }
}

const JOURNAL: &str = "journal.jsonl";
const LOCK: &str = "journal.lock";

fn read_journal(dir: &Path, network_id: &str, genesis: &str) -> Result<Journal, DeployError> {
  let path = dir.join(JOURNAL);
  let text = match std::fs::read_to_string(&path) {
    Ok(t) => t,
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Journal::default()),
    Err(e) => return Err(DeployError::Journal(format!("{}: {e}", path.display()))),
  };
  let journal = Journal::parse(&text).map_err(|e| DeployError::Journal(format!("{}: {e}", path.display())))?;
  Ok(if journal.network() == Some((network_id, genesis)) {
    journal
  } else {
    Journal::default()
  })
}

/// The journal file a run appends to, locked against a second run.
struct JournalFile {
  file: std::fs::File,
  path: PathBuf,
  lock: PathBuf,
}

impl JournalFile {
  /// Opens the journal in `dir` for a network with this genesis. A local
  /// network's journal for another genesis (a restarted `pact dev`) is set
  /// aside; a remote one's is an error, since the node is not the network
  /// the journal was written for.
  fn open(dir: &Path, network_id: &str, genesis: &str, local: bool) -> Result<(Self, Journal), DeployError> {
    let fail = |path: &Path, e: std::io::Error| DeployError::Journal(format!("{}: {e}", path.display()));
    std::fs::create_dir_all(dir).map_err(|e| fail(dir, e))?;
    let lock = dir.join(LOCK);
    std::fs::OpenOptions::new()
      .write(true)
      .create_new(true)
      .open(&lock)
      .map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
          DeployError::Journal(format!(
            "{} exists: another deploy to this network is running, or one stopped without removing it; remove it if none is running",
            lock.display()
          ))
        } else {
          fail(&lock, e)
        }
      })?;
    let path = dir.join(JOURNAL);
    let guard = LockGuard { lock: Some(lock) };
    let mut journal = read_journal_raw(&path)?;
    let mut fresh = journal.records.is_empty();
    if !fresh && journal.network() != Some((network_id, genesis)) {
      if !local {
        drop(guard);
        return Err(DeployError::Journal(format!(
          "{} was written for another network or genesis than the node's; check the network's url",
          path.display()
        )));
      }
      let aside = dir.join(format!(
        "journal-{}.jsonl",
        journal.network().map_or("unknown", |(_, g)| g)
      ));
      std::fs::rename(&path, &aside).map_err(|e| fail(&path, e))?;
      journal = Journal::default();
      fresh = true;
    }
    let file = std::fs::OpenOptions::new()
      .create(true)
      .append(true)
      .open(&path)
      .map_err(|e| fail(&path, e))?;
    let mut opened = Self {
      file,
      path,
      lock: guard.release(),
    };
    if fresh {
      opened.append(&[Record::Network {
        network_id: network_id.to_owned(),
        genesis: genesis.to_owned(),
      }])?;
    }
    Ok((opened, journal))
  }

  fn append(&mut self, records: &[Record]) -> Result<(), DeployError> {
    if records.is_empty() {
      return Ok(());
    }
    let mut text = String::new();
    for r in records {
      text.push_str(&r.to_line());
      text.push('\n');
    }
    self
      .file
      .write_all(text.as_bytes())
      .and_then(|()| self.file.sync_data())
      .map_err(|e| DeployError::Journal(format!("{}: {e}", self.path.display())))
  }
}

impl Drop for JournalFile {
  fn drop(&mut self) {
    let _ = std::fs::remove_file(&self.lock);
  }
}

/// The lock held while the journal is being opened, released on failure.
struct LockGuard {
  lock: Option<PathBuf>,
}

impl LockGuard {
  fn release(mut self) -> PathBuf {
    self.lock.take().unwrap_or_default()
  }
}

impl Drop for LockGuard {
  fn drop(&mut self) {
    if let Some(lock) = &self.lock {
      let _ = std::fs::remove_file(lock);
    }
  }
}

fn read_journal_raw(path: &Path) -> Result<Journal, DeployError> {
  match std::fs::read_to_string(path) {
    Ok(text) => Journal::parse(&text).map_err(|e| DeployError::Journal(format!("{}: {e}", path.display()))),
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Journal::default()),
    Err(e) => Err(DeployError::Journal(format!("{}: {e}", path.display()))),
  }
}

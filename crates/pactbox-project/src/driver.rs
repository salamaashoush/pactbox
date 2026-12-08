//! The native driver: the engine run against a node's REST API through
//! `pactbox-chainweb-sync`'s `NodeApi`, signing with keys held in the process,
//! and the journal kept in the project (`deployments/<network>/` for a
//! remote network, `.pact/deployments/<network>/` for a local one).

use std::fmt;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use pactbox_api::{Command, LocalOptions, SigData, Signer, add_sigs};
use pactbox_chainweb_sync::{NodeApi, PollSchedule, RestError};
use pactbox_crypto::PactHash;
use pactbox_value::Time;

use crate::engine::{Engine, Next, Report, Request, Response, SignOutcome};
use crate::external::{self, SignRequest};
use crate::files::ProjectFiles;
use crate::journal::{Journal, Record};
use crate::keys::{HeldSignatures, Key, KeyError, KeyRing, dev_accounts};
use crate::manifest::NetworkKind;
use crate::plan::{Plan, PlanError, PlanInput, PlanOptions};

#[derive(Clone, Debug, Default)]
pub struct DeployOptions {
  pub dry_run: bool,
  pub plan: PlanOptions,
  /// The node to talk to, when not the network's own (`pact dev` binds a
  /// port of its choosing).
  pub url: Option<String>,
  /// The waits between polls for a result not yet in a block; by default
  /// the local or public schedule, as the network is.
  pub poll: Option<PollSchedule>,
  /// Where the journal is kept, when not the network's own directory: a
  /// test's deploy keeps its own rather than the project's.
  pub journal: Option<PathBuf>,
  /// Allow breaking module upgrades on local networks (used by `pact dev`);
  /// ignored on remote networks so real deploys remain strict.
  pub accept_all_breaking: bool,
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

/// Deploys `project` with the dependencies `input` names to its network
/// `network`, with the key material `secrets` gives.
///
/// # Errors
///
/// A key, the plan, the node before the engine starts, or the journal.
/// What happens to each step afterwards is in the report.
pub fn deploy(
  project: &ProjectFiles,
  network: &str,
  options: &DeployOptions,
  secrets: &Secrets<'_>,
  input: PlanInput,
) -> Result<Report, DeployError> {
  let manifest = &project.manifest;
  let net = manifest
    .networks
    .get(network)
    .ok_or_else(|| DeployError::Plan(PlanError::NoNetwork(network.to_owned())))?;
  let name = manifest.project.as_ref().map_or("", |p| p.name.as_str());
  // Keystore keys start public-only and unlock lazily on the first `Sign`
  // request that needs them, so no-op deploys and preflight refusals never
  // prompt for a passphrase.
  let mut keys = KeyRing::load(
    name,
    net,
    options.dry_run,
    options.plan.offline_sign,
    secrets.env,
    &|key_name, _| (secrets.keystore)(key_name, true),
  )
  .map_err(DeployError::Keys)?;
  // A local network's genesis accounts pay for gas and administer `ns`
  // there, whether or not the manifest names them.
  for account in dev_accounts(name, net) {
    keys.insert(format!("development account {}", account.name), account.key());
  }
  let plan = Plan::build(project, network, &keys, options.plan.clone(), input).map_err(DeployError::Plan)?;
  let url = match (&options.url, &net.kind) {
    (Some(url), _) => url.clone(),
    (None, NetworkKind::Remote(r)) => r.url.clone(),
    (None, NetworkKind::Local(l)) => format!("http://127.0.0.1:{}", l.port),
  };
  let poll = options.poll.unwrap_or(match net.kind {
    NetworkKind::Local(_) => PollSchedule::LOCAL,
    NetworkKind::Remote(_) => PollSchedule::PUBLIC,
  });
  let mut api = NodeApi::new(&url, &plan.network_id);
  let first = plan
    .chains
    .first()
    .copied()
    .unwrap_or(pactbox_chainweb_version::ChainId(0));
  let genesis = api
    .headers(first, 0, 0)
    .map_err(DeployError::Node)?
    .first()
    .map(|h| h.hash().to_string())
    .unwrap_or_default();
  let dir = options
    .journal
    .clone()
    .unwrap_or_else(|| journal_dir(&project.root, network, plan.local));
  let (mut file, journal) = if options.dry_run {
    (None, read_journal(&dir, &plan.network_id, &genesis)?)
  } else {
    let (file, journal) = JournalFile::open(&dir, &plan.network_id, &genesis, plan.local)?;
    (Some(file), journal)
  };
  let pending = dir.join("pending");
  let offline = options.plan.offline_sign;
  let mut engine =
    Engine::new(plan, journal, options.dry_run, now()).with_accept_all_breaking(options.accept_all_breaking);
  loop {
    let wanted = engine.next(now());
    if let Some(file) = &mut file {
      file.append(&engine.take_records())?;
    }
    match wanted {
      Next::Done(report) => return Ok(report),
      Next::Request(request) => {
        let response = match request {
          Request::Sign { step, items } => {
            unlock_needed(net, &mut keys, &items, secrets.keystore).map_err(DeployError::Keys)?;
            let held = keys.sign_held_each(
              &items
                .iter()
                .map(|item| (&item.hash, item.payload.as_str(), item.keys.as_slice()))
                .collect::<Vec<_>>(),
            );
            Response::Signed(
              items
                .into_iter()
                .zip(held)
                .map(|(item, held)| {
                  sign(
                    &keys,
                    held,
                    &item.hash,
                    &item.payload,
                    offline.then(|| pending_file(&pending, &step, item.chain)),
                  )
                })
                .collect(),
            )
          },
          Request::Collect { step, chain, hash, .. } => {
            Response::Collected(collect(&pending_file(&pending, &step, chain), &hash))
          },
          request => perform(&mut api, request, poll),
        };
        engine.answer(response);
      },
    }
  }
}

/// Where a step's sources of key material come from: environment
/// variables, and the keystore (a key by name, only its public key when
/// asked for that).
pub struct Secrets<'a> {
  pub env: &'a dyn Fn(&str) -> Option<String>,
  pub keystore: &'a dyn Fn(&str, bool) -> Result<Key, String>,
}

fn perform(api: &mut NodeApi, request: Request, poll: PollSchedule) -> Response {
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
      if let Some(ms) = poll.wait(attempt, 0, None) {
        std::thread::sleep(Duration::from_millis(ms));
      }
      Response::Polled(api.poll(chain, &keys).map_err(|e| e.to_string()))
    },
    Request::Sign { .. } | Request::Collect { .. } => {
      Response::Signed(vec![SignOutcome::Failed("not a node request".to_owned())])
    },
  }
}

/// Completes what the engine asks for once the keys this process holds have
/// signed (`held`, after checking that the hash is the payload's: a signer
/// never signs a hash it did not compute): each other key signs through
/// its signer program, or, with `offline`, its signature is left to gather
/// in that file, which is written with the signatures this process made.
fn sign(keys: &KeyRing, held: HeldSignatures, hash: &PactHash, payload: &str, offline: Option<PathBuf>) -> SignOutcome {
  let mut sigs = match held {
    Ok(s) => s,
    Err(e) => return SignOutcome::Failed(e),
  };
  for (public, sig) in &mut sigs {
    if sig.is_some() {
      continue;
    }
    if let Some(program) = keys.external(public) {
      let request = SignRequest {
        public: public.clone(),
        hash: *hash,
        payload: payload.to_owned(),
      };
      match external::sign(program, &request) {
        Ok(s) => *sig = Some(s),
        Err(e) => return SignOutcome::Failed(e),
      }
    } else if offline.is_none() {
      return SignOutcome::Failed(format!(
        "no secret key for {public}; pass --offline-sign to gather its signature offline"
      ));
    }
  }
  match offline {
    Some(path) if sigs.iter().any(|(_, s)| s.is_none()) => {
      let data = SigData {
        hash: *hash,
        sigs: sigs
          .into_iter()
          .map(|(public, sig)| (Signer::for_keyset_key(&public, Vec::new()).pub_key, sig))
          .collect(),
        cmd: Some(payload.to_owned()),
      };
      let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, data.to_yaml()));
      match written {
        Ok(()) => SignOutcome::Pending(path.display().to_string()),
        Err(e) => SignOutcome::Failed(format!("{}: {e}", path.display())),
      }
    },
    _ => SignOutcome::Signed(
      sigs
        .into_iter()
        .filter_map(|(public, s)| s.map(|s| Signer::for_keyset_key(&public, Vec::new()).user_sig(s)))
        .collect(),
    ),
  }
}

fn unlock_needed(
  network: &crate::manifest::Network,
  keys: &mut KeyRing,
  items: &[crate::engine::SignItem],
  keystore: &dyn Fn(&str, bool) -> Result<Key, String>,
) -> Result<(), KeyError> {
  for (signer, source) in &network.signers {
    let crate::manifest::SignerSource::Keystore(key_name) = source else {
      continue;
    };
    let Some(entry) = keys.signers.get(signer) else {
      continue;
    };
    if entry.secret.is_some() {
      continue;
    }
    let needed = items.iter().any(|item| item.keys.contains(&entry.public));
    if !needed {
      continue;
    }
    let unlocked = keystore(key_name, false).map_err(|message| KeyError::Keystore {
      signer: signer.clone(),
      message,
    })?;
    keys.signers.insert(signer.clone(), unlocked);
  }
  Ok(())
}

/// Where a step's signatures are gathered offline.
fn pending_file(dir: &Path, step: &str, chain: pactbox_chainweb_version::ChainId) -> PathBuf {
  let step: String = step
    .chars()
    .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
    .collect();
  dir.join(format!("{step}-{chain}.yaml"))
}

/// The command in a pending file once every signature is in: the file as
/// written, signed by `pact sign` and merged by `pact combine-sigs`, or the
/// command those print once complete.
fn collect(path: &Path, hash: &PactHash) -> Result<Command, String> {
  let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
  let command = match SigData::from_yaml(&text) {
    Ok(data) => {
      let missing = data.sigs.iter().filter(|(_, s)| s.is_none()).count();
      if missing > 0 {
        return Err(format!(
          "{missing} of {} signatures still missing in {}",
          data.sigs.len(),
          path.display()
        ));
      }
      let json = add_sigs(data, &[], true).map_err(|e| format!("{}: {e}", path.display()))?;
      Command::from_json(&json).map_err(|e| format!("{}: {e}", path.display()))?
    },
    Err(_) => Command::from_json(text.trim())
      .map_err(|e| format!("{}: not signature data or a command: {e}", path.display()))?,
  };
  if command.hash == *hash {
    Ok(command)
  } else {
    Err(format!("{} holds another command than the one waiting", path.display()))
  }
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

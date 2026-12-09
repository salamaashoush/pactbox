//! The deploy engine: a state machine that does no I/O. It runs a [`Plan`]
//! by asking for requests ([`Engine::next`]) and being told their answers
//! ([`Engine::answer`]); a driver performs them, against a node's API, the
//! in-process network, or a browser's wallet and fetch.
//!
//! For each step it probes every chain through `/local`, decides what the
//! step does there, estimates its gas with a preflight, has it signed,
//! sends it and polls for its result, all chains of a step before the next
//! step. Every record it produces ([`Engine::take_records`]) must be
//! persisted before the next request is performed: a `prepared` record is
//! written before its command is sent (`docs/plans/project-and-deploy.md`
//! sections 2.4 to 2.8).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use pactbox_api::{
  Command, CommandResult, ExecMsg, ModuleDescription, PactResult, PactRpc, Payload, PublicMeta, SigCapability,
  SigSchemes, Signer, UserSig,
};
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::PactHash;
use pactbox_ir::bind::Binding;
use pactbox_ir::{Governance, ModuleData, program_models};
use pactbox_num::Integer;
use pactbox_repl::check::{BindError, bind_file};
use pactbox_syntax::ast::{Expr, Item, NameParts, SourceFile};
use pactbox_syntax::{Entry, ParseOptions, parse, parse_with};
use pactbox_target::{TargetId, declared_meta};
use pactbox_value::NamespaceName;
use pactbox_value::json::Json;
use pactbox_value::names::Field;
use pactbox_value::{Guard, KeySet, KeySetPredicate, Object, PactValue, QualifiedName, Text, Time};

use crate::journal::{Journal, Pending, Record};
use crate::manifest::{DataSource, NamespaceTarget, When};
use crate::plan::{BLOCK_GAS_LIMIT, DEV_FUNDING, FileStep, Plan, Step, StepKind, forms_of};
use crate::surface::{breaking, surface};
use crate::target::TargetModules;

/// The time-to-live of every command a deploy sends, in seconds.
const TTL: i64 = 3600;
/// Chainweb's longest time-to-live (`defaultMaxTTL`), two days.
const OFFLINE_TTL: i64 = 172_800;
/// How long a run waits for a sent command's result before leaving it to a
/// later run, in seconds.
const RESULT_WAIT: i64 = 300;

/// One chain's command to sign inside a step's batch.
#[derive(Clone, Debug)]
pub struct SignItem {
  pub chain: ChainId,
  pub hash: PactHash,
  pub payload: String,
  pub keys: Vec<String>,
}

/// The signer's answer for one [`SignItem`].
#[derive(Clone, Debug)]
pub enum SignOutcome {
  Signed(Vec<UserSig>),
  /// The signatures are to be gathered offline; where to put them.
  Pending(String),
  Failed(String),
}

/// What the engine needs done.
#[derive(Clone, Debug)]
pub enum Request {
  /// `/local` with signature verification off: probes need public keys
  /// only.
  Local {
    chain: ChainId,
    command: Command,
    preflight: bool,
  },
  Send {
    chain: ChainId,
    command: Command,
  },
  /// Poll for these keys; `attempt` counts the polls that found some of
  /// them missing, for the driver to pace by.
  Poll {
    chain: ChainId,
    keys: Vec<PactHash>,
    attempt: u32,
  },
  /// Signatures for every chain of `step` that needs signing, in one batch
  /// so a wallet prompts once per step rather than once per chain.
  Sign {
    step: String,
    items: Vec<SignItem>,
  },
  /// The signatures gathered offline for the command waiting with this
  /// hash.
  Collect {
    step: String,
    chain: ChainId,
    hash: PactHash,
    payload: String,
  },
}

#[derive(Clone, Debug)]
pub enum Response {
  Local(Result<Box<CommandResult>, String>),
  Sent(Result<Vec<PactHash>, String>),
  Polled(Result<Vec<CommandResult>, String>),
  /// One outcome per item of the last [`Request::Sign`], in order.
  Signed(Vec<SignOutcome>),
  /// The command signed offline, or why it is not complete yet.
  Collected(Result<Command, String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
  /// Already as the plan wants it.
  Skipped,
  /// Sent, and its result is in a block.
  Done,
  /// A dry run's decision.
  Planned,
  /// A dry run cannot probe this until earlier planned steps land.
  Deferred,
  /// Not sent: what it would do is not allowed.
  Refused,
  /// Sent and failed, or could not be sent.
  Failed,
  /// Signed offline, and not every signature is in yet.
  Waiting,
}

impl Status {
  #[must_use]
  pub fn name(self) -> &'static str {
    match self {
      Self::Skipped => "skipped",
      Self::Done => "done",
      Self::Planned => "planned",
      Self::Deferred => "deferred",
      Self::Refused => "refused",
      Self::Failed => "failed",
      Self::Waiting => "waiting",
    }
  }
}

#[derive(Clone, Debug)]
pub struct Outcome {
  pub step: String,
  pub chain: ChainId,
  pub status: Status,
  /// `install`, `upgrade`, `define`, `redefine`, `rotate`, `fund`, `run`, or
  /// `skip`.
  pub action: &'static str,
  pub detail: String,
  pub gas: Option<u64>,
  pub request_key: Option<PactHash>,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
  /// The namespace the project deployed into.
  pub namespace: Option<String>,
  pub outcomes: Vec<Outcome>,
}

impl Report {
  #[must_use]
  pub fn ok(&self) -> bool {
    !self
      .outcomes
      .iter()
      .any(|o| matches!(o.status, Status::Refused | Status::Failed))
  }

  /// The report for tools: `namespace`, `ok`, and each outcome's step,
  /// chain, status, action, detail, gas and request key.
  #[must_use]
  pub fn to_json(&self) -> String {
    let text = |s: &str| Json::String(s.to_owned());
    let outcomes = self
      .outcomes
      .iter()
      .map(|o| {
        Json::object([
          ("step", text(&o.step)),
          ("chain", Json::Number(o.chain.0.to_string())),
          ("status", text(o.status.name())),
          ("action", text(o.action)),
          ("detail", text(&o.detail)),
          ("gas", o.gas.map_or(Json::Null, |g| Json::Number(g.to_string()))),
          (
            "request-key",
            o.request_key.map_or(Json::Null, |k| Json::String(k.to_text())),
          ),
        ])
      })
      .collect();
    Json::object([
      ("namespace", self.namespace.as_deref().map_or(Json::Null, text)),
      ("ok", Json::Bool(self.ok())),
      ("outcomes", Json::Array(outcomes)),
    ])
    .encode()
  }

  /// Every step done: nothing refused, failed, or waiting for signatures.
  #[must_use]
  pub fn complete(&self) -> bool {
    self.ok() && !self.outcomes.iter().any(|o| o.status == Status::Waiting)
  }

  /// How many commands this run sent and saw land.
  #[must_use]
  pub fn sent(&self) -> usize {
    self.outcomes.iter().filter(|o| o.status == Status::Done).count()
  }
}

#[derive(Clone, Debug)]
pub enum Next {
  Request(Request),
  Done(Report),
}

/// A transaction a probe decided to send.
#[derive(Clone, Debug)]
struct Run {
  action: &'static str,
  code: String,
  data: PactValue,
  signers: Vec<(String, Vec<SigCapability>)>,
  /// The account paying for gas, when not the plan's.
  sender: Option<String>,
  detail: String,
}

impl Run {
  /// A read through `/local`.
  fn query(code: String, data: PactValue, signers: Vec<(String, Vec<SigCapability>)>) -> Self {
    Self {
      action: "probe",
      code,
      data,
      signers,
      sender: None,
      detail: String::new(),
    }
  }
}

/// What a sent command is reported as once its result is in.
#[derive(Clone, Debug)]
struct Sent {
  action: &'static str,
  detail: String,
  gas: Option<u64>,
  /// The digest of the step as it was when the command was prepared.
  digest: String,
}

impl Outcome {
  fn new(step: &str, chain: ChainId, status: Status, action: &'static str, detail: String) -> Self {
    Self {
      step: step.to_owned(),
      chain,
      status,
      action,
      detail,
      gas: None,
      request_key: None,
    }
  }

  fn with(mut self, gas: Option<u64>, request_key: Option<PactHash>) -> Self {
    self.gas = gas;
    self.request_key = request_key;
    self
  }
}

#[derive(Clone, Debug)]
enum Phase {
  /// A command an earlier run prepared and never saw the result of.
  Resume(Pending),
  /// A command waiting for signatures gathered offline.
  Collect(Pending),
  Resend(Pending),
  Probe(Vec<CommandResult>),
  Preflight(Run),
  Sign(Run, Box<Payload>, u64),
  Send(Command, Sent),
  Wait {
    key: PactHash,
    sent: Sent,
    since: i64,
    attempt: u32,
  },
  Done,
}

#[derive(Clone, Debug)]
struct Unit {
  chain: ChainId,
  phase: Phase,
}

enum Probe {
  /// Run this code through `/local` and probe again with its result.
  Ask(String, PactValue),
  Skip(String),
  Run(Run),
  Refuse(String),
}

#[derive(Clone, Debug)]
enum Outstanding {
  /// Naming the principal namespace a home namespace goes to.
  Derive(String),
  Check,
  Unit(usize),
  Sign(Vec<usize>),
  Poll(ChainId),
}

/// The check before anything is sent: every file holding an interface,
/// on every chain, against what the chain has.
#[derive(Clone, Debug)]
struct Check {
  queue: Vec<(usize, ChainId)>,
  answers: Vec<CommandResult>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BreakingPolicy {
  Strict,
  AllowLocal,
}

pub struct Engine {
  plan: Plan,
  journal: Journal,
  dry_run: bool,
  check: Option<Check>,
  step: usize,
  units: Vec<Unit>,
  outstanding: Option<Outstanding>,
  /// Where each home namespace goes, once known: a principal namespace is
  /// named by the target's `ns` before anything is bound.
  targets: BTreeMap<String, String>,
  /// The files are bound and the check before sending is queued.
  prepared: bool,
  /// The target's modules and every bound file's, which code on chain is
  /// lowered against to compare an upgrade with.
  host: TargetModules,
  /// The keys that satisfy the namespace's user guard, per chain.
  ns_signers: BTreeMap<ChainId, Vec<String>>,
  /// Chains on which a dry run has planned a step.
  planned: BTreeSet<ChainId>,
  outcomes: Vec<Outcome>,
  records: Vec<Record>,
  stopped: bool,
  now: Time,
  /// Consecutive `/poll` transport failures for the active waiting step.
  poll_errors: usize,
  /// Most recent `/poll` transport error message, surfaced if polling fails repeatedly or times out.
  last_poll_error: Option<String>,
  /// What an upgrade from one module text to another breaks, as found.
  breaks: BTreeMap<(String, String), Result<Vec<String>, String>>,
  /// Whether breaking module upgrades are allowed on local networks (`pact dev`).
  breaking_policy: BreakingPolicy,
}

fn object(fields: Vec<(&str, PactValue)>) -> PactValue {
  PactValue::Object(Arc::new(Object::from_fields(
    fields.into_iter().map(|(k, v)| (Field(Text::from(k)), v)),
  )))
}

fn keyset_value(ks: &KeySet) -> PactValue {
  PactValue::Guard(Arc::new(Guard::KeySet(ks.clone())))
}

fn string(s: &str) -> PactValue {
  PactValue::String(Text::from(s))
}

fn cap(name: &str, args: Vec<PactValue>) -> Option<SigCapability> {
  QualifiedName::parse(name).map(|name| SigCapability { name, args })
}

fn same_cap(a: &SigCapability, b: &SigCapability) -> bool {
  a.name == b.name
    && a.args.len() == b.args.len()
    && a
      .args
      .iter()
      .zip(&b.args)
      .all(|(x, y)| x.to_stable_json() == y.to_stable_json())
}

/// Whether the first top-level form in `code` (ignoring leading comments and
/// whitespace) is a `(namespace ...)` call.
fn starts_with_namespace(code: &str) -> bool {
  let parsed = parse(code, Entry::Program);
  let Some(Item::Expr(Expr::App(app))) = SourceFile::new(code, &parsed).items().next() else {
    return false;
  };
  matches!(
    app.head(),
    Some(Expr::Var(v)) if matches!(v.parts(), Some(NameParts::Bare(tok)) if tok.text() == "namespace")
  )
}

/// A Pact string literal.
fn literal(s: &str) -> String {
  let mut out = String::from("\"");
  for c in s.chars() {
    if matches!(c, '"' | '\\') {
      out.push('\\');
    }
    out.push(c);
  }
  out.push('"');
  out
}

fn failure(r: &CommandResult) -> Option<&str> {
  match &r.result {
    PactResult::Failure(e) => Some(e.message.as_str()),
    PactResult::Success(_) => None,
  }
}

fn success(r: &CommandResult) -> Option<&PactValue> {
  match &r.result {
    PactResult::Success(v) => Some(v),
    PactResult::Failure(_) => None,
  }
}

fn field<'a>(v: &'a PactValue, name: &str) -> Option<&'a PactValue> {
  match v {
    PactValue::Object(o) => o.get(name),
    _ => None,
  }
}

fn text(v: &PactValue) -> Option<&str> {
  match v {
    PactValue::String(s) => Some(s),
    _ => None,
  }
}

fn keyset_of(v: Option<&PactValue>) -> Option<&KeySet> {
  match v {
    Some(PactValue::Guard(g)) => match &**g {
      Guard::KeySet(ks) => Some(ks),
      _ => None,
    },
    _ => None,
  }
}

/// `describe-module`'s answer: absent, or the hash and code on chain.
fn described(r: &CommandResult) -> Result<Option<ModuleDescription>, String> {
  ModuleDescription::from_result(&r.result)
}

impl Engine {
  /// An engine running `plan` after what `journal` recorded for this
  /// network. A dry run probes and preflights, and sends nothing.
  #[must_use]
  pub fn new(plan: Plan, journal: Journal, dry_run: bool, now: Time) -> Self {
    let targets = plan
      .homes
      .iter()
      .filter_map(|(home, target)| match target {
        NamespaceTarget::Name(n) => Some((home.clone(), n.clone())),
        NamespaceTarget::Principal { .. } => None,
      })
      .collect();
    let mut records = Vec::new();
    if !dry_run {
      records.push(Record::Plan {
        steps: plan.steps.iter().map(|s| (s.name.clone(), s.digest.clone())).collect(),
      });
    }
    Self {
      check: None,
      plan,
      journal,
      dry_run,
      step: 0,
      units: Vec::new(),
      outstanding: None,
      targets,
      prepared: false,
      host: TargetModules::new(),
      ns_signers: BTreeMap::new(),
      planned: BTreeSet::new(),
      outcomes: Vec::new(),
      records,
      stopped: false,
      now,
      poll_errors: 0,
      last_poll_error: None,
      breaks: BTreeMap::new(),
      breaking_policy: BreakingPolicy::Strict,
    }
  }

  /// Allows breaking module upgrades when deploying to a local network (such
  /// as `pact dev`). Ignored on remote networks.
  #[must_use]
  pub const fn with_accept_all_breaking(mut self, accept: bool) -> Self {
    self.breaking_policy = if accept {
      BreakingPolicy::AllowLocal
    } else {
      BreakingPolicy::Strict
    };
    self
  }

  /// Records to persist before the next request is performed.
  pub fn take_records(&mut self) -> Vec<Record> {
    let records = std::mem::take(&mut self.records);
    self.journal.records.extend(records.iter().cloned());
    records
  }

  /// The next request, or the report once there is none; `now` is the
  /// wall clock, for commands' creation times and TTLs.
  ///
  /// # Panics
  ///
  /// Called again before the last request was answered.
  pub fn next(&mut self, now: Time) -> Next {
    assert!(self.outstanding.is_none(), "answer the last request first");
    self.now = now;
    if !self.prepared {
      if self.refuse_remote_zk() {
        return Next::Done(Report {
          namespace: self.targets.get(&self.plan.home).cloned(),
          outcomes: std::mem::take(&mut self.outcomes),
        });
      }
      if let Some(request) = self.next_derive() {
        return Next::Request(request);
      }
      self.prepare();
    }
    if let Some(request) = self.next_check() {
      return Next::Request(request);
    }
    loop {
      if self.stopped || self.step >= self.plan.steps.len() {
        return Next::Done(Report {
          namespace: self.targets.get(&self.plan.home).cloned(),
          outcomes: std::mem::take(&mut self.outcomes),
        });
      }
      if self.units.is_empty() {
        self.start_step();
      }
      if let Some(request) = self.advance() {
        return Next::Request(request);
      }
      if let Some(request) = self.poll() {
        return Next::Request(request);
      }
      self.finish_step();
    }
  }

  /// The answer to the last request; with none outstanding, nothing.
  pub fn answer(&mut self, response: Response) {
    let Some(outstanding) = self.outstanding.take() else {
      return;
    };
    match outstanding {
      Outstanding::Derive(home) => self.answer_derive(&home, response),
      Outstanding::Check => self.answer_check(response),
      Outstanding::Unit(i) => self.answer_unit(i, response),
      Outstanding::Sign(indices) => self.answer_sign(&indices, response),
      Outstanding::Poll(chain) => self.answer_poll(chain, response),
    }
  }

  /// Refuses raw deployment of non-Kadena / ZK projects, contracts, install/upgrade
  /// hooks, or deploy transactions to remote Kadena networks before any RPC is issued.
  fn refuse_remote_zk(&mut self) -> bool {
    if self.plan.local {
      return false;
    }
    let mut refused = false;
    let default_chain = self.plan.chains.first().copied().unwrap_or(ChainId(0));

    if self.plan.project_target.as_str() != TargetId::KADENA {
      self.outcomes.push(Outcome::new(
        "target",
        default_chain,
        Status::Refused,
        "skip",
        format!(
          "cannot deploy project targeting `{}` raw to remote Kadena network `{}`: non-Kadena/ZK targets cannot be deployed raw to remote Kadena networks; run `pact build --target kadena` first",
          self.plan.project_target, self.plan.network
        ),
      ));
      refused = true;
    } else if self.plan.parse_options.extended_types || self.plan.parse_options.syntax_sugars {
      self.outcomes.push(Outcome::new(
        "language",
        default_chain,
        Status::Refused,
        "skip",
        format!(
          "cannot deploy project with opt-in `[language]` extensions enabled raw to remote Kadena network `{}`: extended types and syntax sugars must be lowered before remote deployment; run `pact build --target kadena` first",
          self.plan.network
        ),
      ));
      refused = true;
    }

    for step in &self.plan.steps {
      let chain = step.chains.first().copied().unwrap_or(default_chain);
      match &step.kind {
        StepKind::File(file) => {
          let mut reasons = Vec::new();
          if pactbox_target::module_uses_zk(&file.source) {
            reasons.push("references virtual `zk.*` intrinsics".to_owned());
          }
          if let Some(reason) = non_kadena_model_reason(&file.source) {
            reasons.push(reason);
          }
          if file.on_install.iter().any(|c| pactbox_target::module_uses_zk(c)) {
            reasons.push("`on_install` hook references virtual `zk.*` intrinsics".to_owned());
          }
          if file.on_upgrade.iter().any(|c| pactbox_target::module_uses_zk(c)) {
            reasons.push("`on_upgrade` hook references virtual `zk.*` intrinsics".to_owned());
          }
          if !reasons.is_empty() {
            self.outcomes.push(Outcome::new(
              &step.name,
              chain,
              Status::Refused,
              "skip",
              format!(
                "cannot deploy `{}` raw to remote Kadena network `{}` ({}): modules referencing virtual `zk.*` intrinsics or non-Kadena/ZK `@model` targets cannot be deployed raw to remote Kadena networks; run `pact build --target kadena` first",
                file.path,
                self.plan.network,
                reasons.join("; ")
              ),
            ));
            refused = true;
          }
        },
        StepKind::Transaction(tx) => {
          let uses_in_code = pactbox_target::module_uses_zk(&tx.code);
          let uses_in_check = tx.check.as_deref().is_some_and(pactbox_target::module_uses_zk);
          if uses_in_code || uses_in_check {
            let where_found = match (uses_in_code, uses_in_check) {
              (true, true) => "transaction `code` and `check`",
              (true, false) => "transaction `code`",
              (false, true) => "transaction `check`",
              (false, false) => unreachable!(),
            };
            self.outcomes.push(Outcome::new(
              &step.name,
              chain,
              Status::Refused,
              "skip",
              format!(
                "cannot run deploy step `{}` raw on remote Kadena network `{}`: {where_found} references virtual `zk.*` intrinsics; run `pact build --target kadena` first",
                step.name, self.plan.network
              ),
            ));
            refused = true;
          }
        },
        StepKind::Namespace | StepKind::Keyset { .. } | StepKind::Fund { .. } => {},
      }
    }
    if refused {
      self.stopped = true;
      self.prepared = true;
    }
    refused
  }

  /// A `/local` naming the principal namespace of the first home
  /// namespace bound to one and not named yet.
  fn next_derive(&mut self) -> Option<Request> {
    let (home, keyset) = self.plan.homes.iter().find_map(|(home, target)| match target {
      NamespaceTarget::Principal { keyset } if !self.targets.contains_key(home) => Some((home.clone(), keyset.clone())),
      _ => None,
    })?;
    let chain = self.plan.chains.first().copied()?;
    let guard = self.plan.keyset(&keyset).cloned()?;
    let query = Run::query(
      "(ns.create-principal-namespace (read-keyset \"ks\"))".to_owned(),
      object(vec![("ks", keyset_value(&guard))]),
      vec![self.gas_signer()],
    );
    let command = self.command(chain, &query, BLOCK_GAS_LIMIT, "derive");
    self.outstanding = Some(Outstanding::Derive(home));
    Some(Request::Local {
      chain,
      command,
      preflight: false,
    })
  }

  fn answer_derive(&mut self, home: &str, response: Response) {
    let chain = self.plan.chains.first().copied().unwrap_or(ChainId(0));
    let named = match response {
      Response::Local(Ok(r)) => match success(&r).and_then(text) {
        Some(name) => Ok(name.to_owned()),
        None => Err(failure(&r).unwrap_or("no principal namespace").to_owned()),
      },
      Response::Local(Err(e)) => Err(e),
      _ => Err("unexpected answer".to_owned()),
    };
    match named {
      Ok(name) => {
        self.targets.insert(home.to_owned(), name);
      },
      Err(e) => {
        self.push(Outcome::new("namespace", chain, Status::Refused, "skip", e));
        self.stopped = true;
        self.prepared = true;
      },
    }
  }

  /// Binds every file, the dependencies' and the project's, to the
  /// network's namespaces through the checker's binding
  /// (`pactbox_repl::check::bind_file`), in an order where each comes
  /// after the files defining what it uses, and queues the check before
  /// sending.
  fn prepare(&mut self) {
    self.prepared = true;
    if self.stopped {
      return;
    }
    if !self.dry_run && !self.targets.is_empty() && self.journal.namespaces() != self.targets {
      self.records.push(Record::Namespaces {
        namespaces: self.targets.clone(),
      });
    }
    let mut binding = Binding::new();
    for (home, names) in &self.plan.names {
      if let Some(target) = self.targets.get(home) {
        binding.bind(
          NamespaceName(Text::from(home.as_str())),
          NamespaceName(Text::from(target.as_str())),
          names.iter().map(|n| Text::from(n.as_str())),
        );
      }
    }
    let mut host = self.plan.target_modules.clone();
    let mut i = 0;
    while i < self.plan.steps.len() {
      if !matches!(self.plan.steps[i].kind, StepKind::File(_)) {
        i += 1;
        continue;
      }
      let start = i;
      while i < self.plan.steps.len() && matches!(self.plan.steps[i].kind, StepKind::File(_)) {
        i += 1;
      }
      if !self.bind_file_group(start, i, &mut host, &binding) {
        return;
      }
    }
    if !self.bind_transactions(&host, &binding) {
      return;
    }
    self.host = host;
    let queue: Vec<(usize, ChainId)> = self
      .plan
      .steps
      .iter()
      .enumerate()
      .filter(|(_, s)| matches!(&s.kind, StepKind::File(f) if !f.forms.is_empty()))
      .flat_map(|(i, s)| s.chains.iter().map(move |c| (i, *c)))
      .collect();
    self.check = (!queue.is_empty()).then_some(Check {
      queue,
      answers: Vec::new(),
    });
  }

  /// Binds and topologically orders one contiguous slice of `StepKind::File`
  /// steps against `host`, inserting every bound module into `host`.
  fn bind_file_group(&mut self, start: usize, end: usize, host: &mut TargetModules, binding: &Binding) -> bool {
    let mut pending: Vec<usize> = (start..end).collect();
    let mut order = Vec::with_capacity(pending.len());
    while !pending.is_empty() {
      let mut deferred = Vec::new();
      let mut first_lack = None;
      for &idx in &pending {
        match self.bind_step(idx, host, binding) {
          Ok(modules) => {
            for m in modules {
              host.insert(m);
            }
            order.push(idx);
          },
          Err(e) if e.lacks_module() => {
            first_lack.get_or_insert((idx, e.to_string()));
            deferred.push(idx);
          },
          Err(e) => {
            self.refuse_binding(idx, &e.to_string());
            return false;
          },
        }
      }
      if deferred.len() == pending.len() {
        if let Some((idx, e)) = first_lack {
          self.refuse_binding(idx, &e);
          return false;
        }
        break;
      }
      pending = deferred;
    }
    let mut chunk: Vec<Option<Step>> = self
      .plan
      .steps
      .splice(start..end, std::iter::empty())
      .map(Some)
      .collect();
    let reordered: Vec<Step> = order.into_iter().filter_map(|idx| chunk[idx - start].take()).collect();
    self.plan.steps.splice(start..start, reordered);
    true
  }

  /// Binds every `StepKind::Transaction` step's code and check against `host`.
  fn bind_transactions(&mut self, host: &TargetModules, binding: &Binding) -> bool {
    let project = self.targets.get(&self.plan.home).cloned();
    for i in 0..self.plan.steps.len() {
      if let StepKind::Transaction(tx) = &self.plan.steps[i].kind {
        let name = self.plan.steps[i].name.clone();
        let target_ns = self.targets.get(&tx.home).cloned().or_else(|| project.clone());
        let ns_name = target_ns.as_ref().map(|p| NamespaceName(Text::from(p.as_str())));
        let bind = |code: &str| bind_file(&name, code, host, ns_name.as_ref(), binding);
        let mut code = match bind(&tx.code) {
          Ok(f) => f.text,
          Err(e) => {
            self.refuse_binding(i, &e.to_string());
            return false;
          },
        };
        if tx.package.is_some()
          && let Some(ns) = target_ns.as_deref()
          && !ns.is_empty()
          && !starts_with_namespace(&code)
        {
          code = format!("(namespace {})\n{code}", literal(ns));
        }
        let check = match tx.check.as_deref().map(bind).transpose() {
          Ok(c) => c.map(|f| f.text),
          Err(e) => {
            self.refuse_binding(i, &e.to_string());
            return false;
          },
        };
        if let StepKind::Transaction(tx) = &mut self.plan.steps[i].kind {
          tx.code = code;
          tx.check = check;
        }
      }
    }
    true
  }

  /// Binds the file of step `i` and the code its install and upgrade
  /// append; the modules it defines.
  fn bind_step(&mut self, i: usize, host: &TargetModules, binding: &Binding) -> Result<Vec<ModuleData>, BindError> {
    let StepKind::File(file) = &self.plan.steps[i].kind else {
      return Ok(Vec::new());
    };
    let namespace = self
      .targets
      .get(&file.home)
      .map(|t| NamespaceName(Text::from(t.as_str())));
    let bound = bind_file(&file.path, &file.source, host, namespace.as_ref(), binding)?;
    let mut after = host.clone();
    for m in &bound.modules {
      after.insert(m.clone());
    }
    let extra = |code: &String| bind_file(&file.path, code, &after, namespace.as_ref(), binding).map(|f| f.text);
    let on_install = file.on_install.iter().map(extra).collect::<Result<Vec<_>, _>>()?;
    let on_upgrade = file.on_upgrade.iter().map(extra).collect::<Result<Vec<_>, _>>()?;
    let forms = forms_of(&bound.text, &bound.modules);
    let modules = bound.modules.clone();
    if let StepKind::File(file) = &mut self.plan.steps[i].kind {
      file.text = bound.text;
      file.forms = forms;
      file.on_install = on_install;
      file.on_upgrade = on_upgrade;
    }
    Ok(modules)
  }

  fn refuse_binding(&mut self, i: usize, message: &str) {
    let step = &self.plan.steps[i];
    let chain = step.chains.first().copied().unwrap_or(ChainId(0));
    let name = step.name.clone();
    self.push(Outcome::new(
      &name,
      chain,
      Status::Refused,
      "skip",
      format!("does not bind: {message}"),
    ));
    self.stopped = true;
  }

  fn next_check(&mut self) -> Option<Request> {
    let check = self.check.as_mut()?;
    let Some(&(index, chain)) = check.queue.first() else {
      self.check = None;
      return None;
    };
    let StepKind::File(file) = &self.plan.steps[index].kind else {
      return None;
    };
    let Some(form) = file.forms.get(check.answers.len()) else {
      check.queue.remove(0);
      check.answers.clear();
      return self.next_check();
    };
    let code = format!("(describe-module {})", literal(&form.name));
    let command = self.command(
      chain,
      &Run::query(code, object(Vec::new()), Vec::new()),
      BLOCK_GAS_LIMIT,
      "check",
    );
    self.outstanding = Some(Outstanding::Check);
    Some(Request::Local {
      chain,
      command,
      preflight: false,
    })
  }

  fn answer_check(&mut self, response: Response) {
    let Some(check) = self.check.as_mut() else { return };
    let Some(&(index, chain)) = check.queue.first() else {
      return;
    };
    let StepKind::File(file) = self.plan.steps[index].kind.clone() else {
      return;
    };
    let refused = match response {
      Response::Local(Ok(r)) => {
        check.answers.push(*r);
        if check.answers.len() < file.forms.len() {
          return;
        }
        let answers = std::mem::take(&mut check.answers);
        match interfaces(&file, &answers) {
          Ok(Some(_)) => None,
          Ok(None) => self.breaking(&file, &answers).err(),
          Err(e) => Some(e),
        }
      },
      Response::Local(Err(e)) => Some(e),
      _ => Some("unexpected answer".to_owned()),
    };
    let Some(check) = self.check.as_mut() else { return };
    let name = self.plan.steps[index].name.clone();
    check.answers.clear();
    check.queue.remove(0);
    if let Some(message) = refused {
      self.push(Outcome::new(&name, chain, Status::Refused, "skip", message));
      self.stopped = true;
      self.check = None;
    }
  }

  /// Refuses an upgrade that breaks a deployed module's callers, unless
  /// the plan accepts that module's break.
  fn breaking(&mut self, file: &FileStep, answers: &[CommandResult]) -> Result<(), String> {
    for (form, answer) in file.forms.iter().zip(answers) {
      let Ok(Some(ModuleDescription { code, .. })) = described(answer) else {
        continue;
      };
      if form.interface || code == form.code || self.accepts_break(&form.name) {
        continue;
      }
      let key = (code.clone(), form.code.clone());
      let namespace = form.name.rsplit_once('.').map(|(ns, _)| ns.to_owned());
      let found = self
        .breaks
        .entry(key)
        .or_insert_with(|| {
          let old = surface(namespace.as_deref(), &code, &self.host)?;
          let new = surface(namespace.as_deref(), &form.code, &self.host)?;
          Ok(breaking(&old, &new))
        })
        .clone();
      match found {
        Ok(changes) if changes.is_empty() => {},
        Ok(changes) => {
          return Err(format!(
            "upgrading {} would break its callers: it {}; pass --accept-breaking {} if that is intended",
            form.name,
            changes.join(", "),
            form.name
          ));
        },
        Err(e) => return Err(format!("{} on chain does not lower: {e}", form.name)),
      }
    }
    Ok(())
  }

  fn accepts_break(&self, module: &str) -> bool {
    if self.breaking_policy == BreakingPolicy::AllowLocal && self.plan.local {
      return true;
    }
    let bare = module.rsplit_once('.').map_or(module, |(_, m)| m);
    self
      .plan
      .options
      .accept_breaking
      .iter()
      .any(|m| m == module || m == bare)
  }

  fn start_step(&mut self) {
    let step = &self.plan.steps[self.step];
    self.units = step
      .chains
      .iter()
      .map(|&chain| Unit {
        chain,
        phase: match (
          self.journal.awaiting(&step.name, chain),
          self.journal.pending(&step.name, chain),
        ) {
          _ if self.dry_run => Phase::Probe(Vec::new()),
          (Some(a), _) => Phase::Collect(a),
          (None, Some(p)) => Phase::Resume(p),
          (None, None) => Phase::Probe(Vec::new()),
        },
      })
      .collect();
  }

  /// Moves units forward until one needs a request. Probes and preflights
  /// go first on every chain, so a refusal on any chain stops the step
  /// before it is sent anywhere.
  fn advance(&mut self) -> Option<Request> {
    loop {
      let reading = self.units.iter().position(|u| {
        matches!(
          u.phase,
          Phase::Resume(_) | Phase::Collect(_) | Phase::Resend(_) | Phase::Probe(_) | Phase::Preflight(_)
        )
      });
      let index = if let Some(i) = reading {
        i
      } else {
        let step = &self.plan.steps[self.step].name;
        if self
          .outcomes
          .iter()
          .any(|o| &o.step == step && o.status == Status::Refused)
        {
          self.abandon_unsent();
          return None;
        }
        let signing: Vec<usize> = self
          .units
          .iter()
          .enumerate()
          .filter_map(|(i, u)| matches!(u.phase, Phase::Sign(..)).then_some(i))
          .collect();
        if !signing.is_empty() {
          let items = signing
            .iter()
            .filter_map(|&i| match &self.units[i].phase {
              Phase::Sign(run, payload, _) => {
                let cmd = payload.to_json();
                let hash = PactHash::of(cmd.as_bytes());
                let keys = run.signers.iter().map(|(k, _)| k.clone()).collect();
                Some(SignItem {
                  chain: self.units[i].chain,
                  hash,
                  payload: cmd,
                  keys,
                })
              },
              _ => None,
            })
            .collect();
          self.outstanding = Some(Outstanding::Sign(signing));
          return Some(Request::Sign {
            step: self.plan.steps[self.step].name.clone(),
            items,
          });
        }
        self.units.iter().position(|u| matches!(u.phase, Phase::Send(..)))?
      };
      if let Some(request) = self.step_unit(index) {
        self.outstanding = Some(Outstanding::Unit(index));
        return Some(request);
      }
    }
  }

  fn abandon_unsent(&mut self) {
    let name = self.plan.steps[self.step].name.clone();
    for i in 0..self.units.len() {
      if matches!(self.units[i].phase, Phase::Sign(..) | Phase::Send(..)) {
        let chain = self.units[i].chain;
        self.units[i].phase = Phase::Done;
        self.push(Outcome::new(
          &name,
          chain,
          Status::Refused,
          "skip",
          "not sent: the step is refused on another chain".to_owned(),
        ));
      }
    }
  }

  /// One move of a unit: a request, or `None` once it moved without one.
  fn step_unit(&mut self, i: usize) -> Option<Request> {
    let chain = self.units[i].chain;
    let phase = std::mem::replace(&mut self.units[i].phase, Phase::Done);
    match phase {
      Phase::Resume(p) => {
        if p.expires < self.now_seconds() {
          self.records.push(Record::Refused {
            step: self.plan.steps[self.step].name.clone(),
            chain,
            message: "its time-to-live ran out before a run saw it on chain".to_owned(),
          });
          self.units[i].phase = Phase::Probe(Vec::new());
          return None;
        }
        self.units[i].phase = Phase::Resume(p.clone());
        Some(Request::Poll {
          chain,
          keys: vec![p.key],
          attempt: 0,
        })
      },
      Phase::Collect(p) => {
        if p.expires < self.now_seconds() {
          self.records.push(Record::Refused {
            step: self.plan.steps[self.step].name.clone(),
            chain,
            message: "its time-to-live ran out before its signatures were in".to_owned(),
          });
          self.units[i].phase = Phase::Probe(Vec::new());
          return None;
        }
        let request = Request::Collect {
          step: self.plan.steps[self.step].name.clone(),
          chain,
          hash: p.key,
          payload: p.command.clone(),
        };
        self.units[i].phase = Phase::Collect(p);
        Some(request)
      },
      Phase::Resend(p) => {
        let Ok(command) = Command::from_json(&p.command) else {
          self.units[i].phase = Phase::Probe(Vec::new());
          return None;
        };
        self.units[i].phase = Phase::Resend(p);
        Some(Request::Send { chain, command })
      },
      Phase::Probe(answers) => self.probe_unit(i, chain, answers),
      Phase::Preflight(run) => {
        let payload = self.payload(chain, &run, BLOCK_GAS_LIMIT, "preflight");
        // An SLH-DSA signature's bytes cost hundreds of gas, which the
        // estimate's margin does not cover, so such a command is estimated
        // with stand-ins of its signatures' sizes.
        let sigs = if payload.client_schemes() == SigSchemes::PostQuantum {
          payload.signers.iter().map(Signer::placeholder_sig).collect()
        } else {
          Vec::new()
        };
        let command = Command::new(payload.to_json(), sigs);
        self.units[i].phase = Phase::Preflight(run);
        Some(Request::Local {
          chain,
          command,
          preflight: true,
        })
      },
      Phase::Sign(run, payload, gas) => {
        self.units[i].phase = Phase::Sign(run, payload, gas);
        None
      },
      Phase::Send(command, sent) => {
        let step = &self.plan.steps[self.step];
        self.records.push(Record::Prepared {
          step: step.name.clone(),
          chain,
          digest: step.digest.clone(),
          key: command.hash,
          command: command.to_json(),
          expires: self.now_seconds() + self.ttl(),
        });
        let request = Request::Send {
          chain,
          command: command.clone(),
        };
        self.units[i].phase = Phase::Send(command, sent);
        Some(request)
      },
      Phase::Wait { .. } | Phase::Done => {
        self.units[i].phase = phase;
        None
      },
    }
  }

  /// A probing unit's next query, or its decision.
  fn probe_unit(&mut self, i: usize, chain: ChainId, answers: Vec<CommandResult>) -> Option<Request> {
    match self.probe(chain, &answers) {
      Probe::Ask(code, data) => {
        let query = Run::query(code, data, self.probe_signers(chain));
        let command = self.command(chain, &query, BLOCK_GAS_LIMIT, "probe");
        self.units[i].phase = Phase::Probe(answers);
        Some(Request::Local {
          chain,
          command,
          preflight: false,
        })
      },
      Probe::Skip(why) => {
        let name = self.plan.steps[self.step].name.clone();
        self.push(Outcome::new(&name, chain, Status::Skipped, "skip", why));
        None
      },
      Probe::Refuse(why) => {
        let name = self.plan.steps[self.step].name.clone();
        let status = if self.dry_run && self.planned.contains(&chain) {
          Status::Deferred
        } else {
          Status::Refused
        };
        self.push(Outcome::new(&name, chain, status, "skip", why));
        None
      },
      Probe::Run(run) => {
        self.units[i].phase = Phase::Preflight(run);
        None
      },
    }
  }

  /// The signatures gathered offline for a waiting command, or why they
  /// are not all in.
  fn collected(&mut self, i: usize, name: &str, waiting: Pending, collected: Result<Command, String>) {
    let chain = self.units[i].chain;
    match collected {
      Ok(command) if command.hash == waiting.key => {
        self.units[i].phase = Phase::Send(
          command,
          Sent {
            action: "run",
            detail: "signed offline".to_owned(),
            gas: None,
            digest: waiting.digest,
          },
        );
      },
      Ok(_) => self.push(Outcome::new(
        name,
        chain,
        Status::Failed,
        "run",
        "the signed command is not the one waiting for signatures".to_owned(),
      )),
      Err(why) => self.push(Outcome::new(name, chain, Status::Waiting, "run", why)),
    }
  }

  /// A command whose signatures are to be gathered offline at `path`.
  fn awaiting(&mut self, name: &str, chain: ChainId, digest: String, run: &Run, payload: &Payload, path: &str) {
    let cmd = payload.to_json();
    self.records.push(Record::Awaiting {
      step: name.to_owned(),
      chain,
      digest,
      key: PactHash::of(cmd.as_bytes()),
      command: cmd,
      expires: self.now_seconds() + self.ttl(),
    });
    self.push(Outcome::new(
      name,
      chain,
      Status::Waiting,
      run.action,
      format!("signatures needed in {path}"),
    ));
  }

  fn answer_unit(&mut self, i: usize, response: Response) {
    let chain = self.units[i].chain;
    let name = self.plan.steps[self.step].name.clone();
    let phase = std::mem::replace(&mut self.units[i].phase, Phase::Done);
    match (phase, response) {
      (Phase::Resume(p), Response::Polled(Ok(results))) => match results.into_iter().find(|r| r.req_key == p.key) {
        Some(r) => {
          self.record_result(&name, chain, &p.digest, &r);
          self.units[i].phase = Phase::Probe(Vec::new());
        },
        None => self.units[i].phase = Phase::Resend(p),
      },
      (Phase::Resend(p), Response::Sent(Ok(_))) => {
        self.units[i].phase = Phase::Wait {
          key: p.key,
          sent: Sent {
            action: "resume",
            detail: "sent again after an interrupted run".to_owned(),
            gas: None,
            digest: p.digest.clone(),
          },
          since: self.now_seconds(),
          attempt: 0,
        };
      },
      (Phase::Resend(_), Response::Sent(Err(_))) => self.units[i].phase = Phase::Probe(Vec::new()),
      (Phase::Collect(p), Response::Collected(collected)) => self.collected(i, &name, p, collected),
      (Phase::Probe(mut answers), Response::Local(Ok(r))) => {
        answers.push(*r);
        self.units[i].phase = Phase::Probe(answers);
      },
      (Phase::Preflight(run), Response::Local(Ok(r))) => self.preflighted(i, chain, &name, run, &r),
      (Phase::Send(command, sent), Response::Sent(Ok(_))) => {
        self.records.push(Record::Sent {
          step: name,
          chain,
          key: command.hash,
        });
        self.units[i].phase = Phase::Wait {
          key: command.hash,
          sent,
          since: self.now_seconds(),
          attempt: 0,
        };
      },
      (Phase::Send(command, sent), Response::Sent(Err(e))) => {
        self.records.push(Record::Refused {
          step: name.clone(),
          chain,
          message: e.clone(),
        });
        self.push(Outcome::new(&name, chain, Status::Failed, sent.action, e).with(None, Some(command.hash)));
      },
      (phase, Response::Local(Err(e)) | Response::Polled(Err(e))) => {
        let action = match &phase {
          Phase::Preflight(r) | Phase::Sign(r, ..) => r.action,
          _ => "skip",
        };
        self.push(Outcome::new(&name, chain, Status::Failed, action, e));
      },
      (phase, _) => {
        self.units[i].phase = phase;
        self.push(Outcome::new(
          &name,
          chain,
          Status::Failed,
          "skip",
          "unexpected answer".to_owned(),
        ));
      },
    }
  }

  fn answer_sign(&mut self, indices: &[usize], response: Response) {
    let name = self.plan.steps[self.step].name.clone();
    let digest = self.plan.steps[self.step].digest.clone();
    let Response::Signed(outcomes) = response else {
      for &i in indices {
        let chain = self.units[i].chain;
        let phase = std::mem::replace(&mut self.units[i].phase, Phase::Done);
        let action = match &phase {
          Phase::Sign(r, ..) => r.action,
          _ => "skip",
        };
        self.push(Outcome::new(
          &name,
          chain,
          Status::Failed,
          action,
          "unexpected answer".to_owned(),
        ));
      }
      return;
    };
    let mut outcomes = outcomes.into_iter();
    for &i in indices {
      let chain = self.units[i].chain;
      let phase = std::mem::replace(&mut self.units[i].phase, Phase::Done);
      let Phase::Sign(run, payload, gas) = phase else {
        self.units[i].phase = phase;
        continue;
      };
      match outcomes.next() {
        Some(SignOutcome::Signed(sigs)) => {
          let command = Command::new(payload.to_json(), sigs);
          self.units[i].phase = Phase::Send(
            command,
            Sent {
              action: run.action,
              detail: run.detail,
              gas: Some(gas),
              digest: digest.clone(),
            },
          );
        },
        Some(SignOutcome::Pending(path)) => {
          self.awaiting(&name, chain, digest.clone(), &run, &payload, &path);
        },
        Some(SignOutcome::Failed(e)) => {
          self.push(Outcome::new(&name, chain, Status::Failed, run.action, e));
        },
        None => {
          self.push(Outcome::new(
            &name,
            chain,
            Status::Failed,
            run.action,
            "the signer omitted this chain".to_owned(),
          ));
        },
      }
    }
  }

  /// A preflight's answer: the gas a step needs, then signing, or for a
  /// dry run the planned outcome.
  fn preflighted(&mut self, i: usize, chain: ChainId, name: &str, run: Run, r: &CommandResult) {
    if let Some(message) = failure(r) {
      let status = if self.dry_run && self.planned.contains(&chain) {
        Status::Deferred
      } else {
        Status::Refused
      };
      self.push(Outcome::new(
        name,
        chain,
        status,
        run.action,
        format!("preflight: {message}"),
      ));
      return;
    }
    let limit = (r.gas + r.gas / 10 + 1).min(BLOCK_GAS_LIMIT);
    if self.dry_run {
      self.planned.insert(chain);
      self.push(Outcome::new(name, chain, Status::Planned, run.action, run.detail).with(Some(r.gas), None));
      return;
    }
    let payload = self.payload(chain, &run, limit, name);
    self.units[i].phase = Phase::Sign(run, Box::new(payload), r.gas);
  }

  /// A poll for every key waiting on the first chain that has one.
  fn poll(&mut self) -> Option<Request> {
    let unit = self.units.iter().find(|u| matches!(u.phase, Phase::Wait { .. }))?;
    let chain = unit.chain;
    let mut keys = Vec::new();
    let mut attempt = 0;
    for u in &self.units {
      if let Phase::Wait { key, attempt: a, .. } = &u.phase
        && u.chain == chain
      {
        keys.push(*key);
        attempt = attempt.max(*a);
      }
    }
    self.outstanding = Some(Outstanding::Poll(chain));
    Some(Request::Poll { chain, keys, attempt })
  }

  fn answer_poll(&mut self, chain: ChainId, response: Response) {
    const MAX_CONSECUTIVE_POLL_ERRORS: usize = 10;
    let name = self.plan.steps[self.step].name.clone();
    let results = match response {
      Response::Polled(Ok(r)) => {
        self.poll_errors = 0;
        self.last_poll_error = None;
        r
      },
      Response::Polled(Err(e)) => {
        self.poll_errors += 1;
        self.last_poll_error = Some(e);
        Vec::new()
      },
      _ => Vec::new(),
    };
    let now = self.now_seconds();
    let poll_failed = self.poll_errors >= MAX_CONSECUTIVE_POLL_ERRORS;
    for i in 0..self.units.len() {
      if self.units[i].chain != chain {
        continue;
      }
      let Phase::Wait {
        key,
        sent,
        since,
        attempt,
      } = self.units[i].phase.clone()
      else {
        continue;
      };
      if let Some(r) = results.iter().find(|r| r.req_key == key) {
        self.record_result(&name, chain, &sent.digest, r);
        let status = if failure(r).is_some() {
          Status::Failed
        } else {
          Status::Done
        };
        let detail = failure(r).map_or(sent.detail, str::to_owned);
        self.units[i].phase = Phase::Done;
        self.push(Outcome::new(&name, chain, status, sent.action, detail).with(sent.gas.or(Some(r.gas)), Some(key)));
      } else if poll_failed {
        self.units[i].phase = Phase::Done;
        let reason = self.last_poll_error.as_deref().unwrap_or("unknown error");
        self.push(
          Outcome::new(
            &name,
            chain,
            Status::Failed,
            sent.action,
            format!(
              "poll failed after {} attempts ({reason}); it stays in the journal for the next run",
              self.poll_errors
            ),
          )
          .with(sent.gas, Some(key)),
        );
      } else if now - since > RESULT_WAIT {
        self.units[i].phase = Phase::Done;
        let detail = match &self.last_poll_error {
          Some(err) => format!("no result yet (last poll error: {err}); it stays in the journal for the next run"),
          None => "no result yet; it stays in the journal for the next run".to_owned(),
        };
        self.push(Outcome::new(&name, chain, Status::Failed, sent.action, detail).with(sent.gas, Some(key)));
      } else {
        self.units[i].phase = Phase::Wait {
          key,
          sent,
          since,
          attempt: attempt + 1,
        };
      }
    }
    if poll_failed {
      self.poll_errors = 0;
    }
  }

  fn finish_step(&mut self) {
    let name = &self.plan.steps[self.step].name;
    if self
      .outcomes
      .iter()
      .any(|o| &o.step == name && matches!(o.status, Status::Refused | Status::Failed | Status::Waiting))
    {
      self.stopped = true;
    }
    self.units.clear();
    self.step += 1;
  }

  fn record_result(&mut self, step: &str, chain: ChainId, digest: &str, r: &CommandResult) {
    self.records.push(Record::Result {
      step: step.to_owned(),
      chain,
      digest: digest.to_owned(),
      key: r.req_key.hash().unwrap_or_else(|| PactHash::of(b"")),
      ok: failure(r).is_none(),
      result: r.to_json(),
    });
  }

  fn push(&mut self, outcome: Outcome) {
    self.outcomes.push(outcome);
  }

  /// A command's time-to-live: Chainweb's longest for commands signed
  /// offline, which may wait days for their signatures.
  fn ttl(&self) -> i64 {
    if self.plan.options.offline_sign {
      OFFLINE_TTL
    } else {
      TTL
    }
  }

  fn now_seconds(&self) -> i64 {
    self.now.posix_micros() / 1_000_000
  }

  fn payload(&self, chain: ChainId, run: &Run, gas_limit: u64, purpose: &str) -> Payload {
    Payload {
      rpc: PactRpc::Exec(ExecMsg {
        code: run.code.clone(),
        data: run.data.clone(),
      }),
      nonce: format!("pact deploy {purpose} {chain} {}", self.now.posix_micros()),
      meta: PublicMeta {
        chain_id: chain.to_string(),
        sender: run.sender.as_deref().unwrap_or(&self.plan.gas.account).to_owned(),
        gas_limit,
        gas_price: self.plan.gas.price.clone(),
        ttl: Integer::from(self.ttl()),
        creation_time: Integer::from(self.now_seconds()),
      },
      signers: run
        .signers
        .iter()
        .map(|(k, caps)| Signer::for_keyset_key(k, caps.clone()))
        .collect(),
      verifiers: None,
      network_id: Some(self.plan.network_id.clone()),
    }
  }

  /// An unsigned command, for `/local` with signature checks off.
  fn command(&self, chain: ChainId, run: &Run, gas_limit: u64, purpose: &str) -> Command {
    Command::new(self.payload(chain, run, gas_limit, purpose).to_json(), Vec::new())
  }

  fn gas_signer(&self) -> (String, Vec<SigCapability>) {
    (
      self.plan.gas.public.clone(),
      cap("coin.GAS", Vec::new()).into_iter().collect(),
    )
  }

  /// The signers a probe lists, so that `/local` checks governance as the
  /// real transaction would.
  fn probe_signers(&self, chain: ChainId) -> Vec<(String, Vec<SigCapability>)> {
    match &self.plan.steps[self.step].kind {
      StepKind::File(file) => self.file_signers(chain, file),
      _ => vec![self.gas_signer()],
    }
  }

  /// Every key the plan knows, for intersecting with guards found on chain.
  fn known_keys(&self) -> BTreeSet<String> {
    let mut keys: BTreeSet<String> = self
      .plan
      .keysets
      .values()
      .flat_map(|k| k.keys.iter().map(ToString::to_string))
      .collect();
    keys.insert(Signer::for_keyset_key(&self.plan.gas.public, Vec::new()).keyset_key());
    keys.extend(self.plan.ns_admin.clone());
    keys
  }

  fn guard_signers(&self, guard: Option<&PactValue>) -> Vec<String> {
    let known = self.known_keys();
    keyset_of(guard).map_or_else(Vec::new, |ks| {
      ks.keys
        .iter()
        .map(ToString::to_string)
        .filter(|k| known.contains(k))
        .collect()
    })
  }

  fn signers(&self, extra: Vec<(String, SigCapability)>) -> Vec<(String, Vec<SigCapability>)> {
    let (gas_key, gas_caps) = self.gas_signer();
    let mut out: Vec<(String, Vec<SigCapability>)> = vec![(gas_key, gas_caps)];
    for (raw_key, c) in extra {
      let key = self.plan.signer_for_keyset_key(&raw_key).to_owned();
      match out.iter_mut().find(|(k, _)| *k == key) {
        Some((_, caps)) => {
          if !caps.iter().any(|x| same_cap(x, &c)) {
            caps.push(c);
          }
        },
        None => out.push((key, vec![c])),
      }
    }
    out
  }

  fn file_signers(&self, chain: ChainId, file: &FileStep) -> Vec<(String, Vec<SigCapability>)> {
    let ns = self.targets.get(&file.home).cloned().unwrap_or_default();
    let mut extra = Vec::new();
    for key in self.namespace_signers(chain, &ns) {
      extra.extend(cap("pact.NAMESPACE", vec![string(&ns)]).map(|c| (key.clone(), c)));
    }
    for form in &file.forms {
      match &form.governance {
        Some(Governance::KeySet(ksn)) => {
          let role = file.keysets.get(&*ksn.name);
          if let Some(ks) = role.and_then(|r| self.plan.keysets.get(r)) {
            for key in &ks.keys {
              extra.extend(cap("pact.MODULE_KEYSET", vec![string(&form.name)]).map(|c| (key.to_string(), c)));
            }
          }
        },
        Some(Governance::Capability(fqn)) => {
          for ks in self.plan.keysets.values() {
            for key in &ks.keys {
              extra.extend(cap(&format!("{}.{}", fqn.module, fqn.name), Vec::new()).map(|c| (key.to_string(), c)));
            }
          }
        },
        None => {},
      }
    }
    self.signers(extra)
  }

  /// The keys that satisfy namespace `ns`'s user guard on `chain`: the
  /// project's namespace's as its namespace step found them; none for a
  /// namespace a dependency is bound to by name, whose user guard is its
  /// own business.
  fn namespace_signers(&self, chain: ChainId, ns: &str) -> Vec<String> {
    if self.targets.get(&self.plan.home).is_some_and(|p| p == ns) {
      self.ns_signers.get(&chain).cloned().unwrap_or_default()
    } else {
      Vec::new()
    }
  }

  fn probe(&mut self, chain: ChainId, answers: &[CommandResult]) -> Probe {
    let step = self.plan.steps[self.step].clone();
    match &step.kind {
      StepKind::Namespace => self.probe_namespace(chain, answers),
      StepKind::Keyset { home, name, role } => self.probe_keyset(chain, home, name, role, answers),
      StepKind::Fund { account, public } => probe_fund(account, public, answers),
      StepKind::File(file) => self.probe_file(chain, file, answers),
      StepKind::Transaction(tx) => self.probe_transaction(&step, chain, tx, answers),
    }
  }

  fn probe_namespace(&mut self, chain: ChainId, answers: &[CommandResult]) -> Probe {
    match self.plan.target.clone() {
      NamespaceTarget::Name(name) => self.probe_named(chain, &name, answers),
      NamespaceTarget::Principal { keyset } => self.probe_principal(chain, &keyset, answers),
    }
  }

  /// A namespace by name: on a local network an absent one is registered
  /// and defined by the development `ns` administrator; elsewhere it must
  /// exist.
  fn probe_named(&mut self, chain: ChainId, name: &str, answers: &[CommandResult]) -> Probe {
    let Some(found) = answers.first() else {
      return Probe::Ask(format!("(describe-namespace {})", literal(name)), object(Vec::new()));
    };
    if failure(found).is_some_and(|m| m.starts_with("Namespace not found")) {
      let Some(admin) = self.plan.ns_admin.clone().filter(|_| self.plan.local) else {
        return Probe::Refuse(format!("namespace `{name}` does not exist on {}", self.plan.network));
      };
      let guard = KeySet {
        keys: [Text::from(admin.as_str())].into(),
        predicate: KeySetPredicate::KeysAll,
      };
      self.ns_signers.insert(chain, vec![admin.clone()]);
      let operate = cap("ns.OPERATE", Vec::new());
      return Probe::Run(Run {
        action: "define",
        code: format!(
          "(ns.write-registry {n} (read-keyset \"ks\") true)\n(define-namespace {n} (read-keyset \"ks\") (read-keyset \"ks\"))",
          n = literal(name)
        ),
        data: object(vec![("ks", keyset_value(&guard))]),
        signers: self.signers(operate.map(|c| (admin, c)).into_iter().collect()),
        sender: None,
        detail: format!("registered and defined by the development ns administrator: {name}"),
      });
    }
    if let Some(message) = failure(found) {
      return Probe::Refuse(message.to_owned());
    }
    let signers = self.guard_signers(success(found).and_then(|v| field(v, "user-guard")));
    self.ns_signers.insert(chain, signers);
    Probe::Skip(format!("namespace {name} exists"))
  }

  /// The principal namespace of a keyset, named by the target's own `ns`
  /// (section 2.10).
  fn probe_principal(&mut self, chain: ChainId, keyset: &str, answers: &[CommandResult]) -> Probe {
    let Some(guard) = self.plan.keyset(keyset).cloned() else {
      return Probe::Refuse(format!("no keyset `{keyset}`"));
    };
    let data = object(vec![("ks", keyset_value(&guard))]);
    let Some(name) = self.targets.get(&self.plan.home).cloned() else {
      return Probe::Refuse("the principal namespace was not named".to_owned());
    };
    let Some(found) = answers.first() else {
      return Probe::Ask(format!("(describe-namespace {})", literal(&name)), object(Vec::new()));
    };
    let ours: Vec<String> = guard.keys.iter().map(ToString::to_string).collect();
    let define = format!(
      "(define-namespace {} (read-keyset \"ks\") (read-keyset \"ks\"))",
      literal(&name)
    );
    if failure(found).is_some_and(|m| m.starts_with("Namespace not found")) {
      self.ns_signers.insert(chain, ours);
      return Probe::Run(Run {
        action: "define",
        code: define,
        data,
        signers: self.signers(Vec::new()),
        sender: None,
        detail: format!("principal namespace of keyset {keyset}: {name}"),
      });
    }
    if let Some(message) = failure(found) {
      return Probe::Refuse(message.to_owned());
    }
    let info = success(found);
    let admin = keyset_of(info.and_then(|v| field(v, "admin-guard")));
    let user = keyset_of(info.and_then(|v| field(v, "user-guard")));
    if admin != Some(&guard) {
      return Probe::Refuse(format!(
        "namespace {name} has another admin guard; only its admin can change it"
      ));
    }
    self.ns_signers.insert(chain, ours.clone());
    if user == Some(&guard) {
      return Probe::Skip(format!("namespace {name} exists with the project's guards"));
    }
    if !self.plan.options.accept_namespace_change {
      return Probe::Refuse(format!(
        "namespace {name} has another user guard, as when someone defined it first; pass --accept-namespace-change to redefine it"
      ));
    }
    let scoped = cap("pact.DEFINE_NAMESPACE", vec![string(&name)]);
    Probe::Run(Run {
      action: "redefine",
      code: define,
      data,
      signers: self.signers(
        ours
          .into_iter()
          .filter_map(|k| scoped.clone().map(|c| (k, c)))
          .collect(),
      ),
      sender: None,
      detail: format!("user guard set to keyset {keyset}"),
    })
  }

  fn probe_keyset(&mut self, chain: ChainId, home: &str, local: &str, role: &str, answers: &[CommandResult]) -> Probe {
    let Some(ns) = self.targets.get(home).cloned() else {
      return Probe::Refuse(format!("namespace `{home}` was not named"));
    };
    let Some(wanted) = self.plan.keyset(role).cloned() else {
      return Probe::Refuse(format!("no keyset `{role}`"));
    };
    let name = format!("{ns}.{local}");
    let Some(found) = answers.first() else {
      return Probe::Ask(format!("(describe-keyset {})", literal(&name)), object(Vec::new()));
    };
    let code = format!(
      "(namespace {})\n(define-keyset {} (read-keyset \"ks\"))",
      literal(&ns),
      literal(&name)
    );
    let data = object(vec![("ks", keyset_value(&wanted))]);
    if failure(found).is_some_and(|m| m.starts_with("Cannot find keyset")) {
      let mut extra = Vec::new();
      for key in self.namespace_signers(chain, &ns) {
        extra.extend(cap("pact.NAMESPACE", vec![string(&ns)]).map(|c| (key.clone(), c)));
      }
      return Probe::Run(Run {
        action: "define",
        code,
        data,
        signers: self.signers(extra),
        sender: None,
        detail: name,
      });
    }
    if let Some(message) = failure(found) {
      return Probe::Refuse(message.to_owned());
    }
    let current = success(found);
    if keyset_of(current) == Some(&wanted) {
      return Probe::Skip(format!("keyset {name} has the network's keys"));
    }
    let old = self.guard_signers(current);
    let define = cap("pact.DEFINE_KEYSET", vec![string(&name)]);
    Probe::Run(Run {
      action: "rotate",
      code,
      data,
      signers: self.signers(old.into_iter().filter_map(|k| define.clone().map(|c| (k, c))).collect()),
      sender: None,
      detail: name,
    })
  }

  /// The message data a file reads: the project's keysets by role, a
  /// dependency's declared data (its namespace and keyset names as bound),
  /// and whether this is an upgrade (`upgrade_key` written last so package
  /// defaults cannot clobber `true` during an upgrade).
  fn file_data(&self, file: &FileStep, upgrade: bool) -> PactValue {
    let mut fields: Vec<(&str, PactValue)> = Vec::new();
    for (role, ks) in &self.plan.keysets {
      fields.push((role.as_str(), keyset_value(ks)));
    }
    let ns = self.targets.get(&file.home).cloned().unwrap_or_default();
    for (key, source) in &file.data {
      let value = match source {
        DataSource::Namespace => string(&ns),
        DataSource::Keyset(k) => string(&format!("{ns}.{k}")),
        DataSource::Value(j) => PactValue::from_json(j).unwrap_or(PactValue::Unit),
      };
      fields.push((key.as_str(), value));
    }
    fields.push((self.plan.upgrade_key.as_str(), PactValue::Bool(upgrade)));
    object(fields)
  }

  /// The message data a transaction step reads: for a dependency step, its
  /// package's defaults resolved against the bound namespace with the step's
  /// own data merged on top; for a project step, its own data unchanged.
  fn tx_data(&self, tx: &crate::plan::TxStep) -> PactValue {
    if tx.package.is_none() {
      return tx.data.clone();
    }
    let mut fields: Vec<(&str, PactValue)> = vec![(self.plan.upgrade_key.as_str(), PactValue::Bool(false))];
    for (role, ks) in &self.plan.keysets {
      fields.push((role.as_str(), keyset_value(ks)));
    }
    let ns = self.targets.get(&tx.home).cloned().unwrap_or_default();
    for (key, source) in &tx.base_data {
      let value = match source {
        DataSource::Namespace => string(&ns),
        DataSource::Keyset(k) => string(&format!("{ns}.{k}")),
        DataSource::Value(j) => PactValue::from_json(j).unwrap_or(PactValue::Unit),
      };
      fields.push((key.as_str(), value));
    }
    let base = Object::from_fields(fields.into_iter().map(|(k, v)| (Field(Text::from(k)), v)));
    match &tx.data {
      PactValue::Object(overlay) => PactValue::Object(Arc::new(overlay.merge_left_biased(&base))),
      other => other.clone(),
    }
  }

  fn probe_file(&mut self, chain: ChainId, file: &FileStep, answers: &[CommandResult]) -> Probe {
    let n = file.forms.len();
    if let Some(form) = file.forms.get(answers.len()) {
      return Probe::Ask(format!("(describe-module {})", literal(&form.name)), object(Vec::new()));
    }
    let present = match interfaces(file, &answers[..n]) {
      Ok(Some(skip)) => return Probe::Skip(skip),
      Ok(None) => match answers[..n].iter().map(described).collect::<Result<Vec<_>, _>>() {
        Ok(p) => p,
        Err(e) => return Probe::Refuse(e),
      },
      Err(e) => return Probe::Refuse(e),
    };
    let signers = self.file_signers(chain, file);
    if present.iter().all(Option::is_none) {
      let mut code = file.text.clone();
      for extra in &file.on_install {
        code.push('\n');
        code.push_str(extra);
      }
      let names: Vec<&str> = file.forms.iter().map(|m| m.name.as_str()).collect();
      return Probe::Run(Run {
        action: "install",
        code,
        data: self.file_data(file, false),
        signers,
        sender: None,
        detail: names.join(", "),
      });
    }
    let Some(probed) = answers.get(n) else {
      let describes: Vec<String> = file
        .forms
        .iter()
        .map(|m| format!("(describe-module {})", literal(&m.name)))
        .collect();
      return Probe::Ask(
        format!("{}\n[{}]", file.text, describes.join(" ")),
        self.file_data(file, true),
      );
    };
    if let Some(message) = failure(probed) {
      return Probe::Refuse(message.to_owned());
    }
    let new_hashes: Vec<String> = match success(probed) {
      Some(PactValue::List(items)) => items
        .iter()
        .map(|v| field(v, "hash").and_then(text).unwrap_or_default().to_owned())
        .collect(),
      _ => return Probe::Refuse("the probe gave no module hashes".to_owned()),
    };
    let mut changes = Vec::new();
    for ((form, before), after) in file.forms.iter().zip(&present).zip(&new_hashes) {
      match before {
        Some(ModuleDescription { hash, .. }) if hash == after => {},
        Some(ModuleDescription { hash, .. }) => changes.push(format!("{}: {hash} -> {after}", form.name)),
        None => changes.push(format!("{}: new, {after}", form.name)),
      }
    }
    if changes.is_empty() {
      return Probe::Skip("every module has the hash it would get".to_owned());
    }
    let mut code = file.text.clone();
    for extra in &file.on_upgrade {
      code.push('\n');
      code.push_str(extra);
    }
    Probe::Run(Run {
      action: "upgrade",
      code,
      data: self.file_data(file, true),
      signers,
      sender: None,
      detail: changes.join("; "),
    })
  }

  fn probe_transaction(
    &self,
    step: &Step,
    chain: ChainId,
    tx: &crate::plan::TxStep,
    answers: &[CommandResult],
  ) -> Probe {
    if tx.when == When::Once {
      match self.journal.succeeded(&step.name, chain) {
        Some(d) if d == step.digest => return Probe::Skip("ran in an earlier deploy".to_owned()),
        Some(_) if !self.plan.options.rerun.contains(&step.name) => {
          return Probe::Refuse(format!(
            "ran with other code or data; pass --rerun {} to run it again",
            step.name
          ));
        },
        _ => {},
      }
    }
    let data = self.tx_data(tx);
    if let Some(check) = &tx.check {
      let Some(checked) = answers.first() else {
        return Probe::Ask(check.clone(), data);
      };
      if matches!(success(checked), Some(PactValue::Bool(true))) {
        return Probe::Skip("its check holds".to_owned());
      }
    }
    let mut extra = Vec::new();
    if tx.package.is_some()
      && let Some(ns) = self.targets.get(&tx.home)
    {
      for key in self.namespace_signers(chain, ns) {
        extra.extend(cap("pact.NAMESPACE", vec![string(ns)]).map(|c| (key, c)));
      }
    }
    Probe::Run(Run {
      action: "run",
      code: tx.code.clone(),
      data,
      signers: {
        let mut s = self.signers(extra);
        for (key, caps) in &tx.signers {
          match s.iter_mut().find(|(k, _)| k == key) {
            Some((_, have)) if caps.is_empty() => have.clear(),
            Some((_, have)) if !have.is_empty() => have.extend(caps.iter().cloned()),
            Some(_) => {},
            None => s.push((key.clone(), caps.clone())),
          }
        }
        s
      },
      sender: None,
      detail: step.name.clone(),
    })
  }
}

fn probe_fund(account: &str, public: &str, answers: &[CommandResult]) -> Probe {
  let Some(found) = answers.first() else {
    return Probe::Ask(format!("(coin.details {})", literal(account)), object(Vec::new()));
  };
  if success(found).is_some() {
    return Probe::Skip(format!("{account} exists"));
  }
  if !failure(found).is_some_and(|m| m.starts_with("No value found in table")) {
    return Probe::Refuse(failure(found).unwrap_or_default().to_owned());
  }
  let Some(admin) = crate::keys::DevAccount::genesis("sender00") else {
    return Probe::Refuse("no development administrator".to_owned());
  };
  let guard = KeySet {
    keys: [Text::from(public)].into(),
    predicate: KeySetPredicate::KeysAll,
  };
  let amount = pactbox_num::Decimal::parse(DEV_FUNDING).map(PactValue::Decimal);
  let caps: Vec<SigCapability> = [
    cap("coin.GAS", Vec::new()),
    amount.and_then(|a| cap("coin.TRANSFER", vec![string(&admin.account), string(account), a])),
  ]
  .into_iter()
  .flatten()
  .collect();
  Probe::Run(Run {
    action: "fund",
    code: format!(
      "(coin.transfer-create {} {} (read-keyset \"ks\") {DEV_FUNDING})",
      literal(&admin.account),
      literal(account)
    ),
    data: object(vec![("ks", keyset_value(&guard))]),
    signers: vec![(admin.public, caps)],
    sender: Some(admin.account),
    detail: format!("{account} with {DEV_FUNDING}"),
  })
}

/// A file holding an interface already on chain cannot be sent: Pact
/// cannot upgrade an interface. `Ok(Some(_))` when every form is on chain
/// with the file's text, `Ok(None)` when no interface is on chain.
fn interfaces(file: &FileStep, answers: &[CommandResult]) -> Result<Option<String>, String> {
  let described: Vec<Option<ModuleDescription>> = answers.iter().map(described).collect::<Result<_, _>>()?;
  let deployed_interface = file
    .forms
    .iter()
    .zip(&described)
    .find(|(m, d)| m.interface && d.is_some());
  let Some((interface, _)) = deployed_interface else {
    return Ok(None);
  };
  let mut changed = Vec::new();
  for (form, d) in file.forms.iter().zip(&described) {
    match d {
      Some(ModuleDescription { code, .. }) if *code == form.code => {},
      _ => changed.push(form),
    }
  }
  match changed.first() {
    None => Ok(Some("unchanged, and interfaces cannot be upgraded".to_owned())),
    Some(form) if form.interface => Err(format!(
      "interface {} changed, and Pact cannot upgrade an interface: give the new one another name",
      form.name
    )),
    Some(form) => Err(format!(
      "{} changed, but interface {} in the same file is deployed and cannot be sent again: move {} to a file of its own",
      form.name, interface.name, form.name
    )),
  }
}

/// Inspects `@model` annotations and extended Pact syntax forms in `source`
/// and returns a refusal reason if any module declares non-Kadena/ZK targets
/// (excluding `"kadena"`), ZK-only directives such as `(zk)`, `(zk-system ...)`,
/// `(private-table ...)`, `(nullifier-table ...)`, or `(witness ...)`, or
/// opt-in extended forms (`defcircuit`, `defledger`, `definit`, `defenum`,
/// parameterized types, witness parameter groups, or punned object fields).
fn non_kadena_model_reason(source: &str) -> Option<String> {
  let parsed = parse_with(source, Entry::Program, ParseOptions::extended());
  if let Some(form) = parsed.extended_form(source) {
    return Some(format!("uses opt-in extended Pact form `{form}`"));
  }
  let kadena = TargetId::kadena();
  for models in program_models(source, ParseOptions::default()) {
    let meta = declared_meta(&models);
    if meta.has_zk_annotations() {
      return Some("declares ZK `@model` directives".to_owned());
    }
    if !meta.supports_target(&kadena) {
      let targets: Vec<&str> = meta.targets.iter().map(TargetId::as_str).collect();
      return Some(format!(
        "declares non-Kadena `@model` target(s) [{}]",
        targets.join(", ")
      ));
    }
  }
  None
}

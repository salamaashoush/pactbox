//! A REPL session, checker, in-process Chainweb network, deploy engine,
//! and TypeScript code generator over an in-memory workspace of files.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

use kda_chainweb_sync::PollSchedule;
use kda_pact_accounts::{Answer, Context, Flow, FundSource, Need, Outcome, Step, fund};
use kda_pact_api::{
  ApiRequest, Command, CommandResult, LocalOptions, ModuleDescription, PactResult, Payload, SigData, Signer, UserSig,
};
use kda_pact_codegen::project::{ProjectError, generate};
use kda_pact_crypto::PactHash;
use kda_pact_ir::{Governance, ModuleData, Span};
use kda_pact_network::genesis::ACCOUNTS;
use kda_pact_network::{
  ChainGraph, ChainId, ChainwebVersion, Fork, ForkHeight, Leases, LocalResult, Mining, Network, NetworkConfig, prelude,
};
use kda_pact_num::{Decimal, NumLiteral, parse_num_literal};
use kda_pact_project::{
  Chains, CodegenRuntime, DevAccount, Engine, Halt, Journal, Key, KeyRing, LocalNetwork, NetworkKind, Next, Plan,
  PlanInput, PlanOptions, ProjectFiles, Record, Request, Response, Run, SignItem, SignOutcome, SignerSource,
  TargetModules, chain_modules, deploy_in_process, dev_accounts, plan_in_process,
};
use kda_pact_repl::check::{self, DiagnosticKind, Severity};
use kda_pact_repl::files::{Files, Memory};
use kda_pact_repl::select::{TestSelector, select};
use kda_pact_repl::{Capture, Channel, Repl, ReplConfig, ReplError, TestOutcome};
use kda_pact_typecheck::{Callable, CapabilityMeta, Member, MemberKind, Typed};
use kda_pact_value::json::Json;
use kda_pact_value::{ModuleName, NamespaceName, PactValue, PrimType, TableName, Time, Type};
use serde_json::{Value, json};

use crate::js::{BindingError, Js, Result};
use crate::runtime::{command_js, estimating_command, read_command};
use crate::toolchain::json as js_json;
use crate::toolchain::marmalade;
use crate::toolchain::serve;
use crate::toolchain::test_networks::{self, TestBase};

pub(crate) fn span_json(span: &Span) -> Value {
  json!({
    "source": span.source.as_str(),
    "start": { "line": span.start.line, "col": span.start.col },
    "end": { "line": span.end.line, "col": span.end.col },
  })
}

fn chain_id(value: &Js, path: &str) -> Result<u32> {
  let raw = value
    .whole(path)?
    .ok_or_else(|| BindingError::value(format!("{path}: expected a chain number")))?;
  u32::try_from(raw).map_err(|_| BindingError::value(format!("{path}: chain id out of range")))
}

fn count_usize(value: &Js, path: &str) -> Result<usize> {
  let raw = value
    .whole(path)?
    .ok_or_else(|| BindingError::value(format!("{path}: expected a whole number")))?;
  usize::try_from(raw).map_err(|_| BindingError::value(format!("{path}: value out of range")))
}

fn optional_str<'a>(value: &'a Js, path: &str) -> Result<&'a str> {
  if value.is_nullish() { "" } else { value.text(path)? }.pipe_ok()
}

trait PipeOk: Sized {
  fn pipe_ok(self) -> Result<Self> {
    Ok(self)
  }
}

impl<T> PipeOk for T {}

/// A REPL session over a set of files held in memory, together with an
/// in-process Chainweb network and deploy engine. A script run replaces
/// the session's database as `pact FILE` does; evaluated forms then run
/// against what the script left, as at the prompt.
pub struct Playground {
  files: Memory,
  repl: Repl,
  capture: Capture,
  /// Lines of `capture` already returned.
  seen: usize,
  /// The in-process network deploys go to, with its journal.
  devnet: Option<Devnet>,
  /// A local deploy waiting for a wallet's signatures.
  deploying: Option<Deploying>,
  /// A remote deploy driven sans-I/O by browser fetch and wallets.
  remote_deploying: Option<RemoteDeploying>,
  /// Signer name to public key (as a keyset holds it) mappings supplied by
  /// connected browser wallets.
  signer_keys: BTreeMap<String, String>,
  /// The in-process network has Chainweb's post-quantum fork from genesis,
  /// as `--post-quantum` gives a local network, whatever `pact.toml` says.
  post_quantum: bool,
  /// The networks leased to the preview's tests, apart from `devnet`.
  tests: Option<Leases<TestBase, Fork>>,
}

impl Default for Playground {
  fn default() -> Self {
    let files = Memory::default();
    let capture = Capture::default();
    let repl = Repl::new(config(&files), capture.clone());
    Self {
      files,
      repl,
      capture,
      seen: 0,
      devnet: None,
      deploying: None,
      remote_deploying: None,
      signer_keys: BTreeMap::new(),
      post_quantum: false,
      tests: None,
    }
  }
}

/// Analyzes a remote module's source code (and optional fetched dependency
/// sources `{ [moduleName]: code }`) without needing the local devnet.
///
/// # Errors
///
/// Invalid arguments or unparseable module source.
pub fn surface_from_source(name: &Js, hash: &Js, code: &Js, deps: &Js) -> Result<Js> {
  let name = name.text("name")?;
  let hash = hash.text("hash")?;
  let code = code.text("code")?;
  let host = target_modules_with_deps(deps).map_err(BindingError::toolchain)?;
  surface(name, hash, code, &host).map_err(BindingError::toolchain)
}

/// Builds a typed call against a remote module's source code for `network_id`,
/// returning `{ code, call, data, command }`, the command unsigned, without
/// touching the local devnet.
///
/// # Errors
///
/// Invalid request, missing function, or argument type mismatch.
pub fn build_remote_call(request: &Js, code: &Js, network_id: &Js, now_ms: &Js, deps: &Js) -> Result<Js> {
  let req: Value = match request {
    Js::String(text) => serde_json::from_str(text).map_err(|e| BindingError::value(e.to_string()))?,
    Js::Object(_) => js_json::to_value(request),
    _ => return Err(BindingError::value("request: expected an object")),
  };
  let module_code = code.text("code")?;
  let network_id = network_id.text("networkId")?;
  let now = time_from_ms(now_ms, "nowMs")?;
  let host = target_modules_with_deps(deps).map_err(BindingError::toolchain)?;
  build_remote_call_with(&req, module_code, network_id, now, &host).map_err(BindingError::toolchain)
}

/// A command result's JSON (a runtime result's `json`) as the inspector
/// shows it.
///
/// # Errors
///
/// Malformed `CommandResult` JSON.
pub fn shown_result(result_json: &Js) -> Result<Js> {
  let text = result_json.text("resultJson")?;
  let result = CommandResult::from_json(text).map_err(|e| BindingError::toolchain(e.to_string()))?;
  Ok(js_json::from_value(&shown(&result)))
}

/// `signed`, what a wallet returned for `command`, once it is that
/// command and every signer's signature verifies.
///
/// # Errors
///
/// Another command, a signature that does not verify, or a signer
/// without one.
pub fn verify_signed(command: &Js, signed: &Js) -> Result<Js> {
  Ok(command_js(&verified(command, signed)?))
}

impl Playground {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  /// Turns Chainweb's post-quantum fork (SLH-DSA keys and signatures, `q:`
  /// accounts) on or off for the in-process network from its genesis. A
  /// change starts the network and its test leases afresh.
  ///
  /// # Errors
  ///
  /// A non-boolean `on`.
  pub fn set_post_quantum(&mut self, on: &Js) -> Result<Js> {
    let on = on.boolean("on")?;
    if on != self.post_quantum {
      self.post_quantum = on;
      self.devnet = None;
      self.deploying = None;
      self.tests = None;
    }
    Ok(Js::Undefined)
  }

  /// Whether the in-process network has the post-quantum fork, by
  /// [`Self::set_post_quantum`] or the files' `pact.toml`.
  #[must_use]
  pub fn post_quantum(&mut self) -> Js {
    Js::Bool(self.devnet.as_ref().map_or(self.post_quantum, |d| d.post_quantum))
  }

  /// Adds or replaces the file at `path`, which `load` and the check read.
  ///
  /// # Errors
  ///
  /// Non-string `path` or `text`.
  pub fn set_file(&mut self, path: &Js, text: &Js) -> Result<Js> {
    self.files.insert(path.text("path")?, text.text("text")?);
    Ok(Js::Undefined)
  }

  /// Removes the file at `path`.
  ///
  /// # Errors
  ///
  /// Non-string `path`.
  pub fn remove_file(&mut self, path: &Js) -> Result<Js> {
    self.files.remove(path.text("path")?);
    Ok(Js::Undefined)
  }

  /// The paths of the files held in memory.
  #[must_use]
  pub fn files(&mut self) -> Js {
    Js::Array(self.files.paths().into_iter().map(Js::String).collect())
  }

  /// Deploys the files' project (their `pact.toml`) to an in-process
  /// network of its local network's chains, kept between calls as `pact
  /// dev` keeps its network, with the engine `pact deploy` runs. `network`
  /// names one of the manifest's local networks; `""` or omitted is the
  /// first. Signs with the network's development keys, as `pact dev`
  /// deploys; a deploy signed by a wallet is [`deploy_begin`](Self::deploy_begin).
  ///
  /// # Errors
  ///
  /// Invalid manifest, missing network, or plan error.
  pub fn deploy(&mut self, network: &Js) -> Result<Js> {
    let network = optional_str(network, "network")?;
    let files = self.contents();
    let report = deploy(&mut self.devnet, &files, network, self.post_quantum).map_err(BindingError::toolchain)?;
    parse_json_result(&report)
  }

  /// Starts a deploy that a wallet signs, and runs it to its first
  /// signature or its end.
  ///
  /// # Errors
  ///
  /// Invalid manifest, missing network, or plan error.
  pub fn deploy_begin(&mut self, network: &Js) -> Result<Js> {
    let network = optional_str(network, "network")?;
    let files = self.contents();
    let (devnet, project, name, keys) =
      prepare(&mut self.devnet, &files, network, self.post_quantum).map_err(BindingError::toolchain)?;
    let plan = build_plan(&project, &name, &keys, None).map_err(BindingError::toolchain)?;
    self.deploying = Some(Deploying {
      run: Run::new(&devnet.network, plan, devnet.journal.clone(), false),
      asked: None,
    });
    self.deploy_step().map_err(BindingError::toolchain)
  }

  /// A wallet's answer to the deploy's last `sign`: `{ ok: true, commands }`,
  /// each signature verified against the command and key asked for before
  /// the step goes on, or `{ ok: false, error }`, which fails the step with
  /// the wallet's reason.
  ///
  /// # Errors
  ///
  /// No deploy waiting for signatures.
  pub fn deploy_answer(&mut self, answer: &Js) -> Result<Js> {
    let deploying = self
      .deploying
      .as_mut()
      .ok_or_else(|| BindingError::toolchain("no deploy is waiting for signatures"))?;
    let asked = deploying
      .asked
      .take()
      .ok_or_else(|| BindingError::toolchain("the deploy asked for no signatures"))?;
    deploying.run.answer(signatures(&asked, answer));
    self.deploy_step().map_err(BindingError::toolchain)
  }

  /// What a deploy of the files' project needs settled first: the
  /// manifest's networks and each network's signers.
  ///
  /// # Errors
  ///
  /// Missing or invalid `pact.toml`.
  pub fn deploy_setup(&mut self) -> Result<Js> {
    deploy_setup(&self.contents(), &self.signer_keys).map_err(BindingError::toolchain)
  }

  /// Registers browser wallet public keys (`signerName -> publicKey`) used to
  /// plan and sign remote deploys whose `pact.toml` signers come from a
  /// keystore, env var, or external signer.
  ///
  /// # Errors
  ///
  /// Non-object `keys` or non-string entries.
  pub fn set_signer_keys(&mut self, keys: &Js) -> Result<Js> {
    let entries = keys.strings("keys")?;
    self.signer_keys = entries.into_iter().collect();
    Ok(Js::Undefined)
  }

  /// Starts a remote deploy (or dry-run plan) over the files' project using
  /// the sans-I/O `Engine`. The browser drives the yielded `local`, `send`,
  /// `poll`, and `sign` requests and persists every emitted journal line to
  /// `IndexedDB` before sending.
  ///
  /// # Errors
  ///
  /// Invalid manifest, unknown/local network, malformed journal, or plan error.
  pub fn remote_deploy_begin(&mut self, request: &Js) -> Result<Js> {
    let network = request.get("network").text("network")?;
    let chains = request.get("chains");
    let journal_text = request.get("journal");
    let genesis = request.get("genesis");
    let dry_run = request.get("dryRun");
    let now_ms = request.get("nowMs");
    let served = served_chains(chains)?;
    let journal_text = if journal_text.is_nullish() {
      ""
    } else {
      journal_text.text("journal")?
    };
    let genesis = optional_str(genesis, "genesis")?;
    let dry_run = if dry_run.is_nullish() {
      false
    } else {
      dry_run.boolean("dryRun")?
    };
    let now = time_from_ms(now_ms, "nowMs")?;
    let files = self.contents();
    let project = ProjectFiles::from_memory(&files).map_err(|e| BindingError::toolchain(e.to_string()))?;
    let (name, net) = project
      .manifest
      .networks
      .iter()
      .find(|(n, _)| n.as_str() == network)
      .ok_or_else(|| BindingError::toolchain(format!("pact.toml has no network {network}")))?;
    let project_name = project.manifest.project.as_ref().map_or("", |p| p.name.as_str());
    let keys = remote_key_ring(project_name, net, &self.signer_keys).map_err(BindingError::toolchain)?;
    let plan = build_plan(&project, name, &keys, Some(served)).map_err(BindingError::toolchain)?;
    let journal = if journal_text.trim().is_empty() {
      Journal::default()
    } else {
      Journal::parse(journal_text).map_err(|e| BindingError::toolchain(e.to_string()))?
    };
    let mut initial_records = Vec::new();
    if journal.records.is_empty() && !dry_run {
      initial_records.push(
        Record::Network {
          network_id: plan.network_id.clone(),
          genesis: genesis.to_owned(),
        }
        .to_line(),
      );
    }
    let schedule = match net.kind {
      NetworkKind::Local(_) => PollSchedule::LOCAL,
      NetworkKind::Remote(_) => PollSchedule::PUBLIC,
    };
    self.remote_deploying = Some(RemoteDeploying {
      engine: Engine::new(plan, journal, dry_run, now),
      asked: None,
      schedule,
    });
    self
      .remote_deploy_step(now, initial_records)
      .map_err(BindingError::toolchain)
  }

  /// Feeds the browser driver's answer for the last remote deploy request back
  /// into the sans-I/O `Engine` and advances to the next request or report.
  ///
  /// # Errors
  ///
  /// No remote deploy in progress or malformed answer object.
  pub fn remote_deploy_answer(&mut self, answer: &Js, now_ms: &Js) -> Result<Js> {
    let now = time_from_ms(now_ms, "nowMs")?;
    let val = js_json::to_value(answer);
    let kind = val["kind"]
      .as_str()
      .ok_or_else(|| BindingError::value("answer.kind: expected a string"))?;
    let deploying = self
      .remote_deploying
      .as_mut()
      .ok_or_else(|| BindingError::toolchain("no remote deploy is in progress"))?;
    let response = match kind {
      "local" => {
        if val["ok"].as_bool().unwrap_or(false) {
          let text = val["result"]
            .as_str()
            .ok_or_else(|| BindingError::value("answer.result: expected a result's JSON"))?;
          let parsed = CommandResult::from_json(text).map_err(|e| BindingError::toolchain(e.to_string()))?;
          Response::Local(Ok(Box::new(parsed)))
        } else {
          let err = val["error"].as_str().unwrap_or("local request failed").to_owned();
          Response::Local(Err(err))
        }
      },
      "send" => {
        if val["ok"].as_bool().unwrap_or(false) {
          let keys: Vec<PactHash> = val["keys"]
            .as_array()
            .ok_or_else(|| BindingError::value("answer.keys: expected array"))?
            .iter()
            .map(|k| {
              let text = k.as_str().unwrap_or_default();
              PactHash::parse(text).ok_or_else(|| BindingError::value(format!("invalid request key {text:?}")))
            })
            .collect::<Result<_>>()?;
          Response::Sent(Ok(keys))
        } else {
          let err = val["error"].as_str().unwrap_or("send failed").to_owned();
          Response::Sent(Err(err))
        }
      },
      "poll" => {
        if val["ok"].as_bool().unwrap_or(false) {
          let results: Vec<CommandResult> = val["results"]
            .as_array()
            .ok_or_else(|| BindingError::value("answer.results: expected array"))?
            .iter()
            .map(|r| {
              let text = r
                .as_str()
                .ok_or_else(|| BindingError::value("answer.results: expected a result's JSON"))?;
              CommandResult::from_json(text).map_err(|e| BindingError::toolchain(e.to_string()))
            })
            .collect::<Result<_>>()?;
          Response::Polled(Ok(results))
        } else {
          let err = val["error"].as_str().unwrap_or("poll failed").to_owned();
          Response::Polled(Err(err))
        }
      },
      "sign" => {
        let asked = deploying
          .asked
          .take()
          .ok_or_else(|| BindingError::toolchain("the remote deploy asked for no signatures"))?;
        Response::Signed(
          signatures(&asked, answer)
            .into_iter()
            .map(|r| r.map_or_else(SignOutcome::Failed, SignOutcome::Signed))
            .collect(),
        )
      },
      other => return Err(BindingError::value(format!("answer.kind: unknown kind {other:?}"))),
    };
    deploying.engine.answer(response);
    self
      .remote_deploy_step(now, Vec::new())
      .map_err(BindingError::toolchain)
  }

  /// The in-process network's development accounts, as `pact dev` prints
  /// them, its chains, and the project whose local network it is.
  ///
  /// # Errors
  ///
  /// The in-process network could not start.
  pub fn dev_accounts(&mut self) -> Result<Js> {
    let accounts: Vec<Value> = self
      .dev_keys()
      .iter()
      .map(|a| {
        json!({
          "name": a.name,
          "account": a.account,
          "public": a.public,
          "secret": a.secret,
          "scheme": a.scheme.name(),
          "keysetKey": a.keyset_key(),
        })
      })
      .collect();
    let files = self.contents();
    let project = ProjectFiles::from_memory(&files)
      .ok()
      .filter(|p| local_network(p).is_ok())
      .and_then(|p| p.manifest.project.map(|c| c.name));
    let devnet = self.network().map_err(BindingError::toolchain)?;
    let chains: Vec<u32> = devnet.network.chains().iter().map(|c| c.id().0).collect();
    Ok(js_json::from_value(&json!({
      "accounts": accounts,
      "chains": chains,
      "project": project,
    })))
  }

  /// The dry run of the files' project: what each step would do on each
  /// chain of the in-process network, with nothing sent.
  ///
  /// # Errors
  ///
  /// Invalid manifest, missing network, or plan error.
  pub fn plan(&mut self, network: &Js) -> Result<Js> {
    let network = optional_str(network, "network")?;
    let files = self.contents();
    let report = plan(&mut self.devnet, &files, network, self.post_quantum).map_err(BindingError::toolchain)?;
    parse_json_result(&report)
  }

  /// Starts the in-process network over: a fresh genesis, nothing deployed.
  pub fn reset_network(&mut self) -> Js {
    self.devnet = None;
    self.deploying = None;
    self.remote_deploying = None;
    Js::Undefined
  }

  /// Exports the in-process network's post-prelude mined blocks and deploy
  /// journal as a compact JSON string so browser hosts can persist local chain
  /// state across reloads (e.g. in `IndexedDB`), or `null` when nothing has
  /// been mined beyond genesis + prelude yet.
  #[must_use]
  pub fn export_chain_state(&mut self) -> Js {
    let Some(devnet) = self.devnet.as_ref() else {
      return Js::Null;
    };
    let tip = devnet
      .network
      .chains()
      .iter()
      .map(|c| c.head().header.height())
      .max()
      .unwrap_or(devnet.base_height);
    let mut blocks = Vec::new();
    for height in devnet.base_height.saturating_add(1)..=tip {
      let mut chains = Vec::new();
      let mut round_time: Option<i64> = None;
      for chain in devnet.network.chains() {
        let Some(block) = chain.block(height) else {
          continue;
        };
        if block.transactions.transactions.is_empty() {
          continue;
        }
        let cmds: Vec<String> = block
          .transactions
          .transactions
          .iter()
          .filter_map(|raw| String::from_utf8(raw.clone()).ok())
          .collect();
        if cmds.is_empty() {
          continue;
        }
        let created = block.header.creation_time();
        round_time = Some(round_time.map_or(created, |prev| prev.max(created)));
        chains.push(json!({
          "chain": chain.id().0,
          "cmds": cmds,
        }));
      }
      if !chains.is_empty() {
        blocks.push(json!({
          "timeMicros": round_time.unwrap_or(0),
          "chains": chains,
        }));
      }
    }
    let journal: Vec<String> = devnet.journal.records.iter().map(Record::to_line).collect();
    if blocks.is_empty() && journal.is_empty() {
      return Js::Null;
    }
    let payload = json!({
      "version": 1,
      "graph": devnet.graph,
      "journal": journal.join("\n"),
      "blocks": blocks,
    });
    Js::String(payload.to_string())
  }

  /// Restores the in-process network from a JSON string produced by
  /// [`export_chain_state`](Self::export_chain_state), replaying every mined
  /// round deterministically on top of a fresh genesis + prelude.
  ///
  /// # Errors
  ///
  /// Malformed JSON, unknown chain graph, or a replayed command that fails
  /// mempool validation.
  pub fn import_chain_state(&mut self, state_json: &Js) -> Result<Js> {
    let text = state_json.text("stateJson")?;
    let parsed: Value = serde_json::from_str(text).map_err(|e| BindingError::toolchain(e.to_string()))?;
    let graph_name = parsed["graph"]
      .as_str()
      .ok_or_else(|| BindingError::toolchain("chain state is missing graph"))?;
    let graph = ChainGraph::parse(graph_name)
      .or_else(|| ChainGraph::by_name(graph_name))
      .ok_or_else(|| BindingError::toolchain(format!("unknown chain graph {graph_name:?}")))?;

    self.devnet = None;
    self.deploying = None;
    self.remote_deploying = None;
    let include_marmalade = self.needs_marmalade();
    let devnet =
      ensure(&mut self.devnet, &graph, self.post_quantum, include_marmalade).map_err(BindingError::toolchain)?;

    let mut restored_blocks: u64 = 0;
    let mut restored_transactions: u64 = 0;

    if let Some(rounds) = parsed["blocks"].as_array() {
      for round in rounds {
        let Some(chain_entries) = round["chains"].as_array() else {
          continue;
        };
        let mut decoded_chains: Vec<(ChainId, Vec<Command>)> = Vec::with_capacity(chain_entries.len());
        let mut max_creation_micros: Option<i64> = None;

        for entry in chain_entries {
          let Some(cid) = entry["chain"].as_u64().and_then(|c| u32::try_from(c).ok()) else {
            continue;
          };
          let Some(raw_cmds) = entry["cmds"].as_array() else {
            continue;
          };
          let mut cmds = Vec::with_capacity(raw_cmds.len());
          for raw in raw_cmds {
            let Some(cmd_text) = raw.as_str() else {
              continue;
            };
            let cmd = Command::from_json(cmd_text).map_err(|e| BindingError::toolchain(e.to_string()))?;
            if let Ok(payload) = Payload::from_client_json(&cmd.cmd)
              && let Some(secs) = payload.meta.creation_time.to_i64()
            {
              let micros = secs.saturating_mul(1_000_000);
              max_creation_micros = Some(max_creation_micros.map_or(micros, |prev| prev.max(micros)));
            }
            cmds.push(cmd);
          }
          if !cmds.is_empty() {
            decoded_chains.push((ChainId(cid), cmds));
          }
        }

        if decoded_chains.is_empty() {
          continue;
        }
        if let Some(target_micros) = max_creation_micros
          && target_micros > devnet.network.now()
        {
          devnet
            .network
            .set_time(target_micros.saturating_add(1_000_000))
            .map_err(|e| BindingError::toolchain(e.to_string()))?;
        }
        for (cid, cmds) in &decoded_chains {
          devnet
            .network
            .submit_batch(*cid, cmds)
            .map_err(|e| BindingError::toolchain(e.to_string()))?;
          restored_transactions = restored_transactions.saturating_add(u64::try_from(cmds.len()).unwrap_or(0));
        }
        devnet
          .network
          .mine()
          .map_err(|e| BindingError::toolchain(e.to_string()))?;
        restored_blocks = restored_blocks.saturating_add(1);
      }
    }

    if let Some(journal_text) = parsed["journal"].as_str()
      && !journal_text.trim().is_empty()
    {
      devnet.journal = Journal::parse(journal_text).map_err(|e| BindingError::toolchain(e.to_string()))?;
    }

    Ok(js_json::from_value(&json!({
      "graph": devnet.graph,
      "restoredBlocks": restored_blocks,
      "restoredTransactions": restored_transactions,
    })))
  }

  /// `/local` on the in-process network: `request` is a request as `pact
  /// -a` reads it, run with signatures unchecked, or as a preflight when
  /// `preflight`.
  ///
  /// # Errors
  ///
  /// Invalid request or metadata validation failure.
  pub fn local(&mut self, request: &Js, preflight: &Js) -> Result<Js> {
    let request = request.text("request")?;
    let preflight = if preflight.is_nullish() {
      false
    } else {
      preflight.boolean("preflight")?
    };
    let result = self.run_local(request, preflight).map_err(BindingError::toolchain)?;
    parse_json_result(&result.to_json())
  }

  /// Executes a raw Chainweb `/pact/api/v1/local` command JSON body on `chain`.
  ///
  /// # Errors
  ///
  /// Invalid JSON command or metadata validation failure.
  pub fn local_raw(&mut self, chain: &Js, body: &Js, preflight: &Js, skip_signatures: &Js) -> Result<Js> {
    let chain = chain_id(chain, "chain")?;
    let body = body.text("body")?;
    let preflight = !preflight.is_nullish() && preflight.boolean("preflight")?;
    let skip_signatures = skip_signatures.is_nullish() || skip_signatures.boolean("skipSignatures")?;
    let devnet = self.network().map_err(BindingError::toolchain)?;
    let result =
      serve::local(&mut devnet.network, chain, body, preflight, skip_signatures).map_err(BindingError::toolchain)?;
    parse_json_result(&result)
  }

  /// Submits a raw Chainweb `/pact/api/v1/send` `{ "cmds": [...] }` JSON body on
  /// `chain`, mines a block immediately, and returns `{ "requestKeys": [...] }`.
  ///
  /// # Errors
  ///
  /// Invalid batch JSON, signature failure, or network error.
  pub fn send_raw(&mut self, chain: &Js, body: &Js) -> Result<Js> {
    let chain = chain_id(chain, "chain")?;
    let body = body.text("body")?;
    let devnet = self.network().map_err(BindingError::toolchain)?;
    let keys = serve::send(&mut devnet.network, chain, body).map_err(BindingError::toolchain)?;
    Ok(js_json::from_value(&json!({ "requestKeys": keys })))
  }

  /// Generates a Chainweb `/pact/spv` proof for `{ "requestKey", "targetChainId" }`
  /// on `chain`, mining cross-chain rounds on demand.
  ///
  /// # Errors
  ///
  /// Invalid JSON body, invalid request key or target chain, or proof failure.
  pub fn spv_raw(&mut self, chain: &Js, body: &Js) -> Result<Js> {
    let chain = chain_id(chain, "chain")?;
    let body = body.text("body")?;
    let devnet = self.network().map_err(BindingError::toolchain)?;
    let proof = serve::spv(&mut devnet.network, chain, body).map_err(BindingError::toolchain)?;
    Ok(Js::String(proof))
  }

  /// Parsed `pact.toml` metadata for the current workspace, or `null` when
  /// no valid `pact.toml` is present.
  #[must_use]
  pub fn project_meta(&mut self) -> Js {
    let files = self.contents();
    let Ok(project) = ProjectFiles::from_memory(&files) else {
      return Js::Null;
    };
    let manifest = &project.manifest;
    let name = manifest.project.as_ref().map(|p| p.name.clone());
    let namespace = manifest.project.as_ref().map(|p| p.namespace.clone());
    let codegen_out = manifest.codegen.out.clone();
    let codegen_runtime = match manifest.codegen.runtime {
      CodegenRuntime::Wasm => "wasm",
      CodegenRuntime::Node => "node",
    };
    let chains: Vec<u64> = local_network(&project)
      .ok()
      .map(|(_, _, local)| local.chains.chains().map(|c| u64::from(c.0)).collect())
      .unwrap_or_default();
    Js::object([
      ("name", Js::optional_string(name)),
      ("namespace", Js::optional_string(namespace)),
      ("codegenOut", Js::String(codegen_out)),
      ("codegenRuntime", Js::String(codegen_runtime.to_owned())),
      ("chains", Js::Array(chains.into_iter().map(Js::count).collect())),
      ("hasDependencies", Js::Bool(!manifest.dependencies.is_empty())),
    ])
  }

  /// Sends a command a wallet signed: `command` is what a `build` call
  /// made, `signed` the wallet's answer to it. The answer must be that
  /// command with every signature verified before it goes to `/send`; a
  /// block is mined and its result polled.
  ///
  /// # Errors
  ///
  /// Another command, a signature that does not verify, a signer without
  /// one, or execution failure.
  pub fn submit(&mut self, command: &Js, signed: &Js) -> Result<Js> {
    let signed = verified(command, signed)?.command().map_err(BindingError::toolchain)?;
    let result = self.submit_signed(&signed).map_err(BindingError::toolchain)?;
    let result_json: Value = serde_json::from_str(&result.to_json()).unwrap_or(Value::Null);
    Ok(js_json::from_value(
      &json!({ "result": result_json, "shown": shown(&result) }),
    ))
  }

  /// A call of a module's function on the in-process network, built from
  /// the function's declared or inferred types.
  ///
  /// # Errors
  ///
  /// Invalid request, missing module/function, or an argument that does
  /// not read as its parameter's type.
  pub fn call(&mut self, request: &Js) -> Result<Js> {
    let req: Value = match request {
      Js::String(text) => serde_json::from_str(text).map_err(|e| BindingError::value(e.to_string()))?,
      Js::Object(_) => js_json::to_value(request),
      _ => return Err(BindingError::value("request: expected an object")),
    };
    self.call_with(&req).map_err(BindingError::toolchain)
  }

  /// Funds `account` on `chain` with `amount` from testnet06's coin faucet,
  /// which the in-process network has at the same name and principal.
  ///
  /// # Errors
  ///
  /// Invalid amount, key, or faucet refusal.
  pub fn fund(&mut self, chain: &Js, account: &Js, public: &Js, amount: &Js) -> Result<Js> {
    let chain = chain_id(chain, "chain")?;
    let account = account.text("account")?;
    let public = public.text("public")?;
    let amount = amount.text("amount")?;
    let result = self
      .fund_with(ChainId(chain), account, public, amount)
      .map_err(BindingError::toolchain)?;
    let result_json: Value = serde_json::from_str(&result.to_json()).unwrap_or(Value::Null);
    Ok(js_json::from_value(
      &json!({ "result": result_json, "shown": shown(&result) }),
    ))
  }

  /// The results of earlier sends with these request keys on `chain`, as
  /// `/poll` answers.
  ///
  /// # Errors
  ///
  /// Invalid arguments or network failure.
  pub fn poll(&mut self, chain: &Js, keys: &Js) -> Result<Js> {
    let chain = chain_id(chain, "chain")?;
    let wanted: Vec<String> = match keys {
      Js::String(text) => serde_json::from_str(text).unwrap_or_default(),
      Js::Array(items) => items
        .iter()
        .enumerate()
        .map(|(i, v)| v.text(&format!("keys.{i}")).map(str::to_owned))
        .collect::<Result<_>>()?,
      v if v.is_nullish() => Vec::new(),
      _ => return Err(BindingError::value("keys: expected an array of request keys")),
    };
    let devnet = self.network().map_err(BindingError::toolchain)?;
    Ok(js_json::from_value(&Value::Object(serve::poll(
      &devnet.network,
      chain,
      &wanted,
    ))))
  }

  /// Leases `worker` a network of its own for the preview's tests: a fork
  /// of the files' project deployed on a fresh network of its local
  /// network, made again when the manifest or a contract changed, and reset
  /// to the deployed state on every later lease, its clock then caught up
  /// to the wall clock `now_ms`. The lease as the test host's `/lease`
  /// answers it, without its URL, which the preview gives.
  ///
  /// # Errors
  ///
  /// No local network, or the project not deploying.
  pub fn test_lease(&mut self, worker: &Js, now_ms: &Js) -> Result<Js> {
    let worker = worker.text("worker")?.to_owned();
    let now = time_from_ms(now_ms, "nowMs")?.posix_micros();
    let files = self.contents();
    if self
      .tests
      .as_ref()
      .is_none_or(|leases| !leases.base().deployed_from(&test_networks::sources(&files)))
    {
      let base = test_networks::base(&files, now, self.post_quantum).map_err(BindingError::toolchain)?;
      match &mut self.tests {
        Some(leases) => leases.rebase(base),
        None => self.tests = Some(Leases::new(base)),
      }
    }
    let leases = self
      .tests
      .as_mut()
      .ok_or_else(|| BindingError::toolchain("no test networks"))?;
    let mut info = leases.base().info.clone();
    let lease = leases
      .lease(&worker, |base, _| base.fork())
      .map_err(|e| BindingError::toolchain(e.to_string()))?;
    info["baseSnapshot"] = json!(lease.network.start.0);
    info["generation"] = json!(lease.generation);
    serve::catch_up(&mut lease.network.network, now).map_err(|e| BindingError::toolchain(e.to_string()))?;
    Ok(js_json::from_value(&info))
  }

  /// A request a test makes to `worker`'s network: Chainweb's Pact API,
  /// `/make-blocks` and the development routes, as `{ status, body }`, at
  /// the wall clock `now_ms`.
  ///
  /// # Errors
  ///
  /// The worker holds no lease.
  pub fn test_request(&mut self, worker: &Js, method: &Js, path: &Js, body: &Js, now_ms: &Js) -> Result<Js> {
    let worker = worker.text("worker")?;
    let now = time_from_ms(now_ms, "nowMs")?.posix_micros();
    let fork = self
      .tests
      .as_mut()
      .and_then(|leases| leases.get_mut(worker))
      .ok_or_else(|| BindingError::toolchain(format!("test worker {worker} holds no lease")))?;
    let answer = serve::route(
      &mut fork.network,
      method.text("method")?,
      path.text("path")?,
      if body.is_nullish() { "" } else { body.text("body")? },
      now,
    );
    Ok(js_json::from_value(
      &json!({ "status": answer.status, "body": answer.body }),
    ))
  }

  /// The modules and interfaces on `chain`, as `(list-modules)` names them.
  ///
  /// # Errors
  ///
  /// Unknown chain or read failure.
  pub fn modules(&mut self, chain: &Js) -> Result<Js> {
    let chain = chain_id(chain, "chain")?;
    let result = self.read(chain, "(list-modules)").map_err(BindingError::toolchain)?;
    match &result {
      PactResult::Success(PactValue::List(names)) => Ok(Js::object([(
        "modules",
        Js::Array(
          names
            .iter()
            .filter_map(|n| match n {
              PactValue::String(s) => Some(Js::String(s.to_string())),
              _ => None,
            })
            .collect(),
        ),
      )])),
      PactResult::Success(v) => Err(BindingError::toolchain(format!(
        "list-modules gave {}",
        v.render_show()
      ))),
      PactResult::Failure(e) => Err(BindingError::toolchain(e.message.clone())),
    }
  }

  /// `(describe-module NAME)` on `chain`: `name`, `hash` and `code`, or
  /// `null` where the chain has no such module.
  ///
  /// # Errors
  ///
  /// Unknown chain or read failure.
  pub fn describe(&mut self, chain: &Js, name: &Js) -> Result<Js> {
    let chain = chain_id(chain, "chain")?;
    let name = name.text("name")?;
    match self.describe_on(chain, name).map_err(BindingError::toolchain)? {
      Some(d) => Ok(Js::object([
        ("name", Js::String(name.to_owned())),
        ("hash", Js::String(d.hash)),
        ("code", Js::String(d.code)),
      ])),
      None => Ok(Js::Null),
    }
  }

  /// What the module `name` on `chain` offers: its outline, inferred types,
  /// hash, governance, interfaces, and imports.
  ///
  /// # Errors
  ///
  /// Unknown chain or absent module.
  pub fn surface(&mut self, chain: &Js, name: &Js) -> Result<Js> {
    let chain = chain_id(chain, "chain")?;
    let name = name.text("name")?;
    let described = self
      .describe_on(chain, name)
      .map_err(BindingError::toolchain)?
      .ok_or_else(|| BindingError::toolchain(format!("chain {chain} has no module {name}")))?;
    let devnet = self.network().map_err(BindingError::toolchain)?;
    let host = chain_modules(
      &mut devnet.network,
      ChainId(chain),
      TargetModules::development(&prelude()).map_err(BindingError::toolchain)?,
    )
    .map_err(BindingError::toolchain)?;
    surface(name, &described.hash, &described.code, &host).map_err(BindingError::toolchain)
  }

  /// The rows of `module`'s table `table` on `chain`, read from the chain's
  /// own database, a page of `limit` keys from `offset`.
  ///
  /// # Errors
  ///
  /// Unknown chain or database error.
  pub fn rows(&mut self, chain: &Js, module: &Js, table: &Js, offset: &Js, limit: &Js) -> Result<Js> {
    let chain = chain_id(chain, "chain")?;
    let module = module.text("module")?;
    let table = table.text("table")?;
    let offset = count_usize(offset, "offset")?;
    let limit = count_usize(limit, "limit")?;
    let devnet = self.network().map_err(BindingError::toolchain)?;
    let cid = ChainId(chain);
    let chain = devnet
      .network
      .chain_mut(cid)
      .ok_or_else(|| BindingError::toolchain(format!("the network has no chain {}", cid.0)))?;
    let db = chain.state_mut().db();
    let name = TableName {
      name: table.into(),
      module: module_name(module),
    };
    let keys = db.keys(&name).map_err(|e| BindingError::toolchain(format!("{e:?}")))?;
    let mut rows = Vec::new();
    for key in keys.iter().skip(offset).take(limit) {
      let Some(row) = db
        .read_row(&name, key)
        .map_err(|e| BindingError::toolchain(format!("{e:?}")))?
      else {
        continue;
      };
      let fields: serde_json::Map<String, Value> = row
        .iter()
        .map(|(field, value)| (field.0.to_string(), Value::from(value.render_show())))
        .collect();
      rows.push(json!({ "key": key.to_string(), "fields": fields }));
    }
    Ok(js_json::from_value(&json!({ "total": keys.len(), "rows": rows })))
  }

  /// Starts a fresh REPL session; the files stay.
  pub fn reset(&mut self) -> Js {
    self.capture = Capture::default();
    self.seen = 0;
    self.repl = Repl::new(config(&self.files), self.capture.clone());
    Js::Undefined
  }

  /// Runs the script at `path` from an empty database, as `pact FILE`.
  ///
  /// # Errors
  ///
  /// Non-string `path`.
  pub fn run_script(&mut self, path: &Js) -> Result<Js> {
    let path = path.text("path")?;
    let before = self.repl.results().len();
    let result = self.repl.run_file(path);
    Ok(self.finish(&result, before))
  }

  /// Runs the script at `path` through the transaction or expectation around
  /// the zero-based `line`, the forms before it as setup.
  ///
  /// # Errors
  ///
  /// Non-string `path` or non-integer `line`.
  pub fn run_unit(&mut self, path: &Js, line: &Js) -> Result<Js> {
    let path = path.text("path")?;
    let line_raw = line
      .whole("line")?
      .ok_or_else(|| BindingError::value("line: expected a line number"))?;
    let line = u32::try_from(line_raw).map_err(|_| BindingError::value("line: line number out of range"))?;
    let unit = self
      .files
      .read(path)
      .map_err(|e| format!("{path}: {e}"))
      .and_then(|text| {
        select(
          &kda_pact_repl::select::list_tests(path, &text),
          &[TestSelector::Line(line + 1)],
        )
        .map_err(|e| e.to_string())
      });
    let unit = match unit {
      Ok(mut units) => units.remove(0),
      Err(error) => {
        return Ok(js_json::from_value(
          &json!({ "ok": false, "output": [], "error": error, "errorSpan": null, "tests": [], "coverage": [] }),
        ));
      },
    };
    let before = self.repl.results().len();
    let result = self.repl.run_file_until(path, unit.bytes.end);
    Ok(self.finish_within(&result, before, Some(&unit.span)))
  }

  /// Evaluates `code` in the session, as typed at the prompt.
  ///
  /// # Errors
  ///
  /// Non-string `code`.
  pub fn eval(&mut self, code: &Js) -> Result<Js> {
    let code = code.text("code")?;
    let before = self.repl.results().len();
    let result = self.repl.eval(code);
    Ok(self.finish(&result, before))
  }

  /// The static check of the file at `path` (or of `text` under that name):
  /// every syntax, lowering and type diagnostic.
  ///
  /// # Errors
  ///
  /// Non-string `path` or `text`.
  pub fn check(&mut self, path: &Js, text: &Js) -> Result<Js> {
    let path = path.text("path")?;
    let text = text.text("text")?;
    let include_marmalade = self.needs_marmalade();
    let target = marmalade::target_modules(include_marmalade).ok();
    let host = FileHost {
      files: &self.files,
      target: target.as_ref(),
    };
    let analysis = check::analyze(path, text, &host);
    let diagnostics: Vec<Value> = analysis
      .diagnostics
      .iter()
      .map(|d| {
        json!({
          "severity": match d.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
          },
          "kind": match &d.kind {
            DiagnosticKind::Syntax => "syntax",
            DiagnosticKind::Shadowing => "shadowing",
            DiagnosticKind::Lowering(_) => "lowering",
            DiagnosticKind::NotChecked(_) => "not-checked",
            DiagnosticKind::Type => "type",
          },
          "message": d.message,
          "span": span_json(&d.span),
        })
      })
      .collect();
    Ok(js_json::from_value(&Value::from(diagnostics)))
  }

  /// Generates TypeScript modules for the files' project (`pact.toml`), as
  /// `pact codegen` writes them: `files` (relative path -> TypeScript) and
  /// `errors`.
  ///
  /// # Errors
  ///
  /// Missing or invalid `pact.toml`, or invalid options.
  pub fn codegen(&mut self, options: &Js) -> Result<Js> {
    let files = self.contents();
    let project = ProjectFiles::from_memory(&files).map_err(|e| BindingError::toolchain(e.to_string()))?;
    let declared_only = match options.get("declaredOnly") {
      v if v.is_nullish() => false,
      v => v.boolean("options.declaredOnly")?,
    };
    let runtime = match options.optional_text("runtime", "options")? {
      None => project.manifest.codegen.runtime,
      Some("wasm") => CodegenRuntime::Wasm,
      Some("node") => CodegenRuntime::Node,
      Some(other) => {
        return Err(BindingError::value(format!(
          "options.runtime: expected \"wasm\" or \"node\", got {other:?}"
        )));
      },
    };
    let include_marmalade = marmalade::is_needed(&project.manifest);
    let target = if include_marmalade {
      marmalade::target_modules(true).ok()
    } else {
      None
    };
    let mut bound = BTreeSet::new();
    if include_marmalade {
      bound.insert("kip".to_owned());
      bound.insert("marmalade-v2".to_owned());
    }
    let (generated, errors) = generate(
      &project,
      &FileHost {
        files: &self.files,
        target: target.as_ref(),
      },
      &bound,
      kda_pact_codegen::Options { declared_only, runtime },
    );
    let files = Js::Object(generated.into_iter().map(|(k, v)| (k, Js::String(v))).collect());
    let errors = Js::Array(
      errors
        .into_iter()
        .map(|e| match &e {
          ProjectError::Source {
            file,
            line,
            col,
            message,
          } => Js::object([
            ("message", Js::String(message.clone())),
            ("file", Js::String(file.clone())),
            ("line", Js::count(u64::from(*line))),
            ("col", Js::count(u64::from(*col))),
          ]),
          other => Js::object([("message", Js::String(other.to_string()))]),
        })
        .collect(),
    );
    Ok(Js::object([("files", files), ("errors", errors)]))
  }
}

impl Playground {
  fn call_with(&mut self, req: &Value) -> std::result::Result<Js, String> {
    let chain = req["chain"]
      .as_u64()
      .and_then(|c| u32::try_from(c).ok())
      .ok_or("the call names no chain")?;
    let module = req["module"].as_str().ok_or("the call names no module")?;
    let function = req["function"].as_str().ok_or("the call names no function")?;
    let mode = req["mode"].as_str().unwrap_or("read");
    let raw = req["args"].as_array().cloned().unwrap_or_default();
    let described = self
      .describe_on(chain, module)?
      .ok_or_else(|| format!("chain {chain} has no module {module}"))?;
    let devnet = self.network()?;
    let host = chain_modules(
      &mut devnet.network,
      ChainId(chain),
      TargetModules::development(&prelude())?,
    )?;
    let types = param_types(module, &described.code, function, &host)?;
    if raw.len() != types.len() {
      return Err(format!(
        "{module}.{function} takes {} arguments, given {}",
        types.len(),
        raw.len()
      ));
    }
    let mut code = format!("({module}.{function}");
    // The call as a reader reads it, each argument's value written in place.
    let mut call = code.clone();
    let mut data = serde_json::Map::new();
    for (i, (arg, ty)) in raw.iter().zip(&types).enumerate() {
      // A value no form can say is written as Pact and goes into the code.
      if let Some(expression) = arg["pact"].as_str() {
        let _ = write!(code, " {expression}");
        let _ = write!(call, " {expression}");
        continue;
      }
      let key = format!("arg{i}");
      let value = arg_value(ty.as_ref(), arg, &format!("args.{i}"))?;
      let _ = write!(call, " {}", value.render_show());
      let reader = if matches!(ty, Some(Type::Prim(PrimType::Guard))) {
        "read-keyset"
      } else {
        "read-msg"
      };
      let _ = write!(
        code,
        " ({reader} {})",
        PactValue::String(key.as_str().into()).render_show()
      );
      data.insert(key, json_of(&value)?);
    }
    code.push(')');
    call.push(')');
    let signers = typed_signers(&req["signers"], &host)?;
    let mut request = json!({
      "code": code,
      "data": data,
      "publicMeta": {
        "chainId": chain.to_string(),
        "sender": req["sender"].as_str().unwrap_or_default(),
        "gasLimit": req["gasLimit"].as_u64().unwrap_or(150_000),
        "gasPrice": req["gasPrice"].as_f64().unwrap_or(0.000_000_01),
        "ttl": req["ttl"].as_u64().unwrap_or(600),
      },
    });
    if mode != "read" && !signers.is_empty() {
      request["signers"] = Value::from(signers);
    }
    let text = request.to_string();
    if mode == "build" {
      let (_, _, unsigned) = self.prepare(&text)?;
      return Ok(Js::object([
        ("code", Js::String(code)),
        ("call", Js::String(call)),
        ("data", js_json::from_value(&Value::Object(data))),
        ("command", command_js(&unsigned)),
      ]));
    }
    let result = match mode {
      "read" => self.run_local(&text, false)?,
      "simulate" => self.run_local(&text, true)?,
      other => return Err(format!("no call mode {other}: read, simulate or build")),
    };
    let result_json: Value = serde_json::from_str(&result.to_json()).map_err(|e| e.to_string())?;
    Ok(js_json::from_value(&json!({
      "code": code,
      "call": call,
      "data": data,
      "result": result_json,
      "shown": shown(&result),
    })))
  }

  /// `/local` of `request`, signatures unchecked. A preflight carries a
  /// placeholder signature per signer, so its gas is the signed command's.
  fn run_local(&mut self, request: &str, preflight: bool) -> std::result::Result<CommandResult, String> {
    let (devnet, chain, unsigned) = self.prepare(request)?;
    let command = if preflight {
      estimating_command(&unsigned)
    } else {
      Command::new(unsigned.cmd.ok_or("the request built no command")?, Vec::new())
    };
    let result = devnet
      .network
      .local(
        chain,
        &command,
        LocalOptions {
          preflight,
          skip_signatures: true,
          rewind_depth: 0,
        },
      )
      .map_err(|e| e.to_string())?;
    match result {
      LocalResult::Legacy(r) | LocalResult::Preflight(r) => Ok(r),
      LocalResult::MetadataFailure(errors) => Err(format!("Metadata validation failed: {}", errors.join(", "))),
      LocalResult::Timeout => Err("Transaction timed out".to_owned()),
    }
  }

  /// `/send` of a signed command; a block mined, and its result polled.
  fn submit_signed(&mut self, command: &Command) -> std::result::Result<CommandResult, String> {
    let payload = Payload::from_client_json(&command.cmd).map_err(|e| e.to_string())?;
    let chain = payload
      .meta
      .chain_id
      .parse::<u32>()
      .map(ChainId)
      .map_err(|e| e.to_string())?;
    let devnet = self.network()?;
    let keys = devnet
      .network
      .submit_batch(chain, std::slice::from_ref(command))
      .map_err(|e| e.to_string())?;
    devnet.network.mine().map_err(|e| e.to_string())?;
    keys
      .first()
      .and_then(|key| devnet.network.poll_confirmed(chain, key, 0))
      .ok_or_else(|| "the command was not in the block".to_owned())
  }

  fn fund_with(
    &mut self,
    chain: ChainId,
    account: &str,
    public: &str,
    amount: &str,
  ) -> std::result::Result<CommandResult, String> {
    let source = FundSource::of(&ChainwebVersion::testnet06().name)
      .map_err(|e| e.to_string())?
      .ok_or("testnet06 has no faucet")?;
    let amount = Decimal::parse(amount).ok_or_else(|| format!("{amount} is not an amount"))?;
    // Without a key a k: or q: account is guarded by its own.
    let keyset = if public.is_empty() {
      None
    } else {
      Some(
        Json::parse(&json!({ "keys": [public], "pred": "keys-all" }).to_string())
          .and_then(|j| PactValue::from_json(&j))
          .ok_or("not a public key")?,
      )
    };
    let devnet = self.network()?;
    let network = &mut devnet.network;
    let cx = Context::new(&network.version().name);
    let now = |network: &Network| u64::try_from(network.now() / 1_000).unwrap_or_default();
    let mut flow = fund(&cx, chain, source, account, keyset, amount, now(network)).map_err(|e| e.to_string())?;
    loop {
      let need = match flow.next(now(network)).map_err(|e| e.to_string())? {
        Step::Done(Outcome::Result(result)) => return Ok(*result),
        Step::Done(_) => return Err("funding ended without a result".to_owned()),
        Step::Need(need) => need,
      };
      let answered = match need {
        Need::Local { chain, command } => match network.local(
          chain,
          &command,
          LocalOptions {
            preflight: false,
            skip_signatures: true,
            rewind_depth: 0,
          },
        ) {
          Ok(LocalResult::Legacy(r) | LocalResult::Preflight(r)) => Ok(Answer::Local(Box::new(r))),
          Ok(LocalResult::MetadataFailure(why)) => Err(why.join("; ")),
          Ok(LocalResult::Timeout) => Err("Transaction timed out".to_owned()),
          Err(e) => Err(e.to_string()),
        },
        Need::Send { chain, command } => network
          .submit_batch(chain, std::slice::from_ref(&command))
          .and_then(|keys| network.mine().map(|()| keys))
          .map_err(|e| e.to_string())
          .and_then(|keys| {
            keys
              .first()
              .copied()
              .map(Answer::Sent)
              .ok_or_else(|| "no request key".to_owned())
          }),
        Need::Poll { chain, key } => Ok(Answer::Polled(network.poll_confirmed(chain, &key, 0).map(Box::new))),
        // Blocks are mined as commands are sent, so a wait has nothing to wait for.
        Need::Wait(_) => continue,
        Need::Spv { .. } | Need::Sign(_) => Err("funding asks for no proof or signature".to_owned()),
      };
      flow.answer(answered);
    }
  }

  /// Whether the workspace's `pact.toml` depends on the embedded Marmalade v2 package.
  fn needs_marmalade(&self) -> bool {
    let files = self.contents();
    ProjectFiles::from_memory(&files).is_ok_and(|project| marmalade::is_needed(&project.manifest))
  }

  /// The network, made for the files' local network (or a Petersen graph
  /// when there is none) and kept while its chain graph stays the same.
  fn network(&mut self) -> std::result::Result<&mut Devnet, String> {
    let files = self.contents();
    let project = ProjectFiles::from_memory(&files).ok();
    let include_marmalade = project.as_ref().is_some_and(|p| marmalade::is_needed(&p.manifest));
    let local = project.as_ref().and_then(|project| {
      local_network(project)
        .ok()
        .map(|(_, _, local)| (local.chains.clone(), local.post_quantum))
    });
    if local.is_none()
      && self
        .devnet
        .as_ref()
        .is_some_and(|d| d.post_quantum == self.post_quantum && d.include_marmalade == include_marmalade)
    {
      return self.devnet.as_mut().ok_or_else(|| "no network".to_owned());
    }
    let (graph, post_quantum) = local.unwrap_or_else(|| (ChainGraph::petersen(), false));
    ensure(
      &mut self.devnet,
      &graph,
      self.post_quantum || post_quantum,
      include_marmalade,
    )
  }

  /// The command `request` (as `pact -a` reads it) builds on the
  /// in-process network, unsigned: its signature data, one entry per
  /// signer, none signed.
  fn prepare(&mut self, request: &str) -> std::result::Result<(&mut Devnet, ChainId, SigData), String> {
    let mut req = ApiRequest::from_yaml(request).map_err(|e| e.to_string())?;
    if req.network_id.is_none() {
      req.network_id = Some("development".to_owned());
    }
    let chain = req
      .public_meta
      .as_ref()
      .and_then(|m| m.chain_id.as_deref())
      .ok_or("the request names no publicMeta.chainId")?
      .parse::<u32>()
      .map(ChainId)
      .map_err(|e| e.to_string())?;
    let devnet = self.network()?;
    let head = devnet
      .network
      .chain(chain)
      .ok_or_else(|| format!("the network has no chain {}", chain.0))?
      .head()
      .header
      .creation_time();
    // Created at the chain's own latest block, never ahead of it, as the
    // deploy engine creates its commands.
    let now = Time::from_posix_micros(head);
    let nowhere = std::path::Path::new("");
    let unsigned = if req.signers.is_none() {
      SigData::unsigned(req.signed_command(nowhere, now).map_err(|e| e.to_string())?.cmd)?
    } else {
      // Each signer in the payload's order, as a wallet is asked.
      let data = SigData::from_yaml(&req.unsigned_sig_data(nowhere, now).map_err(|e| e.to_string())?)?;
      SigData::unsigned(data.cmd.ok_or("the request built no command")?)?
    };
    Ok((devnet, chain, unsigned))
  }

  /// A read of `code` on `chain` through `/local`: its result.
  fn read(&mut self, chain: u32, code: &str) -> std::result::Result<PactResult, String> {
    // Chainweb's per-transaction most: a `/local` without preflight buys no
    // gas, so a read's limit costs nothing.
    let request = json!({
      "code": code,
      "publicMeta": { "chainId": chain.to_string(), "gasLimit": 150_000 },
    })
    .to_string();
    let (devnet, chain, unsigned) = self.prepare(&request)?;
    let command = Command::new(unsigned.cmd.ok_or("the read built no command")?, Vec::new());
    match devnet
      .network
      .local(
        chain,
        &command,
        LocalOptions {
          preflight: false,
          skip_signatures: true,
          rewind_depth: 0,
        },
      )
      .map_err(|e| e.to_string())?
    {
      LocalResult::Legacy(r) | LocalResult::Preflight(r) => Ok(r.result),
      LocalResult::MetadataFailure(errors) => Err(format!("Metadata validation failed: {}", errors.join(", "))),
      LocalResult::Timeout => Err("Transaction timed out".to_owned()),
    }
  }

  fn describe_on(&mut self, chain: u32, name: &str) -> std::result::Result<Option<ModuleDescription>, String> {
    let result = self.read(
      chain,
      &format!("(describe-module {})", PactValue::String(name.into()).render_show()),
    )?;
    ModuleDescription::from_result(&result)
  }

  /// The development accounts' keys: the genesis senders, and the files'
  /// project accounts when they name a local network.
  fn dev_keys(&self) -> Vec<DevAccount> {
    let files = self.contents();
    let project = ProjectFiles::from_memory(&files).ok();
    let from_project = project.as_ref().and_then(|p| {
      let (_, net, _) = local_network(p).ok()?;
      let name = p.manifest.project.as_ref().map_or("", |c| c.name.as_str());
      Some(dev_accounts(name, net))
    });
    from_project.unwrap_or_else(|| ACCOUNTS.iter().filter_map(|a| DevAccount::genesis(a.name)).collect())
  }

  fn contents(&self) -> BTreeMap<String, String> {
    self
      .files
      .paths()
      .into_iter()
      .filter_map(|p| self.files.read(&p).ok().map(|t| (p, t)))
      .collect()
  }

  fn finish(&mut self, result: &std::result::Result<(), ReplError>, before: usize) -> Js {
    self.finish_within(result, before, None)
  }

  /// As [`finish`](Self::finish), keeping only the tests inside `within`.
  fn finish_within(&mut self, result: &std::result::Result<(), ReplError>, before: usize, within: Option<&Span>) -> Js {
    let lines = self.capture.lines();
    let output: Vec<Value> = lines[self.seen.min(lines.len())..]
      .iter()
      .map(|(channel, span, text)| {
        json!({
          "channel": match channel {
            Channel::Print => "print",
            Channel::Trace => "trace",
          },
          "text": text,
          "span": span_json(span),
        })
      })
      .collect();
    self.seen = lines.len();
    let results = self.repl.results();
    let inside = |t: &&kda_pact_repl::TestResult| {
      within.is_none_or(|unit| {
        let at = |p: kda_pact_ir::LineCol| (p.line, p.col);
        t.location.source == unit.source && at(unit.start) <= at(t.location.start) && at(t.location.end) <= at(unit.end)
      })
    };
    let tests: Vec<Value> = results[before.min(results.len())..]
      .iter()
      .filter(inside)
      .map(|t| {
        json!({
          "name": t.name.to_string(),
          "passed": t.passed(),
          "message": match &t.outcome {
            TestOutcome::Passed => None,
            TestOutcome::Failed(message) => Some(message.as_str()),
          },
          "span": span_json(&t.location),
        })
      })
      .collect();
    let (error, error_span) = match result {
      Ok(()) => (None, None),
      Err(e @ ReplError::Pact { error, .. }) => (Some(e.to_string()), Some(span_json(error.repl_span()))),
      Err(e) => (Some(e.to_string()), None),
    };
    js_json::from_value(&json!({
      "ok": result.is_ok(),
      "output": output,
      "error": error,
      "errorSpan": error_span,
      "tests": tests,
      "coverage": self.repl.take_coverage().map(|report| coverage_json(&report)).unwrap_or_default(),
    }))
  }

  /// Runs the deploy in progress to its next signature or its end.
  fn deploy_step(&mut self) -> std::result::Result<Js, String> {
    let deploying = self.deploying.as_mut().ok_or("no deploy is in progress")?;
    let devnet = self.devnet.as_mut().ok_or("the network is gone")?;
    let mut steps = Vec::new();
    let halt = deploying.run.resume(&mut devnet.network, &mut |record| {
      if let Some(step) = progress(record) {
        steps.push(step);
      }
    });
    match halt {
      Halt::Sign { step, items } => {
        let (asked, sign) = sign_request(step, items)?;
        deploying.asked = Some(asked);
        Ok(Js::object([
          ("progress", js_json::from_value(&Value::from(steps))),
          ("sign", Js::Object(sign)),
        ]))
      },
      Halt::Done(report) => {
        let finished = self.deploying.take().ok_or("no deploy is in progress")?;
        devnet.journal.records.extend(finished.run.records);
        let report: Value = serde_json::from_str(&report.to_json()).map_err(|e| e.to_string())?;
        Ok(js_json::from_value(&json!({ "progress": steps, "done": report })))
      },
    }
  }

  /// Advances the remote deploy engine to its next I/O or signing request,
  /// returning journal lines to persist before the browser sends anything.
  fn remote_deploy_step(&mut self, now: Time, mut records_out: Vec<String>) -> std::result::Result<Js, String> {
    let deploying = self
      .remote_deploying
      .as_mut()
      .ok_or("no remote deploy is in progress")?;
    let wanted = deploying.engine.next(now);
    let written = deploying.engine.take_records();
    let mut steps = Vec::new();
    for record in &written {
      records_out.push(record.to_line());
      if let Some(step) = progress(record) {
        steps.push(step);
      }
    }
    match wanted {
      Next::Done(report) => {
        self.remote_deploying = None;
        let report: Value = serde_json::from_str(&report.to_json()).map_err(|e| e.to_string())?;
        Ok(js_json::from_value(&json!({
          "records": records_out,
          "progress": steps,
          "done": report,
        })))
      },
      Next::Request(request) => {
        let need = match request {
          Request::Local {
            chain,
            command,
            preflight,
          } => Js::object([
            ("kind", Js::string("local")),
            ("chain", Js::count(u64::from(chain.0))),
            ("command", command_of(&command)?),
            ("preflight", Js::Bool(preflight)),
          ]),
          Request::Send { chain, command } => Js::object([
            ("kind", Js::string("send")),
            ("chain", Js::count(u64::from(chain.0))),
            ("command", command_of(&command)?),
          ]),
          Request::Poll { chain, keys, attempt } => Js::object([
            ("kind", Js::string("poll")),
            ("chain", Js::count(u64::from(chain.0))),
            (
              "keys",
              Js::Array(keys.into_iter().map(|k| Js::String(k.to_text())).collect()),
            ),
            (
              "waitMs",
              Js::count(deploying.schedule.wait(attempt, 0, None).unwrap_or(0)),
            ),
          ]),
          Request::Sign { step, items } => {
            let (asked, sign) = sign_request(step, items)?;
            deploying.asked = Some(asked);
            let mut fields = vec![("kind".to_owned(), Js::string("sign"))];
            fields.extend(sign);
            Js::Object(fields)
          },
          Request::Collect { step, .. } => {
            self.remote_deploying = None;
            return Err(format!(
              "step {step}: offline signature collection is not used in the browser"
            ));
          },
        };
        Ok(Js::object([
          ("records", Js::Array(records_out.into_iter().map(Js::String).collect())),
          ("progress", js_json::from_value(&Value::from(steps))),
          ("need", need),
        ]))
      },
    }
  }
}

/// The unsigned command of each chain a step signs on, as a wallet is
/// asked for them (`step`, `chains`, `keys` and `commands`), and what each
/// must come back signed by.
fn sign_request(step: String, items: Vec<SignItem>) -> std::result::Result<(Asked, Vec<(String, Js)>), String> {
  let mut asked = Vec::with_capacity(items.len());
  let mut chains = Vec::with_capacity(items.len());
  let mut commands = Vec::with_capacity(items.len());
  let mut keys = Vec::new();
  for item in items {
    let data = SigData::unsigned(item.payload)?;
    for key in &item.keys {
      if !keys.contains(key) {
        keys.push(key.clone());
      }
    }
    chains.push(Js::count(u64::from(item.chain.0)));
    commands.push(command_js(&data));
    asked.push((data, item.keys));
  }
  Ok((
    asked,
    vec![
      ("step".to_owned(), Js::String(step)),
      ("chains".to_owned(), Js::Array(chains)),
      ("keys".to_owned(), Js::Array(keys.into_iter().map(Js::String).collect())),
      ("commands".to_owned(), Js::Array(commands)),
    ],
  ))
}

/// A wallet's answer to a `sign_request`, `{ ok: true, commands }` or
/// `{ ok: false, error }`: for each command asked, the wanted keys'
/// signatures, each verified against that command, or why there are none.
fn signatures(asked: &Asked, answer: &Js) -> Vec<std::result::Result<Vec<UserSig>, String>> {
  let refused = |reason: String| -> Vec<std::result::Result<Vec<UserSig>, String>> {
    asked.iter().map(|_| Err(reason.clone())).collect()
  };
  if !matches!(answer.get("ok"), Js::Bool(true)) {
    return refused(
      answer
        .get("error")
        .as_str()
        .unwrap_or("the wallet did not sign")
        .to_owned(),
    );
  }
  let returned = match answer.get("commands").items("answer.commands") {
    Ok(list) if list.len() == asked.len() => list,
    Ok(list) => {
      return refused(format!(
        "the wallet returned {} commands for {} asked",
        list.len(),
        asked.len()
      ));
    },
    Err(e) => return refused(e.message),
  };
  asked
    .iter()
    .zip(returned)
    .enumerate()
    .map(|(i, ((data, wanted), command))| {
      let signed = read_command(command, &format!("answer.commands.{i}")).map_err(|e| e.message)?;
      if signed.cmd != data.cmd {
        return Err(format!("the wallet returned another command for {i}"));
      }
      wanted
        .iter()
        .map(|key| {
          let key_signer = Signer::for_keyset_key(key, Vec::new());
          signed
            .sigs
            .iter()
            .find(|(k, _)| *k == key_signer.pub_key)
            .and_then(|(_, s)| s.clone())
            .map(|s| key_signer.user_sig(s))
            .ok_or_else(|| format!("the wallet did not sign for {key}"))
        })
        .collect()
    })
    .collect()
}

/// `signed` read as the command `command` with every signature verified
/// and none missing.
fn verified(command: &Js, signed: &Js) -> Result<SigData> {
  let asked = read_command(command, "command")?;
  let signed = read_command(signed, "signed")?;
  if signed.cmd != asked.cmd {
    return Err(BindingError::toolchain("the wallet returned another command"));
  }
  if let Some((key, _)) = signed.sigs.iter().find(|(_, s)| s.is_none()) {
    return Err(BindingError::toolchain(format!("the wallet did not sign for {key}")));
  }
  Ok(signed)
}

/// A command as JavaScript holds one, each signature beside its signer's
/// key.
fn command_of(command: &Command) -> std::result::Result<Js, String> {
  let mut data = SigData::unsigned(command.cmd.clone())?;
  for ((_, slot), sig) in data.sigs.iter_mut().zip(&command.sigs) {
    *slot = Some(match sig {
      UserSig::Ed25519(text) | UserSig::SlhDsa(text) => text.clone(),
      UserSig::WebAuthn(assertion) => assertion.to_json(),
    });
  }
  Ok(command_js(&data))
}

/// The chains a node serves, as its `/info` lists them.
fn served_chains(value: &Js) -> Result<Vec<ChainId>> {
  let Js::Array(items) = value else {
    return Err(BindingError::value("chains: expected the chains the node serves"));
  };
  if items.is_empty() {
    return Err(BindingError::value("chains: the node serves no chains"));
  }
  items
    .iter()
    .enumerate()
    .map(|(i, item)| {
      let path = format!("chains.{i}");
      item
        .whole(&path)?
        .and_then(|c| u32::try_from(c).ok())
        .map(ChainId)
        .ok_or_else(|| BindingError::value(format!("{path}: expected a chain id")))
    })
    .collect()
}

fn time_from_ms(value: &Js, path: &str) -> Result<Time> {
  let ms = value
    .whole(path)?
    .ok_or_else(|| BindingError::value(format!("{path}: expected a millisecond timestamp")))?;
  let micros = i64::try_from(ms)
    .ok()
    .and_then(|m| m.checked_mul(1_000))
    .ok_or_else(|| BindingError::value(format!("{path}: timestamp out of range")))?;
  Ok(Time::from_posix_micros(micros))
}

fn target_modules_with_deps(deps: &Js) -> std::result::Result<TargetModules, String> {
  let mut host = TargetModules::development(&prelude())?;
  if deps.is_nullish() {
    return Ok(host);
  }
  let pairs = deps.strings("deps").map_err(|e| e.message)?;
  // Iterate to a fixed point so arbitrarily deep dependency chains resolve
  // regardless of map iteration order.
  let mut remaining: Vec<(String, String)> = pairs.into_iter().collect();
  while !remaining.is_empty() {
    let mut next_remaining = Vec::new();
    let mut progressed = false;
    for (mod_name, code) in remaining {
      let namespace = mod_name.rsplit_once('.').map(|(ns, _)| NamespaceName(ns.into()));
      let analysis = check::analyze_in("dep.pact", &code, &host, namespace.as_ref());
      if let Some(found) = analysis
        .modules
        .into_iter()
        .find(|m| m.data.name().to_string() == mod_name)
      {
        host.insert(found.data);
        progressed = true;
      } else {
        next_remaining.push((mod_name, code));
      }
    }
    remaining = next_remaining;
    if !progressed {
      break;
    }
  }
  Ok(host)
}

fn build_remote_call_with(
  req: &Value,
  module_code: &str,
  network_id: &str,
  now: Time,
  host: &TargetModules,
) -> std::result::Result<Js, String> {
  let chain = req["chain"]
    .as_u64()
    .and_then(|c| u32::try_from(c).ok())
    .ok_or("the call names no chain")?;
  let module = req["module"].as_str().ok_or("the call names no module")?;
  let function = req["function"].as_str().ok_or("the call names no function")?;
  let mode = req["mode"].as_str().unwrap_or("read");
  let raw = req["args"].as_array().cloned().unwrap_or_default();
  let types = param_types(module, module_code, function, host)?;
  if raw.len() != types.len() {
    return Err(format!(
      "{module}.{function} takes {} arguments, given {}",
      types.len(),
      raw.len()
    ));
  }
  let mut code = format!("({module}.{function}");
  let mut call = code.clone();
  let mut data = serde_json::Map::new();
  for (i, (arg, ty)) in raw.iter().zip(&types).enumerate() {
    if let Some(expression) = arg["pact"].as_str() {
      let _ = write!(code, " {expression}");
      let _ = write!(call, " {expression}");
      continue;
    }
    let key = format!("arg{i}");
    let value = arg_value(ty.as_ref(), arg, &format!("args.{i}"))?;
    let _ = write!(call, " {}", value.render_show());
    let reader = if matches!(ty, Some(Type::Prim(PrimType::Guard))) {
      "read-keyset"
    } else {
      "read-msg"
    };
    let _ = write!(
      code,
      " ({reader} {})",
      PactValue::String(key.as_str().into()).render_show()
    );
    data.insert(key, json_of(&value)?);
  }
  code.push(')');
  call.push(')');
  let signers = typed_signers(&req["signers"], host)?;
  let mut request = json!({
    "networkId": network_id,
    "code": code,
    "data": data,
    "publicMeta": {
      "chainId": chain.to_string(),
      "sender": req["sender"].as_str().unwrap_or_default(),
      "gasLimit": req["gasLimit"].as_u64().unwrap_or(150_000),
      "gasPrice": req["gasPrice"].as_f64().unwrap_or(0.000_000_01),
      "ttl": req["ttl"].as_u64().unwrap_or(600),
    },
  });
  if mode != "read" && !signers.is_empty() {
    request["signers"] = Value::from(signers);
  }
  let text = request.to_string();
  let api_req = ApiRequest::from_yaml(&text).map_err(|e| e.to_string())?;
  let nowhere = std::path::Path::new("");
  let unsigned = if api_req.signers.is_none() {
    SigData::unsigned(api_req.signed_command(nowhere, now).map_err(|e| e.to_string())?.cmd)?
  } else {
    let data = SigData::from_yaml(&api_req.unsigned_sig_data(nowhere, now).map_err(|e| e.to_string())?)?;
    SigData::unsigned(data.cmd.ok_or("the request built no command")?)?
  };
  Ok(Js::object([
    ("code", Js::String(code)),
    ("call", Js::String(call)),
    ("data", js_json::from_value(&Value::Object(data))),
    ("command", command_js(&unsigned)),
  ]))
}

fn remote_key_ring(
  project_name: &str,
  net: &kda_pact_project::Network,
  wallet_keys: &BTreeMap<String, String>,
) -> std::result::Result<KeyRing, String> {
  let mut ring = KeyRing::default();
  for (signer, source) in &net.signers {
    if let Some(public) = wallet_keys.get(signer).filter(|k| !k.trim().is_empty()) {
      ring.insert(
        signer.clone(),
        Key {
          public: public.trim().to_owned(),
          secret: None,
          external: None,
        },
      );
      continue;
    }
    let mut alone = net.clone();
    alone.signers = BTreeMap::from([(signer.clone(), source.clone())]);
    let loaded = KeyRing::load(project_name, &alone, true, false, &|_| None, &|key, _| {
      Err(format!(
        "signer `{signer}` (keystore key `{key}`): assign a wallet key in Wallet"
      ))
    })
    .map_err(|e| e.to_string())?;
    if let Some(public) = loaded.public(signer) {
      ring.insert(
        signer.clone(),
        Key {
          public: public.to_owned(),
          secret: None,
          external: None,
        },
      );
    }
  }
  Ok(ring)
}

fn parse_json_result(text: &str) -> Result<Js> {
  let value: Value = serde_json::from_str(text).map_err(|e| BindingError::toolchain(e.to_string()))?;
  Ok(js_json::from_value(&value))
}

/// Workspace files plus embedded `@marmalade-kip/...` and `@marmalade-v2/...`
/// package paths so `.repl` scripts run identically in the browser as on disk.
#[derive(Clone, Debug)]
struct WorkspaceFiles(Memory);

impl Files for WorkspaceFiles {
  fn read(&self, path: &str) -> std::io::Result<String> {
    if let Some(embedded) = marmalade::read_package_file(path) {
      return Ok(embedded.to_owned());
    }
    self.0.read(path)
  }
}

fn config(files: &Memory) -> ReplConfig {
  ReplConfig {
    files: Arc::new(WorkspaceFiles(files.clone())),
    coverage: true,
    ..ReplConfig::default()
  }
}

/// A run's coverage, a file at a time.
fn coverage_json(report: &kda_pact_repl::LcovReport) -> Vec<Value> {
  let measure = |m: kda_pact_repl::Measure| json!({ "hit": m.hit, "total": m.total });
  report
    .files()
    .map(|file| {
      json!({
        "path": file.source,
        "lineStates": file
          .lines()
          .map(|(line, state)| json!({
            "line": line,
            "state": match state {
              kda_pact_repl::LineCoverage::Covered => "covered",
              kda_pact_repl::LineCoverage::Uncovered => "uncovered",
              kda_pact_repl::LineCoverage::Partial => "partial",
            },
          }))
          .collect::<Vec<_>>(),
        "lines": measure(file.line_measure()),
        "functions": measure(file.function_measure()),
        "branches": measure(file.branch_measure()),
      })
    })
    .collect()
}

/// The check's view of the workspace: its files, plus optional prelude modules.
struct FileHost<'a> {
  files: &'a Memory,
  target: Option<&'a TargetModules>,
}

impl check::Host for FileHost<'_> {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.target.and_then(|t| t.module(name))
  }

  fn read(&self, path: &str) -> Option<Arc<str>> {
    self.files.read(path).ok().map(Arc::from)
  }
}

/// An in-process network and the journal of what was deployed to it.
pub(crate) struct Devnet {
  graph: String,
  post_quantum: bool,
  include_marmalade: bool,
  pub(crate) network: Network,
  journal: Journal,
  /// Highest block height created by genesis + prelude installation (blocks
  /// strictly above this height belong to user deploys, funds, and calls).
  base_height: u64,
}

/// A deploy a wallet signs, waiting for its next signatures.
/// Each chain's signature data of the last `sign` batch, and the keys it
/// wants, in the order the step wants them.
type Asked = Vec<(SigData, Vec<String>)>;

struct Deploying {
  run: Run,
  asked: Option<Asked>,
}

/// A remote deploy driven sans-I/O by browser fetch and wallets.
struct RemoteDeploying {
  engine: Engine,
  asked: Option<Asked>,
  /// How long the browser waits before each poll.
  schedule: PollSchedule,
}

/// The manifest's first local network: its name, its definition and its
/// local settings.
fn local_network(
  project: &ProjectFiles,
) -> std::result::Result<(&String, &kda_pact_project::Network, &LocalNetwork), String> {
  project
    .manifest
    .networks
    .iter()
    .find_map(|(name, net)| match &net.kind {
      NetworkKind::Local(local) => Some((name, net, local)),
      NetworkKind::Remote(_) => None,
    })
    .ok_or_else(|| "pact.toml has no local network".to_owned())
}

/// The network over `graph`: the one held when its graph, post-quantum flag,
/// and installed package set match, a fresh development network otherwise.
fn ensure<'d>(
  devnet: &'d mut Option<Devnet>,
  graph: &ChainGraph,
  post_quantum: bool,
  include_marmalade: bool,
) -> std::result::Result<&'d mut Devnet, String> {
  if devnet.as_ref().is_none_or(|d| {
    d.graph != graph.name() || d.post_quantum != post_quantum || d.include_marmalade != include_marmalade
  }) {
    let version = ChainwebVersion {
      name: "development".to_owned(),
      ..ChainwebVersion::development_with(graph.clone())
    };
    let network = Network::new(NetworkConfig {
      version: if post_quantum {
        version.with_chainweb33(ForkHeight::Genesis)
      } else {
        version
      },
      mining: Mining::Manual,
      block_time: kda_pact_network::BlockTime::Interval(100_000),
      packages: marmalade::network_packages(include_marmalade),
      ..NetworkConfig::development()
    })
    .map_err(|e| e.to_string())?;
    let base_height = network.chains().first().map_or(0, |c| c.head().header.height());
    *devnet = Some(Devnet {
      graph: graph.name().to_owned(),
      post_quantum,
      include_marmalade,
      network,
      journal: Journal::default(),
      base_height,
    });
  }
  devnet.as_mut().ok_or_else(|| "no network".to_owned())
}

fn deploy(
  devnet: &mut Option<Devnet>,
  files: &BTreeMap<String, String>,
  network: &str,
  post_quantum: bool,
) -> std::result::Result<String, String> {
  let (devnet, project, name, keys) = prepare(devnet, files, network, post_quantum)?;
  let plan = build_plan(&project, &name, &keys, None)?;
  let (report, records) = deploy_in_process(&mut devnet.network, plan, devnet.journal.clone(), &keys, &mut |_| {});
  devnet.journal.records.extend(records);
  Ok(report.to_json())
}

/// A record as a step's progress on a chain, for what shows it as it lands.
fn progress(record: &Record) -> Option<Value> {
  let at = |step: &str, chain: ChainId, status: &str| json!({ "step": step, "chain": chain.0, "status": status });
  Some(match record {
    Record::Prepared { step, chain, key, .. } => {
      let mut v = at(step, *chain, "sending");
      v["request-key"] = Value::from(key.to_text());
      v
    },
    Record::Sent { step, chain, key } => {
      let mut v = at(step, *chain, "sent");
      v["request-key"] = Value::from(key.to_text());
      v
    },
    Record::Result {
      step, chain, key, ok, ..
    } => {
      let mut v = at(step, *chain, if *ok { "done" } else { "failed" });
      v["request-key"] = Value::from(key.to_text());
      v
    },
    Record::Awaiting { step, chain, .. } => at(step, *chain, "waiting"),
    Record::Refused { step, chain, message } => {
      let mut v = at(step, *chain, "refused");
      v["detail"] = Value::from(message.as_str());
      v
    },
    Record::Network { .. } | Record::Namespaces { .. } | Record::Plan { .. } => return None,
  })
}

fn deploy_setup(
  files: &BTreeMap<String, String>,
  wallet_keys: &BTreeMap<String, String>,
) -> std::result::Result<Js, String> {
  let project = ProjectFiles::from_memory(files).map_err(|e| e.to_string())?;
  let manifest = &project.manifest;
  let project_name = manifest.project.as_ref().map_or("", |p| p.name.as_str());
  let mut networks = Vec::new();
  let mut signers = serde_json::Map::new();
  for (name, net) in &manifest.networks {
    let (kind, detail, network_id, url, chains): (&str, String, String, Option<String>, Vec<u32>) = match &net.kind {
      NetworkKind::Local(local) => {
        let order = local.chains.order();
        let label = if order == 1 {
          "1 chain".to_owned()
        } else {
          format!("{order} chains")
        };
        let chains = local.chains.chains().map(|c| c.0).collect();
        (
          "local",
          format!("{label} in the browser"),
          "development".to_owned(),
          None,
          chains,
        )
      },
      NetworkKind::Remote(remote) => {
        let chains = match &remote.chains {
          Chains::Only(ids) => ids.iter().map(|c| c.0).collect(),
          Chains::All => ChainwebVersion::by_name(&remote.network_id)
            .map_or_else(|| (0..20).collect(), |v| v.graph.chains().map(|c| c.0).collect()),
        };
        (
          "remote",
          format!("{} at {}", remote.network_id, remote.url),
          remote.network_id.clone(),
          Some(remote.url.clone()),
          chains,
        )
      },
    };
    networks.push(json!({
      "name": name,
      "kind": kind,
      "detail": detail,
      "networkId": network_id,
      "url": url,
      "chains": chains,
      "usable": true,
      "reason": Value::Null,
    }));
    let list: Vec<Value> = net
      .signers
      .iter()
      .map(|(signer, source)| {
        if let Some(public) = wallet_keys.get(signer).filter(|k| !k.trim().is_empty()) {
          return json!({
            "name": signer,
            "source": "connected wallet",
            "public": public.trim(),
            "error": Value::Null,
          });
        }
        let mut alone = net.clone();
        alone.signers = BTreeMap::from([(signer.clone(), source.clone())]);
        let found = KeyRing::load(project_name, &alone, true, false, &|_| None, &|key, _| {
          Err(format!("keystore key `{key}`: assign a wallet key in Wallet"))
        });
        let (public, error) = match &found {
          Ok(ring) => (ring.public(signer).map(str::to_owned), None),
          Err(e) => (None, Some(e.to_string())),
        };
        json!({ "name": signer, "source": source_text(source), "public": public, "error": error })
      })
      .collect();
    signers.insert(name.clone(), Value::from(list));
  }
  Ok(js_json::from_value(
    &json!({ "networks": networks, "signers": signers }),
  ))
}

/// Where a signer's key comes from, in words.
fn source_text(source: &SignerSource) -> String {
  match source {
    SignerSource::Dev(account) => format!("development account {account}"),
    SignerSource::Keystore(key) => format!("keystore key {key}"),
    SignerSource::Env { var, .. } => format!("environment variable {var}"),
    SignerSource::External { program, .. } => format!("signer program {program}"),
  }
}

fn plan(
  devnet: &mut Option<Devnet>,
  files: &BTreeMap<String, String>,
  network: &str,
  post_quantum: bool,
) -> std::result::Result<String, String> {
  let (devnet, project, name, keys) = prepare(devnet, files, network, post_quantum)?;
  let plan = build_plan(&project, &name, &keys, None)?;
  Ok(plan_in_process(&mut devnet.network, plan, devnet.journal.clone(), &keys).to_json())
}

/// The project in `files`, its local network's name, the network over its
/// chain graph, and the keys its signers and development accounts hold.
pub(crate) fn prepare<'d>(
  devnet: &'d mut Option<Devnet>,
  files: &BTreeMap<String, String>,
  network: &str,
  post_quantum: bool,
) -> std::result::Result<(&'d mut Devnet, ProjectFiles, String, KeyRing), String> {
  let project = ProjectFiles::from_memory(files).map_err(|e| e.to_string())?;
  let (name, net, local) = match network {
    "" => local_network(&project)?,
    wanted => {
      let (name, net) = project
        .manifest
        .networks
        .iter()
        .find(|(name, _)| name.as_str() == wanted)
        .ok_or_else(|| format!("pact.toml has no network {wanted}"))?;
      match &net.kind {
        NetworkKind::Local(local) => (name, net, local),
        NetworkKind::Remote(_) => {
          return Err(format!(
            "{wanted} is a remote network: the playground deploys to local networks until the engine's remote driver runs in the browser"
          ));
        },
      }
    },
  };
  let name = name.clone();
  let include_marmalade = marmalade::is_needed(&project.manifest);
  let devnet = ensure(
    devnet,
    &local.chains.clone(),
    post_quantum || local.post_quantum,
    include_marmalade,
  )?;
  let manifest = &project.manifest;
  let project_name = manifest.project.as_ref().map_or("", |p| p.name.as_str());
  let mut keys = KeyRing::load(project_name, net, false, false, &|_| None, &|key, _| {
    Err(format!("keystore key `{key}`: the browser has no keystore"))
  })
  .map_err(|e| e.to_string())?;
  for account in dev_accounts(project_name, net) {
    keys.insert(format!("development account {}", account.name), account.key());
  }
  Ok((devnet, project, name, keys))
}

/// The deploy plan of `network`, to the chains `served` where given (the
/// node's own, when it is not the network the manifest describes).
pub(crate) fn build_plan(
  project: &ProjectFiles,
  network: &str,
  keys: &KeyRing,
  served: Option<Vec<ChainId>>,
) -> std::result::Result<Plan, String> {
  let include_marmalade = marmalade::is_needed(&project.manifest);
  let input = PlanInput {
    target: marmalade::target_modules(include_marmalade)?,
    dependencies: Vec::new(),
  };
  let options = PlanOptions {
    chains: served,
    ..PlanOptions::default()
  };
  Plan::build(project, network, keys, options, input).map_err(|e| e.to_string())
}

/// The error of an argument that did not read, prefixed with its path.
fn field_error(field: &str, error: &str) -> String {
  format!("{field}: {error}")
}

/// Each parameter's type of `function` (a `defun` or `defpact`) of the
/// module whose code is `code`: as declared, else as the checker infers it.
fn param_types(
  module: &str,
  code: &str,
  function: &str,
  host: &TargetModules,
) -> std::result::Result<Vec<Option<Type>>, String> {
  let namespace = module.rsplit_once('.').map(|(ns, _)| NamespaceName(ns.into()));
  let analysis = check::analyze_in("module.pact", code, host, namespace.as_ref());
  let analyzed = analysis
    .modules
    .into_iter()
    .find(|m| m.data.name().to_string() == module)
    .ok_or_else(|| format!("{module} did not check against its chain"))?;
  if matches!(analyzed.data, ModuleData::Interface(_)) {
    return Err(format!("{module} is an interface: its functions have no code to call"));
  }
  match analyzed.interface.member(function).map(|m| &m.kind) {
    Some(MemberKind::Function(c) | MemberKind::Pact { callable: c, .. }) => Ok(types_of(c)),
    _ => Err(format!("{module} has no function {function}")),
  }
}

/// Each parameter's type: as declared, else as the checker infers it.
fn types_of(callable: &Callable) -> Vec<Option<Type>> {
  callable.params.iter().map(|p| p.ty.get().cloned()).collect()
}

/// The request's signers with each capability's arguments read by the
/// capability's declared parameter types.
fn typed_signers(given: &Value, host: &TargetModules) -> std::result::Result<Vec<Value>, String> {
  let mut signers = Vec::new();
  for (i, signer) in given.as_array().into_iter().flatten().enumerate() {
    let mut caps = Vec::new();
    for (j, cap) in signer["caps"].as_array().into_iter().flatten().enumerate() {
      let name = cap["name"].as_str().unwrap_or_default();
      let kinds = cap_types(name, host);
      let mut values = Vec::new();
      for (k, arg) in cap["args"].as_array().into_iter().flatten().enumerate() {
        let ty = kinds.get(k).cloned().flatten();
        let value = arg_value(ty.as_ref(), arg, &format!("signers.{i}.caps.{j}.args.{k}"))?;
        values.push(json_of(&value)?);
      }
      caps.push(json!({ "name": name, "args": values }));
    }
    // A key as a keyset holds it (`q` and hex) names an SLH-DSA signer.
    let key = Signer::for_keyset_key(signer["public"].as_str().unwrap_or_default(), Vec::new());
    let mut entry = json!({ "public": key.pub_key, "caps": caps });
    if let Some(scheme) = key.scheme {
      entry["scheme"] = json!(scheme.name());
    }
    signers.push(entry);
  }
  Ok(signers)
}

/// Each parameter's declared type of the capability `name` (`module.CAP`).
fn cap_types(name: &str, host: &TargetModules) -> Vec<Option<Type>> {
  let Some((module, cap)) = name.rsplit_once('.') else {
    return Vec::new();
  };
  host
    .interface(&module_name(module))
    .and_then(|i| i.member(cap).and_then(Member::callable).map(types_of))
    .unwrap_or_default()
}

/// An argument of type `ty` as a request names it: the text typed in a
/// form, or `{"value": ...}`, a value built field by field.
fn arg_value(ty: Option<&Type>, arg: &Value, at: &str) -> std::result::Result<PactValue, String> {
  match arg.get("value") {
    Some(tree) if arg.is_object() => from_tree(ty, tree, at),
    _ => typed(ty, arg.as_str().unwrap_or_default()).map_err(|e| field_error(at, &e)),
  }
}

/// A value built field by field, read by `ty`.
fn from_tree(ty: Option<&Type>, tree: &Value, at: &str) -> std::result::Result<PactValue, String> {
  match (ty, tree) {
    (_, Value::String(text)) => typed(ty, text).map_err(|e| field_error(at, &e)),
    (None | Some(Type::Prim(PrimType::Bool) | Type::Any), Value::Bool(b)) => Ok(PactValue::Bool(*b)),
    (None | Some(Type::Prim(PrimType::Unit) | Type::Any), Value::Null) => Ok(PactValue::Unit),
    (Some(Type::List(inner)), Value::Array(items)) => items
      .iter()
      .enumerate()
      .map(|(i, item)| from_tree(Some(inner), item, &format!("{at}.{i}")))
      .collect::<std::result::Result<Vec<_>, _>>()
      .map(|items| PactValue::List(items.into())),
    (None | Some(Type::AnyList | Type::Any), Value::Array(items)) => items
      .iter()
      .enumerate()
      .map(|(i, item)| from_tree(None, item, &format!("{at}.{i}")))
      .collect::<std::result::Result<Vec<_>, _>>()
      .map(|items| PactValue::List(items.into())),
    (Some(Type::Object(schema)), Value::Object(fields)) => {
      let mut out = Vec::new();
      for (field, field_ty) in &schema.fields {
        let name = field.0.to_string();
        let given = fields
          .get(&name)
          .ok_or_else(|| field_error(&format!("{at}.{name}"), "required by the schema"))?;
        out.push((
          field.clone(),
          from_tree(Some(field_ty), given, &format!("{at}.{name}"))?,
        ));
      }
      Ok(PactValue::Object(Arc::new(kda_pact_value::Object::from_fields(out))))
    },
    (Some(Type::Prim(PrimType::Guard)), Value::Object(_)) => {
      let json = Json::parse(&tree.to_string()).ok_or_else(|| field_error(at, "is not JSON"))?;
      match PactValue::from_json(&json) {
        Some(guard @ PactValue::Guard(_)) => Ok(guard),
        _ => Err(field_error(at, "is not a keyset: it needs keys and pred")),
      }
    },
    (None | Some(Type::AnyObject | Type::Any), Value::Object(fields)) => {
      let mut out = Vec::new();
      for (name, given) in fields {
        out.push((
          kda_pact_value::Field(name.as_str().into()),
          from_tree(None, given, &format!("{at}.{name}"))?,
        ));
      }
      Ok(PactValue::Object(Arc::new(kda_pact_value::Object::from_fields(out))))
    },
    (Some(ty), _) => Err(field_error(at, &format!("is not a value of type {ty}"))),
    (None, _) => Err(field_error(at, "is not a value")),
  }
}

/// A type as a JSON Schema, which a form builds a value from.
fn type_schema(ty: Option<&Type>) -> Value {
  match ty {
    Some(Type::Prim(PrimType::String)) => json!({ "type": "string" }),
    Some(Type::Prim(PrimType::Integer)) => json!({ "type": "integer" }),
    Some(Type::Prim(PrimType::Decimal)) => json!({ "type": "number" }),
    Some(Type::Prim(PrimType::Bool)) => json!({ "type": "boolean" }),
    Some(Type::Prim(PrimType::Time)) => json!({ "type": "string", "format": "date-time" }),
    Some(Type::Prim(PrimType::Unit)) => json!({ "type": "null" }),
    // A guard a request can carry is a keyset; `x-guard` says it is one.
    Some(Type::Prim(PrimType::Guard)) => json!({
      "type": "object",
      "title": "keyset",
      "x-guard": true,
      "properties": {
        "keys": { "type": "array", "items": { "type": "string" } },
        "pred": { "type": "string", "enum": ["keys-all", "keys-any", "keys-2"] },
      },
      "required": ["keys", "pred"],
    }),
    Some(Type::List(inner)) => json!({ "type": "array", "items": type_schema(Some(inner)) }),
    Some(Type::AnyList) => json!({ "type": "array", "items": {} }),
    Some(Type::Object(schema)) => {
      let properties: serde_json::Map<String, Value> = schema
        .fields
        .iter()
        .map(|(field, ty)| (field.0.to_string(), type_schema(Some(ty))))
        .collect();
      json!({
        "type": "object",
        "title": schema.name.name.to_string(),
        "properties": properties,
        "required": schema.fields.keys().map(|f| f.0.to_string()).collect::<Vec<_>>(),
      })
    },
    _ => json!({}),
  }
}

/// A value as a value inspector draws it: its kind, and an object's or a
/// guard's fields in order. Integers and decimals are their digits.
pub(crate) fn inspected(value: &PactValue) -> Value {
  match value {
    PactValue::String(s) => json!({ "kind": "string", "value": s.to_string() }),
    PactValue::Integer(i) => json!({ "kind": "integer", "value": i.to_string() }),
    PactValue::Decimal(_) => json!({ "kind": "decimal", "value": value.render_show() }),
    PactValue::Bool(b) => json!({ "kind": "boolean", "value": b }),
    PactValue::Unit => json!({ "kind": "null" }),
    PactValue::Time(t) => json!({ "kind": "time", "value": t.to_iso_string() }),
    PactValue::List(items) => json!({ "kind": "list", "items": items.iter().map(inspected).collect::<Vec<_>>() }),
    PactValue::Object(object) => json!({
      "kind": "object",
      "entries": object
        .iter()
        .map(|(k, v)| json!({ "key": k.0.to_string(), "value": inspected(v) }))
        .collect::<Vec<_>>(),
    }),
    PactValue::Guard(guard) => {
      let tag = match guard.as_ref() {
        kda_pact_value::Guard::KeySet(_) => "KeySet",
        kda_pact_value::Guard::KeySetRef(_) => "KeySetRef",
        kda_pact_value::Guard::User(_) => "UserGuard",
        kda_pact_value::Guard::Capability(_) => "CapabilityGuard",
        kda_pact_value::Guard::Module(_) => "ModuleGuard",
        kda_pact_value::Guard::DefPact(_) => "DefPactGuard",
      };
      let json: Value = serde_json::from_str(&value.to_stable_json()).unwrap_or(Value::Null);
      let mut shown = inspected_json(&json);
      shown["tag"] = Value::from(tag);
      shown
    },
    PactValue::ModRef(_) => json!({ "kind": "other", "text": value.render_show(), "type": "module reference" }),
    PactValue::CapToken(_) => json!({ "kind": "other", "text": value.render_show(), "type": "capability" }),
    PactValue::Table(_) => json!({ "kind": "other", "text": value.render_show(), "type": "table" }),
  }
}

/// A guard's stable JSON as a value inspector draws it.
fn inspected_json(json: &Value) -> Value {
  match json {
    Value::String(s) => json!({ "kind": "string", "value": s }),
    Value::Number(n) if n.is_i64() || n.is_u64() => json!({ "kind": "integer", "value": n.to_string() }),
    Value::Number(n) => json!({ "kind": "decimal", "value": n.to_string() }),
    Value::Bool(b) => json!({ "kind": "boolean", "value": b }),
    Value::Null => json!({ "kind": "null" }),
    Value::Array(items) => json!({ "kind": "list", "items": items.iter().map(inspected_json).collect::<Vec<_>>() }),
    Value::Object(fields) => json!({
      "kind": "object",
      "entries": fields
        .iter()
        .map(|(k, v)| json!({ "key": k, "value": inspected_json(v) }))
        .collect::<Vec<_>>(),
    }),
  }
}

/// An argument as typed in a form, read as a value of `ty`.
fn typed(ty: Option<&Type>, text: &str) -> std::result::Result<PactValue, String> {
  let value = match ty {
    Some(Type::Prim(PrimType::String)) => PactValue::String(text.into()),
    Some(Type::Prim(PrimType::Integer)) => match parse_num_literal(text.trim()) {
      Some(NumLiteral::Integer(i)) => PactValue::Integer(i),
      _ => return Err(format!("{text:?} is not an integer")),
    },
    Some(Type::Prim(PrimType::Decimal)) => match parse_num_literal(text.trim()) {
      Some(NumLiteral::Integer(i)) => PactValue::Decimal(Decimal::from_integer(i)),
      Some(NumLiteral::Decimal(d)) => PactValue::Decimal(d),
      None => return Err(format!("{text:?} is not a decimal")),
    },
    Some(Type::Prim(PrimType::Bool)) => match text.trim() {
      "true" => PactValue::Bool(true),
      "false" => PactValue::Bool(false),
      _ => return Err(format!("{text:?} is neither true nor false")),
    },
    Some(Type::Prim(PrimType::Time)) => {
      let trimmed = text.trim();
      let parsed = Time::parse("%Y-%m-%dT%H:%M:%S%QZ", trimmed)
        .or_else(|| Time::parse("%Y-%m-%dT%H:%M:%S%Q%z", trimmed))
        .ok_or_else(|| format!("{text:?} is not a time such as 2024-01-01T00:00:00Z"))?;
      PactValue::Time(parsed)
    },
    _ => {
      let json = Json::parse(text).ok_or_else(|| format!("{text:?} is not JSON"))?;
      PactValue::from_json(&json).ok_or_else(|| format!("{text:?} is not a Pact value"))?
    },
  };
  Ok(value)
}

/// A value in Pact's JSON, which `read-msg` and a request's capabilities
/// read back exactly.
fn json_of(value: &PactValue) -> std::result::Result<Value, String> {
  serde_json::from_str(&value.to_stable_json()).map_err(|e| e.to_string())
}

/// A result as Pact shows it: the value or the error, each event, and
/// where it landed.
fn shown(result: &CommandResult) -> Value {
  let (value, inspect, error) = match &result.result {
    PactResult::Success(v) => (Some(v.render_show()), Some(inspected(v)), None),
    PactResult::Failure(e) => (None, None, Some(e.message.clone())),
  };
  let events: Vec<Value> = result
    .events
    .iter()
    .map(|e| {
      json!({
        "name": format!("{}.{}", e.module, e.name),
        "params": e.params.iter().map(PactValue::render_show).collect::<Vec<_>>(),
        "inspected": e.params.iter().map(inspected).collect::<Vec<_>>(),
      })
    })
    .collect();
  let block_height = result.meta_data.as_ref().and_then(|m| match m.get("blockHeight") {
    Some(Json::Number(n)) => n.parse::<u64>().ok(),
    _ => None,
  });
  json!({
    "value": value,
    "inspected": inspect,
    "error": error,
    "events": events,
    "gas": result.gas,
    "requestKey": result.req_key.to_text(),
    "blockHeight": block_height,
  })
}

/// `ns.name` or `name` as a module's name.
fn module_name(name: &str) -> ModuleName {
  match name.rsplit_once('.') {
    Some((ns, n)) => ModuleName::new(n, Some(NamespaceName(ns.into()))),
    None => ModuleName::new(name, None),
  }
}

/// A module's surface: the editor's outline of its code, the checker's
/// inferred types, and what lowering knows of it, read against the modules
/// its chain holds.
fn surface(name: &str, hash: &str, code: &str, host: &TargetModules) -> std::result::Result<Js, String> {
  let namespace = name.rsplit_once('.').map(|(ns, _)| ns);
  let outline = kda_pact_lsp::outline(code, namespace)
    .into_iter()
    .next()
    .ok_or_else(|| format!("the code of {name} holds no module"))?;
  let ns = namespace.map(|n| NamespaceName(n.into()));
  let analysis = check::analyze_in("module.pact", code, host, ns.as_ref());
  let interface = analysis
    .modules
    .into_iter()
    .find(|m| m.data.name().to_string() == name)
    .map(|m| m.interface);
  let governance = interface.as_ref().and_then(|i| i.governance.as_ref()).map(|g| match g {
    Governance::KeySet(k) => json!({ "keyset": k.to_string() }),
    Governance::Capability(c) => json!({ "capability": c.to_string() }),
  });
  let imports: Vec<String> = interface
    .as_ref()
    .map(|i| i.imports.iter().map(ToString::to_string).collect())
    .unwrap_or_default();
  let defs: Vec<Value> = outline
    .defs
    .iter()
    .map(|d| {
      let member = interface.as_ref().and_then(|i| i.member(&d.name));
      let params = member
        .and_then(Member::callable)
        .map(|c| c.params.as_slice())
        .unwrap_or_default();
      let meta = match member.map(|m| &m.kind) {
        Some(MemberKind::Capability { meta, .. }) => capability_meta(meta),
        _ => d.meta.clone(),
      };
      json!({
        "name": d.name,
        "kind": d.kind,
        "head": d.head,
        "params": d
          .params
          .iter()
          .enumerate()
          .map(|(i, (n, t))| {
            let ty = params.get(i).map(|p| &p.ty);
            json!({
              "name": n,
              "type": t,
              "inferred": ty.and_then(|t| t.inferred.as_ref()).map(ToString::to_string),
              "schema": type_schema(ty.and_then(Typed::get)),
            })
          })
          .collect::<Vec<_>>(),
        "type": d.ty,
        "inferred": member.and_then(kda_pact_lsp::member_type),
        "signature": member.and_then(kda_pact_lsp::member_signature),
        "docs": member.and_then(|m| m.docs.clone()).or_else(|| d.docs.clone()),
        "meta": meta,
        "requires": d.requires,
        "acquires": d.acquires,
        "writes": d.writes,
        "line": d.line,
      })
    })
    .collect();
  Ok(js_json::from_value(&json!({
    "name": name,
    "interface": outline.interface,
    "hash": hash,
    "docs": interface.as_ref().and_then(|i| i.docs.clone()).or(outline.docs),
    "governance": governance,
    "implements": outline.implements,
    "uses": imports,
    "checked": interface.is_some(),
    "defs": defs,
  })))
}

/// A capability's metadata as written: `@managed amount TRANSFER-mgr`,
/// `@managed`, `@event`; none for a plain one.
fn capability_meta(meta: &CapabilityMeta) -> Option<String> {
  match meta {
    CapabilityMeta::Plain => None,
    CapabilityMeta::Event => Some("@event".to_owned()),
    CapabilityMeta::ManagedAuto => Some("@managed".to_owned()),
    CapabilityMeta::Managed { param, manager, .. } => Some(match manager {
      Some(manager) => format!("@managed {param} {manager}"),
      None => format!("@managed {param}"),
    }),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::runtime::{build_command, sign_with_key};

  const SECRET: [u8; 32] = [3; 32];

  fn command(code: &str) -> Js {
    let public = kda_pact_crypto::encode_base16(&kda_pact_crypto::ed25519_public_key(&SECRET));
    build_command(
      &Js::object([
        ("networkId", Js::string("development")),
        ("code", Js::string(code)),
        (
          "signers",
          Js::Array(vec![Js::object([
            ("publicKey", Js::string(public)),
            ("caps", Js::Array(Vec::new())),
          ])]),
        ),
        ("meta", Js::object([("chainId", Js::string("0"))])),
      ]),
      &Js::Number(0.0),
    )
    .unwrap()
  }

  fn asked(commands: &[&Js]) -> Asked {
    commands
      .iter()
      .map(|c| {
        let data = read_command(c, "c").unwrap();
        let keys = data.sigs.iter().map(|(k, _)| k.clone()).collect();
        (data, keys)
      })
      .collect()
  }

  fn answer(commands: Vec<Js>) -> Js {
    Js::object([("ok", Js::Bool(true)), ("commands", Js::Array(commands))])
  }

  #[test]
  fn a_wallets_commands_give_each_step_its_verified_signatures() {
    let (one, two) = (command("(+ 1 2)"), command("(+ 3 4)"));
    let asked = asked(&[&one, &two]);
    let secret = Js::String(kda_pact_crypto::encode_base16(&SECRET));
    let (signed_one, signed_two) = (
      sign_with_key(&one, &secret).unwrap(),
      sign_with_key(&two, &secret).unwrap(),
    );

    let got = signatures(&asked, &answer(vec![signed_one.clone(), signed_two.clone()]));
    assert!(got.iter().all(|r| r.as_ref().is_ok_and(|s| s.len() == 1)), "{got:?}");

    let swapped = signatures(&asked, &answer(vec![signed_two, signed_one.clone()]));
    assert!(
      swapped
        .iter()
        .all(|r| r.as_ref().is_err_and(|e| e.contains("another command")))
    );

    let unsigned = signatures(&asked, &answer(vec![signed_one.clone(), two.clone()]));
    assert!(unsigned[0].is_ok());
    assert!(unsigned[1].as_ref().is_err_and(|e| e.contains("did not sign")));

    let short = signatures(&asked, &answer(vec![signed_one]));
    assert!(
      short
        .iter()
        .all(|r| r.as_ref().is_err_and(|e| e.contains("1 commands for 2")))
    );

    let refused = Js::object([("ok", Js::Bool(false)), ("error", Js::string("declined"))]);
    assert!(
      signatures(&asked, &refused)
        .iter()
        .all(|r| r.as_ref().is_err_and(|e| e == "declined"))
    );
  }

  #[test]
  fn a_signed_command_reads_back_with_its_signers_keys() {
    let signed = sign_with_key(
      &command("(+ 1 2)"),
      &Js::String(kda_pact_crypto::encode_base16(&SECRET)),
    )
    .unwrap();
    let data = read_command(&signed, "signed").unwrap();
    let js = command_of(&data.command().unwrap()).unwrap();
    assert_eq!(js, signed);
  }
}

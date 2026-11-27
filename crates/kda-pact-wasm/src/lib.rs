//! The toolchain behind a browser playground, through `wasm-bindgen`: a
//! REPL session over files the page supplies, the static check, the
//! formatter, the builtin documentation, and the language server driven
//! one JSON-RPC message at a time.
//!
//! Structured results cross to JavaScript as JSON text, which keeps the
//! boundary to strings and lets native tests call the same functions.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use kda_pact_api::{ApiRequest, Command, LocalOptions, ModuleDescription, PactResult, SigData, add_sigs};
use kda_pact_crypto::PactHash;
use kda_pact_fmt::FormatOptions;
use kda_pact_ir::{Governance, ModuleData, Span};
use kda_pact_lsp::{Message, Session};
use kda_pact_network::genesis::ACCOUNTS;
use kda_pact_network::{ChainGraph, ChainId, ChainwebVersion, LocalResult, Mining, Network, NetworkConfig, prelude};
use kda_pact_project::{
  DevAccount, Journal, KeyRing, LocalNetwork, NetworkKind, Plan, PlanInput, PlanOptions, ProjectFiles, TargetModules,
  chain_modules, deploy_in_process, dev_accounts, plan_in_process,
};
use kda_pact_repl::check::{self, DiagnosticKind, Severity};
use kda_pact_repl::files::{Files, Memory};
use kda_pact_repl::select::{TestSelector, select};
use kda_pact_repl::{Capture, Channel, Repl, ReplConfig, ReplError, TestOutcome};
use kda_pact_syntax::Entry;
use kda_pact_value::{ModuleName, NamespaceName, PactValue, TableName, Time};
use serde_json::{Value, json};
use wasm_bindgen::prelude::wasm_bindgen;

fn span_json(span: &Span) -> Value {
  json!({
    "source": span.source.as_str(),
    "start": { "line": span.start.line, "col": span.start.col },
    "end": { "line": span.end.line, "col": span.end.col },
  })
}

/// A REPL session over a set of files held in memory. A script run
/// replaces the session's database as `pact FILE` does; evaluated forms
/// then run against what the script left, as at the prompt.
#[wasm_bindgen]
pub struct Playground {
  files: Memory,
  repl: Repl,
  capture: Capture,
  /// Lines of `capture` already returned.
  seen: usize,
  /// The in-browser network deploys go to, with its journal.
  devnet: Option<Devnet>,
}

impl Default for Playground {
  fn default() -> Self {
    Self::new()
  }
}

#[wasm_bindgen]
impl Playground {
  #[wasm_bindgen(constructor)]
  #[must_use]
  pub fn new() -> Self {
    let files = Memory::default();
    let capture = Capture::default();
    let repl = Repl::new(config(&files), capture.clone());
    Self {
      files,
      repl,
      capture,
      seen: 0,
      devnet: None,
    }
  }

  /// Adds or replaces the file at `path`, which `load` and the check read.
  #[wasm_bindgen(js_name = setFile)]
  pub fn set_file(&self, path: &str, text: &str) {
    self.files.insert(path, text);
  }

  #[wasm_bindgen(js_name = removeFile)]
  pub fn remove_file(&self, path: &str) {
    self.files.remove(path);
  }

  /// The paths of the files, as JSON.
  #[must_use]
  pub fn files(&self) -> String {
    Value::from(self.files.paths()).to_string()
  }

  /// Deploys the files' project (their `pact.toml`) to an in-browser
  /// network of its local network's chains, kept between calls as `pact
  /// dev` keeps its network, with the engine `pact deploy` runs: the report
  /// as JSON (`namespace`, `ok`, `outcomes`), or `{"error": ...}`.
  pub fn deploy(&mut self) -> String {
    let files = self.contents();
    match deploy(&mut self.devnet, &files) {
      Ok(report) => report,
      Err(e) => json!({ "error": e }).to_string(),
    }
  }

  /// The in-browser network's development accounts, as `pact dev` prints
  /// them: JSON `accounts` (`name`, `account`, `public`, `secret`), the
  /// network's `chains`, and the `project` whose local network it is, or
  /// `null` when the files have none and the network is the default.
  #[wasm_bindgen(js_name = devAccounts)]
  pub fn dev_accounts(&mut self) -> String {
    let accounts: Vec<Value> = self
      .dev_keys()
      .iter()
      .map(|a| json!({ "name": a.name, "account": a.account, "public": a.public, "secret": a.secret }))
      .collect();
    let files = self.contents();
    let project = ProjectFiles::from_memory(&files)
      .ok()
      .filter(|p| local_network(p).is_ok())
      .and_then(|p| p.manifest.project.map(|c| c.name));
    answer(self.network().map(|devnet| {
      let chains: Vec<u32> = devnet.network.chains().iter().map(|c| c.id().0).collect();
      json!({ "accounts": accounts, "chains": chains, "project": project }).to_string()
    }))
  }

  /// The dry run of the files' project: what each step would do on each
  /// chain of the in-browser network, as `pact deploy --dry-run --json`
  /// reports it, with nothing sent.
  pub fn plan(&mut self) -> String {
    let files = self.contents();
    match plan(&mut self.devnet, &files) {
      Ok(report) => report,
      Err(e) => json!({ "error": e }).to_string(),
    }
  }

  /// Starts the in-browser network over: a fresh genesis, nothing deployed.
  #[wasm_bindgen(js_name = resetNetwork)]
  pub fn reset_network(&mut self) {
    self.devnet = None;
  }

  /// `/local` on the in-browser network: `request` is a request as `pact
  /// -a` reads it (`code`, `data`, `publicMeta` with `chainId`, `signers`
  /// with their `caps`), run with signatures unchecked, or as a preflight
  /// when `preflight`. The command result as JSON, or `{"error": ...}`.
  pub fn local(&mut self, request: &str, preflight: bool) -> String {
    answer(self.request(request, false).and_then(|(devnet, chain, command)| {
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
        LocalResult::Legacy(r) | LocalResult::Preflight(r) => Ok(r.to_json()),
        LocalResult::MetadataFailure(errors) => Err(format!("Metadata validation failed: {}", errors.join(", "))),
      }
    }))
  }

  /// `/send` on the in-browser network, then a block mined and the result
  /// polled: as [`local`](Self::local), with each signer's signature made
  /// with the development account key it names, as `pact add-sig` would.
  pub fn send(&mut self, request: &str) -> String {
    answer(self.request(request, true).and_then(|(devnet, chain, command)| {
      let keys = devnet
        .network
        .submit_batch(chain, std::slice::from_ref(&command))
        .map_err(|e| e.to_string())?;
      devnet.network.mine().map_err(|e| e.to_string())?;
      keys
        .first()
        .and_then(|key| devnet.network.poll_confirmed(chain, key, 0))
        .map(|r| r.to_json())
        .ok_or_else(|| "the command was not in the block".to_owned())
    }))
  }

  /// The results of earlier sends with these request keys on `chain`, as
  /// `/poll` answers: JSON keyed by request key.
  pub fn poll(&mut self, chain: u32, keys: &str) -> String {
    let wanted: Vec<String> = serde_json::from_str(keys).unwrap_or_default();
    answer(self.network().map(|devnet| {
      let found: serde_json::Map<String, Value> = wanted
        .iter()
        .filter_map(|text| {
          let key = PactHash::parse(text)?;
          let result = devnet.network.poll_confirmed(ChainId(chain), &key, 0)?;
          Some((text.clone(), serde_json::from_str(&result.to_json()).ok()?))
        })
        .collect();
      Value::Object(found).to_string()
    }))
  }

  /// The modules and interfaces on `chain`, as `(list-modules)` names them:
  /// JSON `modules`, or `{"error": ...}`.
  pub fn modules(&mut self, chain: u32) -> String {
    answer(self.read(chain, "(list-modules)").and_then(|result| {
      match &result {
        PactResult::Success(PactValue::List(names)) => Ok(
          json!({
            "modules": names.iter().filter_map(|n| match n {
              PactValue::String(s) => Some(s.to_string()),
              _ => None,
            }).collect::<Vec<_>>(),
          })
          .to_string(),
        ),
        PactResult::Success(v) => Err(format!("list-modules gave {}", v.render_show())),
        PactResult::Failure(e) => Err(e.message.clone()),
      }
    }))
  }

  /// `(describe-module NAME)` on `chain`: JSON `name`, `hash` and `code`,
  /// `{"absent": true}` where the chain has no such module, or
  /// `{"error": ...}`.
  pub fn describe(&mut self, chain: u32, name: &str) -> String {
    answer(self.describe_on(chain, name).map(|found| match found {
      Some(d) => json!({ "name": name, "hash": d.hash, "code": d.code }).to_string(),
      None => json!({ "absent": true }).to_string(),
    }))
  }

  /// What the module `name` on `chain` offers: its outline as the editor
  /// reads its code (each definition's head, parameters, declared types,
  /// docs, `@managed` or `@event`, what it requires), each definition's
  /// type as the checker infers it, and the module's hash, governance,
  /// interfaces and the modules it uses, as JSON.
  pub fn surface(&mut self, chain: u32, name: &str) -> String {
    answer(self.describe_on(chain, name).and_then(|found| {
      let described = found.ok_or_else(|| format!("chain {chain} has no module {name}"))?;
      let devnet = self.network()?;
      let host = chain_modules(
        &mut devnet.network,
        ChainId(chain),
        TargetModules::development(&prelude())?,
      )?;
      surface(name, &described.hash, &described.code, &host)
    }))
  }

  /// The rows of `module`'s table `table` on `chain`, read from the chain's
  /// own database as an explorer reads it (Pact keeps tables from code
  /// outside their module), a page of `limit` keys from `offset`: JSON
  /// `total` and `rows`, each its `key` and every field's value as `show`
  /// renders it.
  pub fn rows(&mut self, chain: u32, module: &str, table: &str, offset: usize, limit: usize) -> String {
    answer(self.network().and_then(|devnet| {
      let cid = ChainId(chain);
      let chain = devnet
        .network
        .chain_mut(cid)
        .ok_or_else(|| format!("the network has no chain {}", cid.0))?;
      let db = chain.state_mut().db();
      let name = TableName {
        name: table.into(),
        module: module_name(module),
      };
      let keys = db.keys(&name).map_err(|e| format!("{e:?}"))?;
      let mut rows = Vec::new();
      for key in keys.iter().skip(offset).take(limit) {
        let Some(row) = db.read_row(&name, key).map_err(|e| format!("{e:?}"))? else {
          continue;
        };
        let fields: serde_json::Map<String, Value> = row
          .iter()
          .map(|(field, value)| (field.0.to_string(), Value::from(value.render_show())))
          .collect();
        rows.push(json!({ "key": key.to_string(), "fields": fields }));
      }
      Ok(json!({ "total": keys.len(), "rows": rows }).to_string())
    }))
  }

  /// The network, made for the files' local network (or a Petersen graph
  /// when there is none) and kept while its chain graph stays the same.
  fn network(&mut self) -> Result<&mut Devnet, String> {
    let files = self.contents();
    let graph = ProjectFiles::from_memory(&files)
      .ok()
      .and_then(|project| local_network(&project).ok().map(|(_, _, local)| local.chains.clone()));
    if graph.is_none() && self.devnet.is_some() {
      return self.devnet.as_mut().ok_or_else(|| "no network".to_owned());
    }
    ensure(&mut self.devnet, &graph.unwrap_or_else(ChainGraph::petersen))
  }

  /// `request` as the command for its chain, unsigned for `/local` and
  /// signed with development keys for `/send`.
  fn request(&mut self, request: &str, signed: bool) -> Result<(&mut Devnet, ChainId, Command), String> {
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
    let keys = if signed { self.dev_keys() } else { Vec::new() };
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
    let command = if req.signers.is_none() {
      req.signed_command(nowhere, now).map_err(|e| e.to_string())?
    } else {
      let unsigned = SigData::from_yaml(&req.unsigned_sig_data(nowhere, now).map_err(|e| e.to_string())?)?;
      if signed {
        let mut secrets = Vec::new();
        for (public, _) in &unsigned.sigs {
          let key = keys
            .iter()
            .find(|a| a.public == *public)
            .and_then(|a| a.key().secret)
            .ok_or_else(|| {
              format!("no development key for {public}: the playground signs with development accounts")
            })?;
          secrets.push(key);
        }
        Command::from_json(add_sigs(unsigned, &secrets, true)?).map_err(|e| e.to_string())?
      } else {
        Command::new(unsigned.cmd.ok_or("the signature data has no command")?, Vec::new())
      }
    };
    Ok((devnet, chain, command))
  }

  /// A read of `code` on `chain` through `/local`: its result.
  fn read(&mut self, chain: u32, code: &str) -> Result<PactResult, String> {
    // Chainweb's per-transaction most: a `/local` without preflight buys no
    // gas, so a read's limit costs nothing.
    let request = json!({
      "code": code,
      "publicMeta": { "chainId": chain.to_string(), "gasLimit": 150_000 },
    })
    .to_string();
    let (devnet, chain, command) = self.request(&request, false)?;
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
    }
  }

  fn describe_on(&mut self, chain: u32, name: &str) -> Result<Option<ModuleDescription>, String> {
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

  /// Starts a fresh session; the files stay.
  pub fn reset(&mut self) {
    self.capture = Capture::default();
    self.seen = 0;
    self.repl = Repl::new(config(&self.files), self.capture.clone());
  }

  /// Runs the script at `path` from an empty database, as `pact FILE`.
  /// Returns a [run result](Self::eval) whose `tests` are the script's.
  #[wasm_bindgen(js_name = runScript)]
  pub fn run_script(&mut self, path: &str) -> String {
    let before = self.repl.results().len();
    let result = self.repl.run_file(path);
    self.finish(&result, before)
  }

  /// Runs the script at `path` as [`runScript`](Self::run_script) does,
  /// but only through the transaction or expectation around the
  /// zero-based `line`, the forms before it as setup: what a Run lens on
  /// that unit asks for. `tests` are that unit's alone.
  #[wasm_bindgen(js_name = runUnit)]
  pub fn run_unit(&mut self, path: &str, line: u32) -> String {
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
        return json!({ "ok": false, "output": [], "error": error, "errorSpan": null, "tests": [] }).to_string();
      },
    };
    let before = self.repl.results().len();
    let result = self.repl.run_file_until(path, unit.bytes.end);
    self.finish_within(&result, before, Some(&unit.span))
  }

  /// Evaluates `code` in the session, as typed at the prompt. Returns
  /// JSON: `ok`, the `output` lines (`channel` `print` or `trace`, `text`,
  /// `span`), the rendered `error` and its `errorSpan`, and the `tests`
  /// this call recorded (`name`, `passed`, `message`, `span`).
  pub fn eval(&mut self, code: &str) -> String {
    let before = self.repl.results().len();
    let result = self.repl.eval(code);
    self.finish(&result, before)
  }

  /// The static check of the file at `path` (or of `text` under that
  /// name): every syntax, lowering and type error, as JSON diagnostics
  /// with `severity`, `kind`, `message` and `span`.
  #[must_use]
  pub fn check(&self, path: &str, text: &str) -> String {
    let analysis = check::analyze(path, text, &FileHost(&self.files));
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
    Value::from(diagnostics).to_string()
  }

  fn finish(&mut self, result: &Result<(), ReplError>, before: usize) -> String {
    self.finish_within(result, before, None)
  }

  /// As [`finish`](Self::finish), keeping only the tests inside `within`.
  fn finish_within(&mut self, result: &Result<(), ReplError>, before: usize, within: Option<&Span>) -> String {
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
    json!({
      "ok": result.is_ok(),
      "output": output,
      "error": error,
      "errorSpan": error_span,
      "tests": tests,
    })
    .to_string()
  }
}

fn config(files: &Memory) -> ReplConfig {
  ReplConfig {
    files: Arc::new(files.clone()),
    ..ReplConfig::default()
  }
}

/// The check's view of the playground: its files, and no deployed modules.
struct FileHost<'a>(&'a Memory);

impl check::Host for FileHost<'_> {
  fn module(&self, _: &ModuleName) -> Option<ModuleData> {
    None
  }

  fn read(&self, path: &str) -> Option<Arc<str>> {
    self.0.read(path).ok().map(Arc::from)
  }
}

/// The tests of the script `text`: each `expect` and transaction a
/// runner can select, as JSON with `path` (its name, if any), `kind`
/// and `span`.
#[wasm_bindgen(js_name = listTests)]
#[must_use]
pub fn list_tests(path: &str, text: &str) -> String {
  let units: Vec<Value> = kda_pact_repl::select::list_tests(path, text)
    .iter()
    .map(|u| {
      json!({
        "path": u.path,
        "kind": format!("{:?}", u.kind),
        "span": span_json(&u.span),
      })
    })
    .collect();
  Value::from(units).to_string()
}

/// Formats `text`, a `.repl` script when `repl` and transaction code
/// otherwise, to `width` columns. Returns JSON: `text`, or `error` with
/// its zero-based `line` and `col`.
#[wasm_bindgen]
#[must_use]
pub fn format(text: &str, repl: bool, width: usize) -> String {
  let options = FormatOptions {
    width,
    entry: if repl { Entry::Repl } else { Entry::Program },
  };
  match kda_pact_fmt::format(text, &options) {
    Ok(text) => json!({ "text": text }).to_string(),
    Err(e) => json!({ "error": e.message, "line": e.line, "col": e.col }).to_string(),
  }
}

/// The modules and interfaces `text` defines, as the language server reads
/// them: JSON `[{name, interface, governance, implements, defs}]`, each
/// definition's `name`, `kind`, `head` and zero-based `line`.
#[wasm_bindgen]
#[must_use]
pub fn outline(text: &str) -> String {
  let modules: Vec<Value> = kda_pact_lsp::outline(text, None)
    .iter()
    .map(|m| {
      json!({
        "name": m.name,
        "interface": m.interface,
        "governance": m.governance,
        "implements": m.implements,
        "defs": m.defs.iter().map(|d| json!({ "name": d.name, "kind": d.kind, "head": d.head, "line": d.line })).collect::<Vec<_>>(),
      })
    })
    .collect();
  Value::from(modules).to_string()
}

/// The files `pact new NAME` writes, as JSON `[{path, contents}]`, or
/// `{"error": ...}` for a name a project cannot have.
#[wasm_bindgen]
#[must_use]
pub fn scaffold(name: &str) -> String {
  match kda_pact_project::scaffold(name) {
    Ok(files) => Value::from(
      files
        .into_iter()
        .map(|f| json!({ "path": f.path, "contents": f.contents }))
        .collect::<Vec<_>>(),
    )
    .to_string(),
    Err(e) => json!({ "error": e.to_string() }).to_string(),
  }
}

/// Whether `code` is unfinished input the prompt would wait on.
#[wasm_bindgen(js_name = isIncomplete)]
#[must_use]
pub fn is_incomplete(code: &str) -> bool {
  kda_pact_repl::is_incomplete(code)
}

/// The reference's documentation page for the native `name`, in markdown.
#[wasm_bindgen(js_name = builtinDoc)]
#[must_use]
pub fn builtin_doc(name: &str) -> Option<String> {
  kda_pact_lsp::builtin_doc(name).map(str::to_owned)
}

/// Every documentation page as JSON `[name, category]` pairs.
#[wasm_bindgen(js_name = builtinPages)]
#[must_use]
pub fn builtin_pages() -> String {
  let pages: Vec<Value> = kda_pact_lsp::builtin_pages()
    .map(|(name, category)| json!([name, category]))
    .collect();
  Value::from(pages).to_string()
}

/// A fresh ed25519 key pair from the browser's random source, as JSON
/// `public` and `secret` in base16, or `error`.
#[wasm_bindgen]
#[must_use]
pub fn keygen() -> String {
  match kda_pact_crypto::generate_ed25519_keypair() {
    Ok(k) => json!({
      "public": kda_pact_crypto::encode_base16(&k.public),
      "secret": kda_pact_crypto::encode_base16(&k.secret),
    })
    .to_string(),
    Err(e) => json!({ "error": e.to_string() }).to_string(),
  }
}

static LAST_PANIC: Mutex<Option<String>> = Mutex::new(None);

/// A panic aborts the instance; its message waits here for
/// [`take_panic`], which the page calls when a call traps.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(start)]
fn start() {
  std::panic::set_hook(Box::new(|info| {
    let message = info.payload_as_str().unwrap_or("panic").to_owned();
    *LAST_PANIC.lock().unwrap_or_else(PoisonError::into_inner) = Some(message);
  }));
}

/// The message of the panic that aborted the last call, once.
#[wasm_bindgen(js_name = takePanic)]
#[must_use]
pub fn take_panic() -> Option<String> {
  LAST_PANIC.lock().unwrap_or_else(PoisonError::into_inner).take()
}

#[wasm_bindgen]
#[must_use]
pub fn version() -> String {
  env!("CARGO_PKG_VERSION").to_owned()
}

/// The language server, driven one JSON-RPC message at a time, for a
/// client in the page talking to it in a worker.
#[wasm_bindgen]
pub struct LanguageServer {
  session: Session,
}

impl Default for LanguageServer {
  fn default() -> Self {
    Self::new()
  }
}

#[wasm_bindgen]
impl LanguageServer {
  #[wasm_bindgen(constructor)]
  #[must_use]
  pub fn new() -> Self {
    Self {
      session: Session::new(),
    }
  }

  /// Handles one message (its JSON text) and returns the messages for the
  /// client as a JSON array. A malformed message is dropped.
  pub fn handle(&mut self, message: &str) -> String {
    if let Ok(message) = serde_json::from_str::<Message>(message) {
      self.session.handle(message);
    }
    self.drain()
  }

  /// Checks the open documents after edits pause and returns the
  /// diagnostics to publish, as [`handle`](Self::handle) returns messages.
  pub fn idle(&mut self) -> String {
    self.session.idle();
    self.drain()
  }

  fn drain(&mut self) -> String {
    let messages: Vec<Value> = self
      .session
      .drain()
      .into_iter()
      .filter_map(|m| serde_json::to_value(m).ok())
      .collect();
    Value::from(messages).to_string()
  }
}

/// An in-browser network and the journal of what was deployed to it.
struct Devnet {
  graph: String,
  network: Network,
  journal: Journal,
}

/// The manifest's first local network: its name, its definition and its
/// local settings.
fn local_network(project: &ProjectFiles) -> Result<(&String, &kda_pact_project::Network, &LocalNetwork), String> {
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

/// The network over `graph`: the one held when its graph is the same, a
/// fresh development network otherwise.
fn ensure<'d>(devnet: &'d mut Option<Devnet>, graph: &ChainGraph) -> Result<&'d mut Devnet, String> {
  if devnet.as_ref().is_none_or(|d| d.graph != graph.name()) {
    let network = Network::new(NetworkConfig {
      version: ChainwebVersion {
        name: "development".to_owned(),
        ..ChainwebVersion::development_with(graph.clone())
      },
      mining: Mining::Manual,
      packages: prelude(),
      ..NetworkConfig::development()
    })
    .map_err(|e| e.to_string())?;
    *devnet = Some(Devnet {
      graph: graph.name().to_owned(),
      network,
      journal: Journal::default(),
    });
  }
  devnet.as_mut().ok_or_else(|| "no network".to_owned())
}

/// `{"error": ...}` for a failure, the answer as it is otherwise.
fn answer(result: Result<String, String>) -> String {
  result.unwrap_or_else(|e| json!({ "error": e }).to_string())
}

fn deploy(devnet: &mut Option<Devnet>, files: &BTreeMap<String, String>) -> Result<String, String> {
  let (devnet, project, name, keys) = prepare(devnet, files)?;
  let plan = build_plan(&project, &name, &keys)?;
  let (report, records) = deploy_in_process(&mut devnet.network, plan, devnet.journal.clone(), &keys);
  devnet.journal.records.extend(records);
  Ok(report.to_json())
}

fn plan(devnet: &mut Option<Devnet>, files: &BTreeMap<String, String>) -> Result<String, String> {
  let (devnet, project, name, keys) = prepare(devnet, files)?;
  let plan = build_plan(&project, &name, &keys)?;
  Ok(plan_in_process(&mut devnet.network, plan, devnet.journal.clone(), &keys).to_json())
}

/// The project in `files`, its local network's name, the network over its
/// chain graph, and the keys its signers and development accounts hold.
fn prepare<'d>(
  devnet: &'d mut Option<Devnet>,
  files: &BTreeMap<String, String>,
) -> Result<(&'d mut Devnet, ProjectFiles, String, KeyRing), String> {
  let project = ProjectFiles::from_memory(files).map_err(|e| e.to_string())?;
  let (name, net, local) = local_network(&project)?;
  let name = name.clone();
  let devnet = ensure(devnet, &local.chains.clone())?;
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

fn build_plan(project: &ProjectFiles, network: &str, keys: &KeyRing) -> Result<Plan, String> {
  let input = PlanInput {
    target: TargetModules::development(&prelude())?,
    dependencies: Vec::new(),
  };
  Plan::build(project, network, keys, PlanOptions::default(), input).map_err(|e| e.to_string())
}

/// A module's surface: the editor's outline of its code, the checker's
/// inferred types, and what lowering knows of it, read against the modules
/// its chain holds.
/// `ns.name` or `name` as a module's name.
fn module_name(name: &str) -> ModuleName {
  match name.rsplit_once('.') {
    Some((ns, n)) => ModuleName::new(n, Some(NamespaceName(ns.into()))),
    None => ModuleName::new(name, None),
  }
}

fn surface(name: &str, hash: &str, code: &str, host: &TargetModules) -> Result<String, String> {
  let namespace = name.rsplit_once('.').map(|(ns, _)| ns);
  let outline = kda_pact_lsp::outline(code, namespace)
    .into_iter()
    .next()
    .ok_or_else(|| format!("the code of {name} holds no module"))?;
  let ns = namespace.map(|n| NamespaceName(n.into()));
  let analysis = check::analyze_in("module.pact", code, host, ns.as_ref());
  let analyzed = analysis.modules.into_iter().find(|m| m.data.name().to_string() == name);
  let inferred = |def: &str| -> Option<String> {
    analyzed
      .as_ref()?
      .signatures
      .iter()
      .find(|s| &*s.name == def)
      .map(|s| s.ty.clone())
  };
  let (governance, imports) = match analyzed.as_ref().map(|m| &m.data) {
    Some(ModuleData::Module(m)) => (
      Some(match &m.governance {
        Governance::KeySet(k) => json!({ "keyset": k.to_string() }),
        Governance::Capability(c) => json!({ "capability": c.to_string() }),
      }),
      m.imports.iter().map(|i| i.module.to_string()).collect::<Vec<_>>(),
    ),
    Some(ModuleData::Interface(i)) => (None, i.imports.iter().map(|i| i.module.to_string()).collect()),
    None => (None, Vec::new()),
  };
  let defs: Vec<Value> = outline
    .defs
    .iter()
    .map(|d| {
      json!({
        "name": d.name,
        "kind": d.kind,
        "head": d.head,
        "params": d.params.iter().map(|(n, t)| json!({ "name": n, "type": t })).collect::<Vec<_>>(),
        "type": d.ty,
        "inferred": inferred(&d.name),
        "docs": d.docs,
        "meta": d.meta,
        "requires": d.requires,
        "line": d.line,
      })
    })
    .collect();
  Ok(
    json!({
      "name": name,
      "interface": outline.interface,
      "hash": hash,
      "docs": outline.docs,
      "governance": governance,
      "implements": outline.implements,
      "uses": imports,
      "checked": analyzed.is_some(),
      "defs": defs,
    })
    .to_string(),
  )
}

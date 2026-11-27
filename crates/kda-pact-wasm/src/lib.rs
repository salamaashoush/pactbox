//! The toolchain behind a browser playground, through `wasm-bindgen`: a
//! REPL session over files the page supplies, the static check, the
//! formatter, the builtin documentation, and the language server driven
//! one JSON-RPC message at a time.
//!
//! Structured results cross to JavaScript as JSON text, which keeps the
//! boundary to strings and lets native tests call the same functions.

mod wallet;

use wallet::asked_from_request;
pub use wallet::{DevWallet, key_record, seal_key, seal_with};

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};

use kda_pact_accounts::{Answer, Context, Flow, FundSource, Need, Outcome, Step, fund};
use kda_pact_api::{
  ApiRequest, Command, CommandResult, LocalOptions, ModuleDescription, PactResult, Payload, QuicksignDialect,
  QuicksignOutcome, SigData, UserSig, quicksign_request, quicksign_response,
};
use kda_pact_crypto::PactHash;
use kda_pact_fmt::FormatOptions;
use kda_pact_ir::{Governance, ModuleData, Span};
use kda_pact_lsp::{Message, Session};
use kda_pact_network::genesis::ACCOUNTS;
use kda_pact_network::{ChainGraph, ChainId, ChainwebVersion, LocalResult, Mining, Network, NetworkConfig, prelude};
use kda_pact_num::{Decimal, NumLiteral, parse_num_literal};
use kda_pact_project::{
  DevAccount, Halt, Journal, KeyRing, LocalNetwork, NetworkKind, Plan, PlanInput, PlanOptions, ProjectFiles, Record,
  Run, SignerSource, TargetModules, chain_modules, deploy_in_process, dev_accounts, plan_in_process,
};
use kda_pact_repl::check::{self, DiagnosticKind, Severity};
use kda_pact_repl::files::{Files, Memory};
use kda_pact_repl::select::{TestSelector, select};
use kda_pact_repl::{Capture, Channel, Repl, ReplConfig, ReplError, TestOutcome};
use kda_pact_syntax::Entry;
use kda_pact_typecheck::{Callable, CapabilityMeta, Member, MemberKind, Typed};
use kda_pact_value::json::Json;
use kda_pact_value::{ModuleName, NamespaceName, PactValue, PrimType, TableName, Time, Type};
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
  /// A deploy waiting for a wallet's signatures.
  deploying: Option<Deploying>,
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
      deploying: None,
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
  /// `network` names one of the manifest's local networks; `""` is the
  /// first.
  /// Signs with the network's development keys, as `pact dev` deploys; a
  /// deploy signed by a wallet is [`deploy_begin`](Self::deploy_begin).
  pub fn deploy(&mut self, network: &str) -> String {
    let files = self.contents();
    answer(deploy(&mut self.devnet, &files, network))
  }

  /// Starts a deploy that a wallet signs, as [`deploy`](Self::deploy) runs
  /// one, and runs it to its first signature: JSON `progress`, each step's
  /// progress on a chain since the last answer (`step`, `chain`, `status`:
  /// `sending`, `sent`, `done`, `failed`, `refused` or `waiting`, with the
  /// `request-key` or the refusal's `detail`), then either `sign` (the
  /// `step`, `chain`, the `keys` wanted and the quicksign `request` for a
  /// wallet) or `done`, the report. `{"error": ...}` when it cannot start.
  #[wasm_bindgen(js_name = deployBegin)]
  pub fn deploy_begin(&mut self, network: &str) -> String {
    let files = self.contents();
    answer((|| {
      let (devnet, project, name, keys) = prepare(&mut self.devnet, &files, network)?;
      let plan = build_plan(&project, &name, &keys)?;
      self.deploying = Some(Deploying {
        run: Run::new(&devnet.network, plan, devnet.journal.clone(), false),
        asked: None,
      });
      self.deploy_step()
    })())
  }

  /// A wallet's quicksign `response` to the deploy's last `sign`: each
  /// signature verified against the text and key asked for before the
  /// step goes on; a refusal fails the step with the wallet's reason. The
  /// next halt, as [`deploy_begin`](Self::deploy_begin) answers.
  #[wasm_bindgen(js_name = deployAnswer)]
  pub fn deploy_answer(&mut self, response: &str) -> String {
    answer((|| {
      let deploying = self.deploying.as_mut().ok_or("no deploy is waiting for signatures")?;
      let (asked, wanted) = deploying.asked.take().ok_or("the deploy asked for no signatures")?;
      let signatures = match quicksign_response(std::slice::from_ref(&asked), response) {
        Err(e) => Err(e.to_string()),
        Ok(outcomes) => match outcomes.into_iter().next() {
          Some(QuicksignOutcome::Signed(signed)) => wanted
            .iter()
            .map(|key| {
              signed
                .sigs
                .iter()
                .find(|(k, _)| k == key)
                .and_then(|(_, s)| s.as_deref())
                .map(UserSig::parse)
                .ok_or_else(|| format!("the wallet did not sign for {key}"))
            })
            .collect(),
          Some(QuicksignOutcome::Failure(reason)) => Err(reason),
          Some(QuicksignOutcome::NoSig) | None => Err(format!("no wallet holds {}", wanted.join(", "))),
        },
      };
      deploying.run.answer(signatures);
      self.deploy_step()
    })())
  }

  /// What a deploy of the files' project needs settled first: the
  /// manifest's `networks` (`name`, `kind`, `detail`, and whether the
  /// playground can deploy to it, with the `reason` when not), and each
  /// network's `signers` (`name`, the key `source`, and the `public` key
  /// it gives or the `error` saying why it gives none). JSON, or
  /// `{"error": ...}`.
  #[wasm_bindgen(js_name = deploySetup)]
  #[must_use]
  pub fn deploy_setup(&self) -> String {
    answer(deploy_setup(&self.contents()))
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
  /// `network` as [`deploy`](Self::deploy) takes it.
  pub fn plan(&mut self, network: &str) -> String {
    let files = self.contents();
    match plan(&mut self.devnet, &files, network) {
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
    answer(self.run_local(request, preflight).map(|r| r.to_json()))
  }

  /// Sends a command a wallet signed: `request` is the quicksign request
  /// a `build` call made, `response` the wallet's answer to it. Every
  /// signature is verified against the text asked for before the command
  /// goes to `/send`; a block is mined and its result polled. JSON `result`
  /// as `/poll` writes it and `shown` as [`call`](Self::call) answers, or
  /// `{"error": ...}`, the wallet's refusal included.
  pub fn submit(&mut self, request: &str, response: &str) -> String {
    answer(self.submit_signed(request, response).map(|result| {
      let result_json: Value = serde_json::from_str(&result.to_json()).unwrap_or(Value::Null);
      json!({ "result": result_json, "shown": shown(&result) }).to_string()
    }))
  }

  /// A call of a module's function on the in-browser network, built from
  /// the function's declared types (or the checker's inferred ones where a
  /// parameter has none). `request` is JSON: `chain`, `module`,
  /// `function`, `args` (each argument as typed in a form, or `{"pact":
  /// ...}`, an expression written into the code as it is), `mode`
  /// (`read` through `/local` unsigned; `simulate`, a preflight sized as
  /// the signed command will be; or `build`, which runs nothing and answers
  /// the quicksign `request` a wallet signs for [`submit`](Self::submit)),
  /// and for the last two `sender`, `gasLimit`,
  /// `gasPrice`, `ttl` and `signers` (`public` and `caps`, each `name` and
  /// `args` typed by the capability's parameters). The answer is JSON: the
  /// `code` and `data` sent, the `call` with each value written in place
  /// as Pact shows it, the command `result` as `/poll` writes it, and
  /// `shown`: the value or error and each event as Pact shows them; or
  /// `{"error": ...}`, prefixed with the path of an argument that did not
  /// read (`args.2: ...`).
  pub fn call(&mut self, request: &str) -> String {
    answer(self.call_with(request))
  }

  fn call_with(&mut self, request: &str) -> Result<String, String> {
    let req: Value = serde_json::from_str(request).map_err(|e| e.to_string())?;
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
      let request = quicksign_request(std::slice::from_ref(&unsigned), QuicksignDialect::Kip15)?;
      return Ok(json!({ "code": code, "call": call, "data": data, "request": request }).to_string());
    }
    let result = match mode {
      "read" => self.run_local(&text, false)?,
      "simulate" => self.run_local(&text, true)?,
      other => return Err(format!("no call mode {other}: read, simulate or build")),
    };
    let result_json: Value = serde_json::from_str(&result.to_json()).map_err(|e| e.to_string())?;
    Ok(
      json!({
        "code": code,
        "call": call,
        "data": data,
        "result": result_json,
        "shown": shown(&result),
      })
      .to_string(),
    )
  }

  /// `/local` of `request`, signatures unchecked. A preflight carries a
  /// placeholder signature per signer: the network charges gas for the
  /// signatures' bytes, so the estimate is the signed command's.
  fn run_local(&mut self, request: &str, preflight: bool) -> Result<CommandResult, String> {
    let (devnet, chain, unsigned) = self.prepare(request)?;
    let cmd = unsigned.cmd.ok_or("the request built no command")?;
    let sigs = if preflight {
      unsigned
        .sigs
        .iter()
        .map(|_| UserSig::Ed25519("0".repeat(128)))
        .collect()
    } else {
      Vec::new()
    };
    let command = Command::new(cmd, sigs);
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
    }
  }

  /// `/send` of a command a wallet signed, once every signature verifies;
  /// a block mined, and its result polled.
  fn submit_signed(&mut self, request: &str, response: &str) -> Result<CommandResult, String> {
    let asked = asked_from_request(request)?;
    let [outcome] = quicksign_response(&asked, response)
      .map_err(|e| e.to_string())?
      .try_into()
      .map_err(|_| "a submit sends one command".to_owned())?;
    let signed = match outcome {
      QuicksignOutcome::Signed(signed) => signed,
      QuicksignOutcome::Failure(reason) => return Err(format!("the wallet did not sign: {reason}")),
      QuicksignOutcome::NoSig => return Err("the wallet holds none of the command's keys".to_owned()),
    };
    let command = signed.command()?;
    let payload = Payload::from_json(&command.cmd).map_err(|e| e.to_string())?;
    let chain = payload
      .meta
      .chain_id
      .parse::<u32>()
      .map(ChainId)
      .map_err(|e| e.to_string())?;
    let devnet = self.network()?;
    let keys = devnet
      .network
      .submit_batch(chain, std::slice::from_ref(&command))
      .map_err(|e| e.to_string())?;
    devnet.network.mine().map_err(|e| e.to_string())?;
    keys
      .first()
      .and_then(|key| devnet.network.poll_confirmed(chain, key, 0))
      .ok_or_else(|| "the command was not in the block".to_owned())
  }

  /// Funds `account` on `chain` with `amount` from testnet06's coin faucet,
  /// which the in-browser network has at the same name and principal, so
  /// funding behaves as it does on testnet06: `create-and-request-coin`
  /// guarded by `public` for an account the chain does not have,
  /// `request-coin` for one it has, with the faucet's gas station paying.
  /// The accounts toolkit's flow runs it, its node requests answered by
  /// the in-browser network. JSON `result` and `shown` as
  /// [`submit`](Self::submit) answers, or `{"error": ...}`.
  pub fn fund(&mut self, chain: u32, account: &str, public: &str, amount: &str) -> String {
    answer(self.fund_with(ChainId(chain), account, public, amount).map(|result| {
      let result_json: Value = serde_json::from_str(&result.to_json()).unwrap_or(Value::Null);
      json!({ "result": result_json, "shown": shown(&result) }).to_string()
    }))
  }

  fn fund_with(&mut self, chain: ChainId, account: &str, public: &str, amount: &str) -> Result<CommandResult, String> {
    let source = FundSource::of(&ChainwebVersion::testnet06().name)
      .map_err(|e| e.to_string())?
      .ok_or("testnet06 has no faucet")?;
    let amount = Decimal::parse(amount).ok_or_else(|| format!("{amount} is not an amount"))?;
    let keyset = Json::parse(&json!({ "keys": [public], "pred": "keys-all" }).to_string())
      .and_then(|j| PactValue::from_json(&j))
      .ok_or("not a public key")?;
    let devnet = self.network()?;
    let network = &mut devnet.network;
    let cx = Context::new(&network.version().name);
    let now = |network: &Network| u64::try_from(network.now() / 1_000).unwrap_or_default();
    let mut flow = fund(&cx, chain, source, account, Some(keyset), amount, now(network)).map_err(|e| e.to_string())?;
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
  /// The command `request` (as `pact -a` reads it) builds on the
  /// in-browser network, unsigned: its signature data, one entry per
  /// signer, none signed.
  fn prepare(&mut self, request: &str) -> Result<(&mut Devnet, ChainId, SigData), String> {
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
  fn read(&mut self, chain: u32, code: &str) -> Result<PactResult, String> {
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

/// The public networks a playground can browse and sign for, as
/// `kda-chainweb-version` defines them: JSON `id`, today's chain `count`,
/// and whether a development wallet may be turned on for it (`signable`;
/// never mainnet).
#[wasm_bindgen]
#[must_use]
pub fn networks() -> String {
  let entry = |version: ChainwebVersion, signable: bool| {
    json!({
      "id": version.name,
      "count": version.graph_at(u64::MAX).order(),
      "signable": signable,
    })
  };
  Value::from(vec![
    entry(ChainwebVersion::testnet06(), true),
    entry(ChainwebVersion::mainnet01(), false),
  ])
  .to_string()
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

/// The sum of `values`, a JSON list of decimals as Pact writes them;
/// `None` when one does not read as a decimal.
#[wasm_bindgen(js_name = sumDecimals)]
#[must_use]
pub fn sum_decimals(values: &str) -> Option<String> {
  let values: Vec<String> = serde_json::from_str(values).ok()?;
  let mut total = Decimal::from_integer(0.into());
  for value in &values {
    total = total.add(&Decimal::parse(value)?);
  }
  Some(total.to_pact_string())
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

/// A deploy a wallet signs, waiting for its next signatures.
struct Deploying {
  run: Run,
  /// The signature data of the last `sign`, and the keys it wants, in
  /// the order the step wants them.
  asked: Option<(SigData, Vec<String>)>,
}

impl Playground {
  /// Runs the deploy in progress to its next signature or its end.
  fn deploy_step(&mut self) -> Result<String, String> {
    let deploying = self.deploying.as_mut().ok_or("no deploy is in progress")?;
    let devnet = self.devnet.as_mut().ok_or("the network is gone")?;
    let mut steps = Vec::new();
    let halt = deploying.run.resume(&mut devnet.network, &mut |record| {
      if let Some(step) = progress(record) {
        steps.push(step);
      }
    });
    match halt {
      Halt::Sign {
        step,
        chain,
        payload,
        keys,
        ..
      } => {
        let asked = SigData::unsigned(payload)?;
        let request = quicksign_request(std::slice::from_ref(&asked), QuicksignDialect::Kip15)?;
        deploying.asked = Some((asked, keys.clone()));
        Ok(
          json!({
            "progress": steps,
            "sign": { "step": step, "chain": chain.0, "keys": keys, "request": request },
          })
          .to_string(),
        )
      },
      Halt::Done(report) => {
        let finished = self.deploying.take().ok_or("no deploy is in progress")?;
        devnet.journal.records.extend(finished.run.records);
        let report: Value = serde_json::from_str(&report.to_json()).map_err(|e| e.to_string())?;
        Ok(json!({ "progress": steps, "done": report }).to_string())
      },
    }
  }
}

fn deploy(devnet: &mut Option<Devnet>, files: &BTreeMap<String, String>, network: &str) -> Result<String, String> {
  let (devnet, project, name, keys) = prepare(devnet, files, network)?;
  let plan = build_plan(&project, &name, &keys)?;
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
    Record::Network { .. } | Record::Plan { .. } => return None,
  })
}

fn deploy_setup(files: &BTreeMap<String, String>) -> Result<String, String> {
  let project = ProjectFiles::from_memory(files).map_err(|e| e.to_string())?;
  let manifest = &project.manifest;
  let project_name = manifest.project.as_ref().map_or("", |p| p.name.as_str());
  let mut networks = Vec::new();
  let mut signers = serde_json::Map::new();
  for (name, net) in &manifest.networks {
    let (kind, detail, reason) = match &net.kind {
      NetworkKind::Local(local) => {
        let order = local.chains.order();
        let chains = if order == 1 {
          "1 chain".to_owned()
        } else {
          format!("{order} chains")
        };
        ("local", format!("{chains} in the browser"), None)
      },
      NetworkKind::Remote(remote) => (
        "remote",
        format!("{} at {}", remote.network_id, remote.url),
        Some("A remote network needs the engine's remote driver, which does not run in the browser yet."),
      ),
    };
    networks.push(json!({
      "name": name,
      "kind": kind,
      "detail": detail,
      "usable": reason.is_none(),
      "reason": reason,
    }));
    let list: Vec<Value> = net
      .signers
      .iter()
      .map(|(signer, source)| {
        let mut alone = net.clone();
        alone.signers = BTreeMap::from([(signer.clone(), source.clone())]);
        let found = KeyRing::load(project_name, &alone, true, false, &|_| None, &|key, _| {
          Err(format!("keystore key `{key}`: the browser has no keystore"))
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
  Ok(json!({ "networks": networks, "signers": signers }).to_string())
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

fn plan(devnet: &mut Option<Devnet>, files: &BTreeMap<String, String>, network: &str) -> Result<String, String> {
  let (devnet, project, name, keys) = prepare(devnet, files, network)?;
  let plan = build_plan(&project, &name, &keys)?;
  Ok(plan_in_process(&mut devnet.network, plan, devnet.journal.clone(), &keys).to_json())
}

/// The project in `files`, its local network's name, the network over its
/// chain graph, and the keys its signers and development accounts hold.
fn prepare<'d>(
  devnet: &'d mut Option<Devnet>,
  files: &BTreeMap<String, String>,
  network: &str,
) -> Result<(&'d mut Devnet, ProjectFiles, String, KeyRing), String> {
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

/// The error of an argument that did not read, prefixed with its path.
fn field_error(field: &str, error: &str) -> String {
  format!("{field}: {error}")
}

/// Each parameter's type of `function` (a `defun` or `defpact`) of the
/// module whose code is `code`: as declared, else as the checker infers it.
fn param_types(module: &str, code: &str, function: &str, host: &TargetModules) -> Result<Vec<Option<Type>>, String> {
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
fn typed_signers(given: &Value, host: &TargetModules) -> Result<Vec<Value>, String> {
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
    signers.push(json!({ "public": signer["public"], "caps": caps }));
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
/// form, or `{"value": ...}`, a value built field by field (an object's
/// fields, a list's items, a keyset's `keys` and `pred`), each leaf the
/// text typed. A part that does not read is an error prefixed with `at`
/// and the part's path.
fn arg_value(ty: Option<&Type>, arg: &Value, at: &str) -> Result<PactValue, String> {
  match arg.get("value") {
    Some(tree) if arg.is_object() => from_tree(ty, tree, at),
    _ => typed(ty, arg.as_str().unwrap_or_default()).map_err(|e| field_error(at, &e)),
  }
}

/// A value built field by field, read by `ty`.
fn from_tree(ty: Option<&Type>, tree: &Value, at: &str) -> Result<PactValue, String> {
  match (ty, tree) {
    (_, Value::String(text)) => typed(ty, text).map_err(|e| field_error(at, &e)),
    (None | Some(Type::Prim(PrimType::Bool) | Type::Any), Value::Bool(b)) => Ok(PactValue::Bool(*b)),
    (None | Some(Type::Prim(PrimType::Unit) | Type::Any), Value::Null) => Ok(PactValue::Unit),
    (Some(Type::List(inner)), Value::Array(items)) => items
      .iter()
      .enumerate()
      .map(|(i, item)| from_tree(Some(inner), item, &format!("{at}.{i}")))
      .collect::<Result<Vec<_>, _>>()
      .map(|items| PactValue::List(items.into())),
    (None | Some(Type::AnyList | Type::Any), Value::Array(items)) => items
      .iter()
      .enumerate()
      .map(|(i, item)| from_tree(None, item, &format!("{at}.{i}")))
      .collect::<Result<Vec<_>, _>>()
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

/// A type as a JSON Schema, which a form builds a value from: a schema's
/// fields, a list's items, a keyset's keys and predicate. A type no value
/// in a request can carry (a module reference, a table) is `{}`, any value.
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

/// An argument as typed in a form, read as a value of `ty`. A type the
/// form cannot say (an object, a list, a parameter with no type) is read
/// as JSON.
fn typed(ty: Option<&Type>, text: &str) -> Result<PactValue, String> {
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
    Some(Type::Prim(PrimType::Time)) => PactValue::Time(
      Time::parse("%Y-%m-%dT%H:%M:%SZ", text.trim())
        .ok_or_else(|| format!("{text:?} is not a time such as 2024-01-01T00:00:00Z"))?,
    ),
    _ => {
      let json = Json::parse(text).ok_or_else(|| format!("{text:?} is not JSON"))?;
      PactValue::from_json(&json).ok_or_else(|| format!("{text:?} is not a Pact value"))?
    },
  };
  Ok(value)
}

/// A value in Pact's JSON, which `read-msg` and a request's capabilities
/// read back exactly.
fn json_of(value: &PactValue) -> Result<Value, String> {
  serde_json::from_str(&value.to_stable_json()).map_err(|e| e.to_string())
}

/// A result as Pact shows it: the value or the error, and each event.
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
  json!({ "value": value, "inspected": inspect, "error": error, "events": events, "gas": result.gas })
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
fn surface(name: &str, hash: &str, code: &str, host: &TargetModules) -> Result<String, String> {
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
        "docs": member.and_then(|m| m.docs.clone()).or_else(|| d.docs.clone()),
        "meta": meta,
        "requires": d.requires,
        "acquires": d.acquires,
        "writes": d.writes,
        "line": d.line,
      })
    })
    .collect();
  Ok(
    json!({
      "name": name,
      "interface": outline.interface,
      "hash": hash,
      "docs": interface.as_ref().and_then(|i| i.docs.clone()).or(outline.docs),
      "governance": governance,
      "implements": outline.implements,
      "uses": imports,
      "checked": interface.is_some(),
      "defs": defs,
    })
    .to_string(),
  )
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

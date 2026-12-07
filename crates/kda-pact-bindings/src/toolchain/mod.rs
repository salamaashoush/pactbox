//! The toolchain surface: what `@pact-toolbox/toolchain` and
//! `@pact-toolbox/toolchain-wasm` export to developer tools and the
//! playground. Never linked into the runtime pair.

mod json;
mod lsp;
mod marmalade;
mod playground;
mod serve;
mod test_networks;

use std::sync::{Mutex, PoisonError};

use kda_pact_fmt::FormatOptions;
use kda_pact_network::ChainwebVersion;
use kda_pact_num::Decimal;
use kda_pact_syntax::Entry;
use serde_json::{Value, json as serde_json_macro};

pub use lsp::LanguageServer;
pub use playground::{Playground, build_remote_call, shown_result, surface_from_source, verify_signed};

use crate::dts::Shape::{self, Alias, Interface};
use crate::js::{BindingError, Js, Result};
use crate::toolchain::playground::span_json;

static LAST_PANIC: Mutex<Option<String>> = Mutex::new(None);

/// Records the message of a wasm panic so [`take_panic`] can report it
/// after a call traps.
pub fn record_panic(message: String) {
  *LAST_PANIC.lock().unwrap_or_else(PoisonError::into_inner) = Some(message);
}

/// The message of the panic that aborted the last call, once.
#[must_use]
pub fn take_panic() -> Js {
  Js::optional_string(LAST_PANIC.lock().unwrap_or_else(PoisonError::into_inner).take())
}

/// The crate's version.
#[must_use]
pub fn version() -> Js {
  Js::String(env!("CARGO_PKG_VERSION").to_owned())
}

/// The tests of the script `text`: each `expect` and transaction a runner
/// can select, with `path` (its name, if any), `kind`, and `span`.
///
/// # Errors
///
/// Non-string `path` or `text`.
pub fn list_tests(path: &Js, text: &Js) -> Result<Js> {
  let path = path.text("path")?;
  let text = text.text("text")?;
  let units: Vec<Value> = kda_pact_repl::select::list_tests(path, text)
    .iter()
    .map(|u| {
      serde_json_macro!({
        "path": u.path,
        "kind": format!("{:?}", u.kind),
        "span": span_json(&u.span),
      })
    })
    .collect();
  Ok(json::from_value(&Value::from(units)))
}

/// Formats `text`, a `.repl` script when `repl` and transaction code
/// otherwise, to `width` columns.
///
/// # Errors
///
/// Non-string `text`, non-boolean `repl`, or non-integer `width`.
pub fn format(text: &Js, repl: &Js, width: &Js) -> Result<Js> {
  let text = text.text("text")?;
  let repl = if repl.is_nullish() {
    false
  } else {
    repl.boolean("repl")?
  };
  let width = match width.whole("width")? {
    Some(n) => usize::try_from(n).map_err(|_| BindingError::value("width: value out of range"))?,
    None => 80,
  };
  let options = FormatOptions {
    width,
    entry: if repl { Entry::Repl } else { Entry::Program },
    ..FormatOptions::default()
  };
  let value = match kda_pact_fmt::format(text, &options) {
    Ok(text) => Js::object([("text", Js::String(text))]),
    Err(e) => Js::object([
      ("error", Js::String(e.message)),
      ("line", Js::count(u64::from(e.line))),
      ("col", Js::count(u64::from(e.col))),
    ]),
  };
  Ok(value)
}

/// The public networks a tool can browse and sign for, as
/// `kda-chainweb-version` defines them.
#[must_use]
pub fn networks() -> Js {
  let entry = |version: ChainwebVersion, signable: bool| {
    let count = u64::try_from(version.graph_at(u64::MAX).order()).unwrap_or(u64::MAX);
    Js::object([
      ("id", Js::String(version.name)),
      ("count", Js::count(count)),
      ("signable", Js::Bool(signable)),
    ])
  };
  Js::Array(vec![
    entry(ChainwebVersion::testnet06(), true),
    entry(ChainwebVersion::mainnet01(), false),
  ])
}

/// The modules and interfaces `text` defines, as the language server reads
/// them.
///
/// # Errors
///
/// Non-string `text`.
pub fn outline(text: &Js) -> Result<Js> {
  let text = text.text("text")?;
  let modules: Vec<Value> = kda_pact_lsp::outline(text, None)
    .iter()
    .map(|m| {
      serde_json_macro!({
        "name": m.name,
        "interface": m.interface,
        "governance": m.governance,
        "implements": m.implements,
        "defs": m.defs.iter().map(|d| serde_json_macro!({
          "name": d.name,
          "kind": d.kind,
          "head": d.head,
          "line": d.line,
        })).collect::<Vec<_>>(),
      })
    })
    .collect();
  Ok(json::from_value(&Value::from(modules)))
}

/// The files `pact new NAME` writes.
///
/// # Errors
///
/// A name a project cannot have.
pub fn scaffold(name: &Js) -> Result<Js> {
  let name = name.text("name")?;
  let files = kda_pact_project::scaffold(name).map_err(|e| BindingError::toolchain(e.to_string()))?;
  Ok(Js::Array(
    files
      .into_iter()
      .map(|f| Js::object([("path", Js::String(f.path)), ("contents", Js::String(f.contents))]))
      .collect(),
  ))
}

/// The built-in starter templates `pact new --template` and the playground offer.
#[must_use]
pub fn templates() -> Js {
  Js::Array(
    kda_pact_project::Template::all()
      .iter()
      .map(|t| {
        Js::object([
          ("id", Js::String(t.as_str().to_owned())),
          ("title", Js::String(t.title().to_owned())),
          ("description", Js::String(t.description().to_owned())),
          ("defaultName", Js::String(t.default_name().to_owned())),
          (
            "tags",
            Js::Array(t.tags().iter().map(|tag| Js::String((*tag).to_owned())).collect()),
          ),
          ("hasDependencies", Js::Bool(t.has_dependencies())),
        ])
      })
      .collect(),
  )
}

/// The files `pact new NAME` writes for an explicit project kind, template,
/// framework, bundler, and test runner (matching `create-pact-toolbox-app`).
///
/// # Errors
///
/// An invalid project name, unknown option value, or incompatible template/framework/bundler combination.
pub fn scaffold_with(name: &Js, options: &Js) -> Result<Js> {
  let name = name.text("name")?;
  let mut opts = kda_pact_project::ScaffoldOptions::default();
  if !options.is_nullish() {
    let kind = options.get("kind");
    if !kind.is_nullish() {
      opts.kind = match kind.text("options.kind")? {
        "contracts" => kda_pact_project::ProjectKind::Contracts,
        "app" => kda_pact_project::ProjectKind::App,
        other => {
          return Err(BindingError::value(format!(
            "options.kind: unknown project kind `{other}`"
          )));
        },
      };
    }
    let template = options.get("template");
    if !template.is_nullish() {
      let id = template.text("options.template")?;
      opts.template = kda_pact_project::Template::parse(id)
        .ok_or_else(|| BindingError::value(format!("options.template: unknown template `{id}`")))?;
    }
    let framework = options.get("framework");
    if !framework.is_nullish() {
      opts.framework = match framework.text("options.framework")? {
        "react" => kda_pact_project::Framework::React,
        "vanilla" => kda_pact_project::Framework::Vanilla,
        "next" => kda_pact_project::Framework::Next,
        other => {
          return Err(BindingError::value(format!(
            "options.framework: unknown framework `{other}`"
          )));
        },
      };
    }
    let bundler = options.get("bundler");
    if !bundler.is_nullish() {
      opts.bundler = Some(match bundler.text("options.bundler")? {
        "vite" => kda_pact_project::Bundler::Vite,
        "rsbuild" => kda_pact_project::Bundler::Rsbuild,
        other => {
          return Err(BindingError::value(format!(
            "options.bundler: unknown bundler `{other}`"
          )));
        },
      });
    }
    let test_runner = options.get("testRunner");
    if !test_runner.is_nullish() {
      opts.test_runner = match test_runner.text("options.testRunner")? {
        "vitest" => kda_pact_project::TestRunner::Vitest,
        "rstest" => kda_pact_project::TestRunner::Rstest,
        "none" => kda_pact_project::TestRunner::None,
        other => {
          return Err(BindingError::value(format!(
            "options.testRunner: unknown test runner `{other}`"
          )));
        },
      };
    }
  }
  let files = kda_pact_project::scaffold_with(name, &opts).map_err(|e| BindingError::toolchain(e.to_string()))?;
  Ok(Js::Array(
    files
      .into_iter()
      .map(|f| Js::object([("path", Js::String(f.path)), ("contents", Js::String(f.contents))]))
      .collect(),
  ))
}

/// The sum of `values`, a list of decimals as Pact writes them; `null` when
/// one does not read as a decimal.
///
/// # Errors
///
/// Non-array `values` or non-string entry.
pub fn sum_decimals(values: &Js) -> Result<Js> {
  let items: Vec<String> = match values {
    Js::String(text) => serde_json::from_str(text).map_err(|e| BindingError::value(e.to_string()))?,
    Js::Array(items) => items
      .iter()
      .enumerate()
      .map(|(i, v)| v.text(&format!("values.{i}")).map(str::to_owned))
      .collect::<Result<_>>()?,
    _ => return Err(BindingError::value("values: expected an array of decimal strings")),
  };
  let mut total = Decimal::from_integer(0.into());
  for value in &items {
    let Some(d) = Decimal::parse(value) else {
      return Ok(Js::Null);
    };
    total = total.add(&d);
  }
  Ok(Js::String(total.to_pact_string()))
}

/// Whether `code` is unfinished input the prompt would wait on.
///
/// # Errors
///
/// Non-string `code`.
pub fn is_incomplete(code: &Js) -> Result<Js> {
  Ok(Js::Bool(kda_pact_repl::is_incomplete(code.text("code")?)))
}

/// The reference's documentation page for the native `name`, in markdown.
///
/// # Errors
///
/// Non-string `name`.
pub fn builtin_doc(name: &Js) -> Result<Js> {
  Ok(Js::optional_string(kda_pact_repl::docs::markdown(name.text("name")?)))
}

/// Every documentation page as `[name, category]` pairs.
#[must_use]
pub fn builtin_pages() -> Js {
  Js::Array(
    kda_pact_repl::docs::pages()
      .iter()
      .map(|&(name, category, _)| Js::Array(vec![Js::String(name.to_owned()), Js::String(category.to_owned())]))
      .collect(),
  )
}

/// A fresh Ed25519 key pair in hex.
///
/// # Errors
///
/// No randomness from the host.
pub fn keygen(scheme: &Js) -> Result<Js> {
  crate::runtime::keygen(scheme)
}

/// Every member of the toolchain surface, for an adapter macro `$m` to
/// expand: free functions, then classes. A `#[stateless]` method stays a
/// method in JavaScript but calls the toolchain function of its name.
#[macro_export]
macro_rules! for_each_toolchain {
  ($m:ident) => {
    $m! {
      functions {
        /// Formats Pact source (`repl` for `.repl` scripts) to `width` columns.
        format "format" (text "string", repl "boolean", width "number") -> "Formatted";
        /// The selectable `expect`s and transactions of a `.repl` script.
        list_tests "listTests" (path "string", text "string") -> "readonly TestUnit[]";
        /// The modules and interfaces `text` defines, as the language server reads them.
        outline "outline" (text "string") -> "readonly OutlineModule[]";
        /// The files `pact new NAME` writes.
        scaffold "scaffold" (name "string") -> "readonly ScaffoldFile[]";
        /// The files `pact new NAME` writes with explicit project kind, template, framework, bundler, and test runner.
        scaffold_with "scaffoldWith" (name "string", options "ScaffoldOptions | null") -> "readonly ScaffoldFile[]";
        /// The built-in starter templates `pact new --template` and the playground offer.
        templates "templates" () -> "readonly StarterTemplate[]";
        /// The public networks a tool can browse and sign for.
        networks "networks" () -> "readonly PublicNetwork[]";
        /// Exact decimal sum of Pact decimal strings, or `null` if any is invalid.
        sum_decimals "sumDecimals" (values "readonly string[]") -> "string | null";
        /// Whether `code` is unfinished input the REPL prompt would wait on.
        is_incomplete "isIncomplete" (code "string") -> "boolean";
        /// The markdown documentation page for a native function, if any.
        builtin_doc "builtinDoc" (name "string") -> "string | null";
        /// Every native documentation page as `[name, category]` pairs.
        builtin_pages "builtinPages" () -> "readonly (readonly [string, string])[]";
        /// A fresh key pair of `scheme`, Ed25519 unless given.
        keygen "keygen" (scheme "SigningScheme | undefined") -> "KeyPair";
        /// The message of the panic that aborted the last wasm call, once.
        take_panic "takePanic" () -> "string | null";
        /// The toolchain version.
        version "version" () -> "string";
      }
      classes {
        /// A workspace of in-memory files with a REPL, static checker,
        /// in-process Chainweb network, deploy engine and TypeScript code generator.
        Playground "Playground" constructor () {
          methods {
            set_file "setFile" (path "string", text "string") -> "void";
            remove_file "removeFile" (path "string") -> "void";
            files "files" () -> "readonly string[]";
            deploy "deploy" (network "string") -> "DeployReport";
            deploy_begin "deployBegin" (network "string") -> "DeployHalt";
            deploy_answer "deployAnswer" (answer "SignAnswer") -> "DeployHalt";
            deploy_setup "deploySetup" () -> "DeploySetup";
            set_signer_keys "setSignerKeys" (keys "Readonly<Record<string, string>>") -> "void";
            set_post_quantum "setPostQuantum" (on "boolean") -> "void";
            post_quantum "postQuantum" () -> "boolean";
            remote_deploy_begin "remoteDeployBegin" (request "RemoteDeployRequest") -> "RemoteDeployHalt";
            remote_deploy_answer "remoteDeployAnswer" (answer "RemoteDeployAnswer", now_ms "number") -> "RemoteDeployHalt";
            #[stateless] surface_from_source "surfaceFromSource" (name "string", hash "string", code "string", deps "Readonly<Record<string, string>> | null") -> "Surface";
            #[stateless] build_remote_call "buildRemoteCall" (request "CallRequest", code "string", network_id "string", now_ms "number", deps "Readonly<Record<string, string>> | null") -> "RemoteCallBuilt";
            #[stateless] shown_result "shownResult" (result_json "string") -> "Shown";
            #[stateless] verify_signed "verifySigned" (command "UnsignedCommand", signed "UnsignedCommand") -> "UnsignedCommand";
            dev_accounts "devAccounts" () -> "DevNetwork";
            plan "plan" (network "string") -> "DeployReport";
            reset_network "resetNetwork" () -> "void";
            export_chain_state "exportChainState" () -> "string | null";
            import_chain_state "importChainState" (state_json "string") -> "ChainStateRestore";
            local "local" (request "string", preflight "boolean") -> "Record<string, unknown>";
            local_raw "localRaw" (chain "number", body "string", preflight "boolean", skip_signatures "boolean") -> "Record<string, unknown>";
            send_raw "sendRaw" (chain "number", body "string") -> "Record<string, unknown>";
            spv_raw "spvRaw" (chain "number", body "string") -> "string";
            project_meta "projectMeta" () -> "ProjectMeta | null";
            submit "submit" (command "UnsignedCommand", signed "UnsignedCommand") -> "SubmitAnswer";
            call "call" (request "CallRequest") -> "CallResult";
            fund "fund" (chain "number", account "string", public_key "string", amount "string") -> "SubmitAnswer";
            poll "poll" (chain "number", keys "readonly string[]") -> "Record<string, unknown>";
            test_lease "testLease" (worker "string", now_ms "number") -> "TestLease";
            test_request "testRequest" (worker "string", method "string", path "string", body "string | null", now_ms "number") -> "TestAnswer";
            modules "modules" (chain "number") -> "ModuleList";
            describe "describe" (chain "number", name "string") -> "ModuleDescription | null";
            surface "surface" (chain "number", name "string") -> "Surface";
            rows "rows" (chain "number", module "string", table "string", offset "number", limit "number") -> "TableRows";
            reset "reset" () -> "void";
            run_script "runScript" (path "string") -> "RunResult";
            run_unit "runUnit" (path "string", line "number") -> "RunResult";
            eval "eval" (code "string") -> "RunResult";
            check "check" (path "string", text "string") -> "readonly Diagnostic[]";
            codegen "codegen" (options "CodegenOptions") -> "CodegenResult";
          }
          factories {}
        }
        /// The Pact language server, driven one JSON-RPC message at a time.
        LanguageServer "LanguageServer" constructor () {
          methods {
            handle "handle" (message "string | Record<string, unknown>") -> "readonly unknown[]";
            idle "idle" () -> "readonly unknown[]";
          }
          factories {}
        }
      }
    }
  };
}

/// The shapes of the toolchain surface's values, as its declarations name
/// them.
pub const SHAPES: &[Shape] = &[
  crate::runtime::SIGNATURE_ENTRY,
  crate::runtime::UNSIGNED_COMMAND,
  crate::runtime::SIGNING_SCHEME,
  crate::runtime::SIGNATURE_SCHEME,
  crate::runtime::KEY_PAIR,
  Alias {
    name: "SignAnswer",
    doc: "A wallet's answer to a deploy's `sign`: the commands it signed, in the order asked, or why it did not.",
    ty: "{ readonly ok: true; readonly commands: readonly UnsignedCommand[] } | { readonly ok: false; readonly error: string }",
  },
  Interface {
    name: "Position",
    doc: "Zero-based line and column in a source file.",
    fields: &[("line", "number", false), ("col", "number", false)],
  },
  Interface {
    name: "SourceSpan",
    doc: "",
    fields: &[
      ("source", "string", false),
      ("start", "Position", false),
      ("end", "Position", false),
    ],
  },
  Interface {
    name: "OutputLine",
    doc: "",
    fields: &[
      ("channel", "\"print\" | \"trace\"", false),
      ("text", "string", false),
      ("span", "SourceSpan", false),
    ],
  },
  Interface {
    name: "TestResult",
    doc: "",
    fields: &[
      ("name", "string", false),
      ("passed", "boolean", false),
      ("message", "string | null", false),
      ("span", "SourceSpan", false),
    ],
  },
  Interface {
    name: "RunResult",
    doc: "",
    fields: &[
      ("ok", "boolean", false),
      ("output", "readonly OutputLine[]", false),
      ("error", "string | null", false),
      ("errorSpan", "SourceSpan | null", false),
      ("tests", "readonly TestResult[]", false),
      ("coverage", "readonly FileCoverage[]", false),
    ],
  },
  Interface {
    name: "CoverageMeasure",
    doc: "What a run reached of what there is.",
    fields: &[("hit", "number", false), ("total", "number", false)],
  },
  Interface {
    name: "FileCoverage",
    doc: "What a run reached of one file it loaded: each line with evaluated code, zero-based, and the lines, definitions and `if` arms it reached.",
    fields: &[
      ("path", "string", false),
      (
        "lineStates",
        "readonly { readonly line: number; readonly state: \"covered\" | \"uncovered\" | \"partial\" }[]",
        false,
      ),
      ("lines", "CoverageMeasure", false),
      ("functions", "CoverageMeasure", false),
      ("branches", "CoverageMeasure", false),
    ],
  },
  Interface {
    name: "Diagnostic",
    doc: "",
    fields: &[
      ("severity", "\"error\" | \"warning\"", false),
      (
        "kind",
        "\"syntax\" | \"shadowing\" | \"lowering\" | \"not-checked\" | \"type\"",
        false,
      ),
      ("message", "string", false),
      ("span", "SourceSpan", false),
    ],
  },
  Alias {
    name: "Formatted",
    doc: "",
    ty: "{ readonly text: string } | { readonly error: string; readonly line: number; readonly col: number }",
  },
  Interface {
    name: "TestUnit",
    doc: "",
    fields: &[
      ("path", "string | null", false),
      ("kind", "string", false),
      ("span", "SourceSpan", false),
    ],
  },
  Interface {
    name: "ScaffoldFile",
    doc: "",
    fields: &[("path", "string", false), ("contents", "string", false)],
  },
  Interface {
    name: "StarterTemplate",
    doc: "A built-in starter template shared by `pact new` and the playground.",
    fields: &[
      ("id", "StarterTemplateId", false),
      ("title", "string", false),
      ("description", "string", false),
      ("defaultName", "string", false),
      ("tags", "readonly string[]", false),
      ("hasDependencies", "boolean", false),
    ],
  },
  Alias {
    name: "StarterTemplateId",
    doc: "",
    ty: "\"todo\" | \"token\" | \"nft\" | \"escrow\" | \"crowdfund\" | \"multisig\" | \"amm\"",
  },
  Interface {
    name: "ScaffoldOptions",
    doc: "Template options matching `pact new` / `create-pact-toolbox-app`.",
    fields: &[
      ("kind", "\"contracts\" | \"app\"", true),
      ("template", "StarterTemplateId", true),
      ("framework", "\"react\" | \"vanilla\" | \"next\"", true),
      ("bundler", "\"vite\" | \"rsbuild\"", true),
      ("testRunner", "\"vitest\" | \"rstest\" | \"none\"", true),
    ],
  },
  Interface {
    name: "PublicNetwork",
    doc: "A public network, as `kda-chainweb-version` defines it.",
    fields: &[
      ("id", "string", false),
      ("count", "number", false),
      ("signable", "boolean", false),
    ],
  },
  Interface {
    name: "DeployOutcome",
    doc: "What a step did on a chain, as `pact deploy --json` reports it.",
    fields: &[
      ("step", "string", false),
      ("chain", "number", false),
      (
        "status",
        "\"skipped\" | \"done\" | \"planned\" | \"deferred\" | \"refused\" | \"failed\" | \"waiting\" | \"sending\" | \"sent\"",
        false,
      ),
      ("action", "string", false),
      ("detail", "string", false),
      ("gas", "number | null", false),
      ("\"request-key\"", "string | null", false),
    ],
  },
  Interface {
    name: "DeployReport",
    doc: "",
    fields: &[
      ("namespace", "string | null", false),
      ("ok", "boolean", false),
      ("outcomes", "readonly DeployOutcome[]", false),
    ],
  },
  Interface {
    name: "StepProgress",
    doc: "",
    fields: &[
      ("step", "string", false),
      ("chain", "number", false),
      (
        "status",
        "\"sending\" | \"sent\" | \"done\" | \"failed\" | \"refused\" | \"waiting\"",
        false,
      ),
      ("\"request-key\"", "string", true),
      ("detail", "string", true),
    ],
  },
  Alias {
    name: "DeployHalt",
    doc: "",
    ty: "{ readonly progress: readonly StepProgress[]; readonly sign: { readonly step: string; readonly chains: readonly number[]; readonly keys: readonly string[]; readonly commands: readonly UnsignedCommand[] } } | { readonly progress: readonly StepProgress[]; readonly done: DeployReport }",
  },
  Interface {
    name: "DeploySetup",
    doc: "",
    fields: &[
      (
        "networks",
        "readonly { readonly name: string; readonly kind: \"local\" | \"remote\"; readonly detail: string; readonly networkId: string; readonly url: string | null; readonly chains: readonly number[]; readonly usable: boolean; readonly reason: string | null }[]",
        false,
      ),
      (
        "signers",
        "Readonly<Record<string, readonly { readonly name: string; readonly source: string; readonly public: string | null; readonly error: string | null }[]>>",
        false,
      ),
    ],
  },
  Alias {
    name: "RemoteDeployNeed",
    doc: "What the sans-I/O remote deploy engine asks the browser driver to perform.",
    ty: "{ readonly kind: \"local\"; readonly chain: number; readonly command: UnsignedCommand; readonly preflight: boolean } | { readonly kind: \"send\"; readonly chain: number; readonly command: UnsignedCommand } | { readonly kind: \"poll\"; readonly chain: number; readonly keys: readonly string[]; readonly waitMs: number } | { readonly kind: \"sign\"; readonly step: string; readonly chains: readonly number[]; readonly keys: readonly string[]; readonly commands: readonly UnsignedCommand[] }",
  },
  Alias {
    name: "RemoteDeployHalt",
    doc: "Journal lines to persist, step progress, and either the next request or the final report.",
    ty: "{ readonly records: readonly string[]; readonly progress: readonly StepProgress[]; readonly need: RemoteDeployNeed } | { readonly records: readonly string[]; readonly progress: readonly StepProgress[]; readonly done: DeployReport }",
  },
  Alias {
    name: "RemoteDeployAnswer",
    doc: "The browser driver's answer to a `RemoteDeployNeed`.",
    ty: "{ readonly kind: \"local\"; readonly ok: true; readonly result: string } | { readonly kind: \"local\"; readonly ok: false; readonly error: string } | { readonly kind: \"send\"; readonly ok: true; readonly keys: readonly string[] } | { readonly kind: \"send\"; readonly ok: false; readonly error: string } | { readonly kind: \"poll\"; readonly ok: true; readonly results: readonly string[] } | { readonly kind: \"poll\"; readonly ok: false; readonly error: string } | { readonly kind: \"sign\"; readonly ok: true; readonly commands: readonly UnsignedCommand[] } | { readonly kind: \"sign\"; readonly ok: false; readonly error: string }",
  },
  Interface {
    name: "RemoteCallBuilt",
    doc: "A typed call built against remote module source for any Chainweb network.",
    fields: &[
      ("code", "string", false),
      ("call", "string", false),
      ("data", "Record<string, unknown>", false),
      ("command", "UnsignedCommand", false),
    ],
  },
  Interface {
    name: "ProjectMeta",
    doc: "Parsed `pact.toml` metadata for the workspace's project.",
    fields: &[
      ("name", "string | null", false),
      ("namespace", "string | null", false),
      ("codegenOut", "string", false),
      ("codegenRuntime", "\"wasm\" | \"node\"", false),
      ("chains", "readonly number[]", false),
      ("hasDependencies", "boolean", false),
    ],
  },
  Interface {
    name: "DevAccount",
    doc: "",
    fields: &[
      ("name", "string", false),
      ("account", "string", false),
      ("public", "string", false),
      ("secret", "string", false),
    ],
  },
  Interface {
    name: "DevNetwork",
    doc: "",
    fields: &[
      ("accounts", "readonly DevAccount[]", false),
      ("chains", "readonly number[]", false),
      ("project", "string | null", false),
    ],
  },
  Alias {
    name: "RawInspected",
    doc: "A value as the engine describes it for an inspector.",
    ty: "{ readonly kind: \"string\" | \"decimal\" | \"time\" | \"integer\"; readonly value: string } | { readonly kind: \"boolean\"; readonly value: boolean } | { readonly kind: \"null\" } | { readonly kind: \"list\"; readonly items: readonly RawInspected[] } | { readonly kind: \"object\"; readonly entries: readonly { readonly key: string; readonly value: RawInspected }[]; readonly tag?: string } | { readonly kind: \"other\"; readonly text: string; readonly type?: string }",
  },
  Interface {
    name: "Shown",
    doc: "",
    fields: &[
      ("value", "string | null", false),
      ("inspected", "RawInspected | null", false),
      ("error", "string | null", false),
      (
        "events",
        "readonly { readonly name: string; readonly params: readonly string[]; readonly inspected: readonly RawInspected[] }[]",
        false,
      ),
      ("gas", "number", false),
      ("requestKey", "string", false),
      ("blockHeight", "number | null", false),
    ],
  },
  Interface {
    name: "SubmitAnswer",
    doc: "",
    fields: &[("result", "Record<string, unknown>", false), ("shown", "Shown", false)],
  },
  Interface {
    name: "TestAccount",
    doc: "A development account a test network leases with its keys.",
    fields: &[
      ("name", "string", false),
      ("account", "string", false),
      ("public", "string", false),
      ("secret", "string", false),
    ],
  },
  Interface {
    name: "TestLease",
    doc: "A test worker's lease of a network, as a test host's `/lease` answers it without the URL.",
    fields: &[
      ("networkId", "string", false),
      ("chains", "readonly number[]", false),
      ("homeNamespace", "string | null", false),
      ("namespace", "string | null", false),
      ("bindings", "Readonly<Record<string, string>>", false),
      ("accounts", "readonly TestAccount[]", false),
      (
        "capabilities",
        "{ readonly snapshot: boolean; readonly time: boolean; readonly mine: boolean }",
        false,
      ),
      ("baseSnapshot", "number", false),
      ("generation", "number", false),
    ],
  },
  Interface {
    name: "TestAnswer",
    doc: "A test network's answer to a request: an HTTP status and its JSON body.",
    fields: &[("status", "number", false), ("body", "string", false)],
  },
  Interface {
    name: "RemoteDeployRequest",
    doc: "A remote deploy (or dry-run plan) to start: the `pact.toml` network, the chains the target serves (replacing the network's own), the journal so far and the target's genesis hash, and the time the commands are stamped with.",
    fields: &[
      ("network", "string", false),
      ("chains", "readonly number[]", false),
      ("journal", "string", true),
      ("genesis", "string", true),
      ("dryRun", "boolean", true),
      ("nowMs", "number", false),
    ],
  },
  Interface {
    name: "CallRequest",
    doc: "",
    fields: &[
      ("chain", "number", false),
      ("module", "string", false),
      ("function", "string", false),
      ("args", "readonly unknown[]", false),
      ("mode", "\"read\" | \"simulate\" | \"build\"", true),
      ("sender", "string", true),
      ("gasLimit", "number", true),
      ("gasPrice", "number", true),
      ("ttl", "number", true),
      (
        "signers",
        "readonly { readonly public: string; readonly caps: readonly { readonly name: string; readonly args: readonly unknown[] }[] }[]",
        true,
      ),
    ],
  },
  Alias {
    name: "CallResult",
    doc: "",
    ty: "{ readonly code: string; readonly call: string; readonly data: Record<string, unknown>; readonly command: UnsignedCommand } | { readonly code: string; readonly call: string; readonly data: Record<string, unknown>; readonly result: Record<string, unknown>; readonly shown: Shown }",
  },
  Interface {
    name: "ModuleList",
    doc: "",
    fields: &[("modules", "readonly string[]", false)],
  },
  Interface {
    name: "ModuleDescription",
    doc: "",
    fields: &[
      ("name", "string", false),
      ("hash", "string", false),
      ("code", "string", false),
    ],
  },
  Interface {
    name: "OutlineModule",
    doc: "",
    fields: &[
      ("name", "string", false),
      ("interface", "boolean", false),
      ("governance", "string | null", false),
      ("implements", "readonly string[]", false),
      (
        "defs",
        "readonly { readonly name: string; readonly kind: string; readonly head: string; readonly line: number }[]",
        false,
      ),
    ],
  },
  Interface {
    name: "SurfaceDef",
    doc: "",
    fields: &[
      ("name", "string", false),
      (
        "kind",
        "\"defun\" | \"defcap\" | \"defconst\" | \"defschema\" | \"deftable\" | \"defpact\"",
        false,
      ),
      ("head", "string", false),
      (
        "params",
        "readonly { readonly name: string; readonly type: string | null; readonly inferred: string | null; readonly schema: Record<string, unknown> }[]",
        false,
      ),
      ("type", "string | null", false),
      ("inferred", "string | null", false),
      ("signature", "string | null", false),
      ("docs", "string | null", false),
      ("meta", "string | null", false),
      ("requires", "readonly string[]", false),
      ("acquires", "readonly string[]", false),
      ("writes", "boolean", false),
      ("line", "number", false),
    ],
  },
  Interface {
    name: "Surface",
    doc: "",
    fields: &[
      ("name", "string", false),
      ("interface", "boolean", false),
      ("hash", "string", false),
      ("docs", "string | null", false),
      (
        "governance",
        "{ readonly keyset: string } | { readonly capability: string } | null",
        false,
      ),
      ("implements", "readonly string[]", false),
      ("uses", "readonly string[]", false),
      ("checked", "boolean", false),
      ("defs", "readonly SurfaceDef[]", false),
    ],
  },
  Interface {
    name: "TableRows",
    doc: "",
    fields: &[
      ("total", "number", false),
      (
        "rows",
        "readonly { readonly key: string; readonly fields: Readonly<Record<string, string>> }[]",
        false,
      ),
    ],
  },
  Interface {
    name: "CodegenOptions",
    doc: "",
    fields: &[
      ("declaredOnly", "boolean", true),
      ("runtime", "\"wasm\" | \"node\"", true),
    ],
  },
  Interface {
    name: "CodegenIssue",
    doc: "",
    fields: &[
      ("message", "string", false),
      ("file", "string", true),
      ("line", "number", true),
      ("col", "number", true),
    ],
  },
  Interface {
    name: "ChainStateRestore",
    doc: "Summary returned by Playground.importChainState after replaying persisted rounds.",
    fields: &[
      ("graph", "string", false),
      ("restoredBlocks", "number", false),
      ("restoredTransactions", "number", false),
    ],
  },
  Interface {
    name: "CodegenResult",
    doc: "",
    fields: &[
      ("files", "Readonly<Record<string, string>>", false),
      ("errors", "readonly CodegenIssue[]", false),
    ],
  },
];

//! `pact migrate`: migrates a legacy `pact-toolbox.config.{ts,js,mjs,cjs}`
//! project into `pact.toml` (with `[codegen]` and `[test]`) and updates
//! legacy `package.json` scripts (`pact-toolbox test` -> `pact test`,
//! `pact-toolbox start` -> `pact dev`, removing `pact-toolbox prelude`).

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Args;
use serde_json::Value;

#[derive(Args)]
pub(crate) struct MigrateArgs {
  /// Project directory to migrate (defaults to current directory).
  #[arg(default_value = ".")]
  dir: PathBuf,

  /// Print the generated `pact.toml` and planned `package.json` script changes
  /// without writing any files.
  #[arg(long)]
  dry_run: bool,

  /// Overwrite an existing `pact.toml`.
  #[arg(long)]
  force: bool,
}

const LEGACY_CONFIGS: &[&str] = &[
  "pact-toolbox.config.ts",
  "pact-toolbox.config.mts",
  "pact-toolbox.config.js",
  "pact-toolbox.config.mjs",
  "pact-toolbox.config.cjs",
];

pub(crate) fn run(args: &MigrateArgs) -> ExitCode {
  match migrate(args) {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      eprintln!("pact: {e}");
      ExitCode::FAILURE
    },
  }
}

fn migrate(args: &MigrateArgs) -> Result<(), String> {
  let root = &args.dir;
  let manifest_path = root.join(kda_pact_project::MANIFEST);
  if manifest_path.exists() && !args.force && !args.dry_run {
    return Err(format!(
      "{} already exists (pass --force to overwrite or --dry-run to preview)",
      manifest_path.display()
    ));
  }

  let legacy_config = LEGACY_CONFIGS.iter().map(|name| root.join(name)).find(|p| p.is_file());
  let config_text = match &legacy_config {
    Some(p) => std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?,
    None => String::new(),
  };

  let pkg_path = root.join("package.json");
  let mut pkg_json: Option<Value> = if pkg_path.is_file() {
    let raw = std::fs::read_to_string(&pkg_path).map_err(|e| format!("{}: {e}", pkg_path.display()))?;
    Some(serde_json::from_str(&raw).map_err(|e| format!("{}: {e}", pkg_path.display()))?)
  } else {
    None
  };

  if legacy_config.is_none() && pkg_json.is_none() {
    return Err(format!(
      "no pact-toolbox.config.* or package.json found in {}",
      root.display()
    ));
  }

  let extracted = extract_project_settings(root, &config_text, pkg_json.as_ref());
  let toml = render_manifest(&extracted);

  // Verify the generated manifest parses cleanly with `kda-pact-project`.
  if let Err(e) = kda_pact_project::Manifest::parse("pact.toml", &toml) {
    return Err(format!("generated pact.toml failed validation:\n{e}"));
  }

  let script_notes = pkg_json.as_mut().map(rewrite_package_scripts).unwrap_or_default();

  if args.dry_run {
    crate::outln!("# Would write {}:\n{toml}", manifest_path.display());
    for note in &script_notes {
      crate::outln!("# package.json: {note}");
    }
    return Ok(());
  }

  std::fs::write(&manifest_path, &toml).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
  crate::outln!("Wrote {}", manifest_path.display());

  if let (Some(pkg), false) = (pkg_json, script_notes.is_empty()) {
    let formatted = serde_json::to_string_pretty(&pkg).map_err(|e| e.to_string())?;
    std::fs::write(&pkg_path, format!("{formatted}\n")).map_err(|e| format!("{}: {e}", pkg_path.display()))?;
    crate::outln!("Updated {}:", pkg_path.display());
    for note in &script_notes {
      crate::outln!("  {note}");
    }
  }
  crate::outln!("Next: run `npx @pact-toolbox/unplugin migrate` to rewrite test and bundler files.");
  Ok(())
}

struct Extracted {
  name: String,
  namespace: String,
  contracts_dir: String,
  codegen_out: String,
  js_runner: Option<&'static str>,
  local_port: Option<u16>,
  has_testnet: bool,
  testnet_url: String,
  testnet_id: String,
}

fn extract_project_settings(root: &Path, config_text: &str, pkg: Option<&Value>) -> Extracted {
  let raw_name = pkg
    .and_then(|v| v.get("name"))
    .and_then(Value::as_str)
    .map(sanitize_name)
    .filter(|s| !s.is_empty())
    .or_else(|| {
      root
        .file_name()
        .and_then(|n| n.to_str())
        .map(sanitize_name)
        .filter(|s| !s.is_empty())
    })
    .unwrap_or_else(|| "app".to_owned());

  let contracts_dir = find_string_prop(config_text, "contractsDir")
    .unwrap_or_else(|| {
      if root.join("pact").is_dir() {
        "pact".to_owned()
      } else {
        "contracts".to_owned()
      }
    })
    .trim_start_matches("./")
    .trim_end_matches('/')
    .to_owned();

  let namespace = find_string_prop(config_text, "namespace")
    .map(|s| sanitize_name(&s))
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| raw_name.clone());

  let codegen_out = find_string_prop(config_text, "outDir")
    .or_else(|| find_bundler_codegen_out(root))
    .unwrap_or_else(|| "src/pact".to_owned())
    .trim_start_matches("./")
    .trim_end_matches('/')
    .to_owned();

  let js_runner = detect_js_runner(pkg);
  let local_port = find_number_prop(config_text, "port").and_then(|n| u16::try_from(n).ok());

  let has_testnet = config_text.contains("testnet");
  let testnet_url = find_string_prop(config_text, "rpcUrl")
    .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
    .unwrap_or_else(|| "https://api.testnet.chainweb-community.org".to_owned());
  let testnet_id = find_string_prop(config_text, "networkId")
    .filter(|id| id.contains("testnet"))
    .unwrap_or_else(|| "testnet06".to_owned());

  Extracted {
    name: raw_name,
    namespace,
    contracts_dir,
    codegen_out,
    js_runner,
    local_port,
    has_testnet,
    testnet_url,
    testnet_id,
  }
}

fn find_bundler_codegen_out(root: &Path) -> Option<String> {
  for cfg in [
    "vite.config.ts",
    "vite.config.js",
    "rsbuild.config.ts",
    "next.config.ts",
    "next.config.mjs",
  ] {
    if let Ok(text) = std::fs::read_to_string(root.join(cfg))
      && let Some(out) = find_string_prop(&text, "outDir").or_else(|| find_string_prop(&text, "out"))
    {
      return Some(out);
    }
  }
  None
}

fn detect_js_runner(pkg: Option<&Value>) -> Option<&'static str> {
  let pkg = pkg?;
  let mut deps = BTreeSet::new();
  for section in ["dependencies", "devDependencies"] {
    if let Some(obj) = pkg.get(section).and_then(Value::as_object) {
      for key in obj.keys() {
        deps.insert(key.as_str());
      }
    }
  }
  if deps.contains("@pact-toolbox/rstest") || deps.contains("@rstest/core") {
    Some("rstest")
  } else if deps.contains("@pact-toolbox/vitest") || deps.contains("vitest") {
    Some("vitest")
  } else {
    None
  }
}

fn render_manifest(e: &Extracted) -> String {
  let mut out = format!(
    "[project]\nname = \"{}\"\nnamespace = \"{}\"\ncontracts = [\"{}/**/*.pact\"]\ntests = [\"{}/**/*.repl\"]\n\n[codegen]\nout = \"{}\"\nruntime = \"wasm\"\n",
    e.name, e.namespace, e.contracts_dir, e.contracts_dir, e.codegen_out
  );
  if let Some(runner) = e.js_runner {
    let _ = writeln!(out, "\n[test]\njs = \"{runner}\"");
  }
  out.push_str(
    "\n[keysets.admin]\nkeys = [\"deployer\"]\n\n[networks.local]\nchains = \"petersen\"\ngenesis = \"development\"\n",
  );
  if let Some(port) = e.local_port {
    let _ = writeln!(out, "port = {port}");
  }
  let _ = write!(
    out,
    "accounts = [\"alice\", \"bob\"]\nnamespace = \"{}\"\n\n[networks.local.signers]\ndeployer = {{ dev = \"alice\" }}\n",
    e.namespace
  );
  if e.has_testnet {
    let _ = write!(
      out,
      "\n# Migrated testnet stub (set DEPLOYER_SECRET_KEY and public key before deploying):\n# [networks.testnet]\n# url = \"{}\"\n# network-id = \"{}\"\n# namespace = {{ principal = \"admin\" }}\n# gas-payer = {{ account = \"k:<public key>\", signer = \"deployer\" }}\n# [networks.testnet.signers]\n# deployer = {{ env = \"DEPLOYER_SECRET_KEY\", public = \"<public key>\" }}\n",
      e.testnet_url, e.testnet_id
    );
  }
  out
}

fn rewrite_package_scripts(pkg: &mut Value) -> Vec<String> {
  let mut notes = Vec::new();
  let Some(scripts) = pkg.get_mut("scripts").and_then(Value::as_object_mut) else {
    return notes;
  };
  let mut remove_keys = Vec::new();
  for (key, val) in scripts.iter_mut() {
    let Some(cmd) = val.as_str() else {
      continue;
    };
    if cmd.contains("pact-toolbox prelude") {
      remove_keys.push(key.clone());
      notes.push(format!(
        "removed script `{key}` (`pact-toolbox prelude` is no longer needed; local networks install prelude automatically)"
      ));
      continue;
    }
    let updated = cmd
      .replace("pact-toolbox test", "pact test")
      .replace("pact-toolbox start", "pact dev")
      .replace("pact-toolbox run", "pact run");
    if updated != cmd {
      notes.push(format!("script `{key}`: `{cmd}` -> `{updated}`"));
      *val = Value::String(updated);
    }
  }
  for key in remove_keys {
    scripts.remove(&key);
  }
  notes
}

fn sanitize_name(raw: &str) -> String {
  let stripped = raw.rsplit('/').next().unwrap_or(raw);
  let mut out = String::new();
  for ch in stripped.chars() {
    if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
      out.push(ch);
    }
  }
  while out.chars().next().is_some_and(|c| !c.is_ascii_alphabetic()) {
    out.remove(0);
  }
  out
}

fn find_string_prop(text: &str, key: &str) -> Option<String> {
  let needle = format!("{key}:");
  let idx = text.find(&needle)?;
  let rest = text[idx + needle.len()..].trim_start();
  let quote = rest.chars().next()?;
  if quote != '"' && quote != '\'' {
    return None;
  }
  let inner = &rest[1..];
  let end = inner.find(quote)?;
  Some(inner[..end].to_owned())
}

fn find_number_prop(text: &str, key: &str) -> Option<u64> {
  let needle = format!("{key}:");
  let idx = text.find(&needle)?;
  let rest = text[idx + needle.len()..].trim_start();
  let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
  digits.parse().ok()
}

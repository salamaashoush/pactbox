//! `pactup` CLI entry point.

use std::process::{Command, ExitCode};

use clap::{Parser, Subcommand};
use pactbox_up::github::ReleasesClient;
use pactbox_up::registry::{Tool, host_target};
use pactbox_up::shell::{Shell, completions_script, env_script};
use pactbox_up::store::Store;
use pactbox_up::version::{Version, discover_version};

#[derive(Parser)]
#[command(
  name = "pactup",
  version,
  about = "Version manager for pact, chainweb-node, and pactbox-chainweb-miner"
)]
struct Cli {
  /// Managed tool (`pact`, `chainweb-node`, or `pactbox-chainweb-miner`).
  #[arg(long, global = true, default_value = "pact")]
  tool: String,

  #[command(subcommand)]
  command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
  /// Download, verify (`SHA256SUMS`), and install a release version.
  Install {
    /// Version to install (`0.1.0`, `latest`, or omitted to read version file).
    version: Option<String>,
  },
  /// Activate an installed version (or read `.pact-version` / `pact.toml`).
  Use {
    /// Version or alias to activate.
    version: Option<String>,
    /// Stay silent if no version file is found or version is already active.
    #[arg(long)]
    silent_if_unchanged: bool,
  },
  /// Set the `default` alias to an installed version and activate it.
  Default { version: String },
  /// Create a named alias pointing to an installed version.
  Alias { version: String, name: String },
  /// Remove a named alias.
  Unalias { name: String },
  /// List locally installed versions and aliases.
  Ls,
  /// List available releases from GitHub.
  LsRemote,
  /// Print the active version.
  Current,
  /// Print the path to the active binary.
  Which,
  /// Execute a tool binary with a specific version.
  Exec {
    /// Version or alias to run (defaults to discovered version file or active).
    #[arg(long)]
    using: Option<String>,
    /// Arguments passed to the tool binary.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    args: Vec<String>,
  },
  /// Print shell environment setup (`PATH` and optional `cd` hook).
  Env {
    #[arg(long)]
    shell: Option<String>,
    #[arg(long)]
    use_on_cd: bool,
  },
  /// Uninstall a locally installed version.
  Uninstall { version: String },
  /// Print shell completions.
  Completions { shell: String },
}

fn main() -> ExitCode {
  let cli = Cli::parse();
  match run(cli) {
    Ok(code) => code,
    Err(msg) => {
      eprintln!("pactup: {msg}");
      ExitCode::FAILURE
    },
  }
}

fn run(cli: Cli) -> Result<ExitCode, String> {
  let tool = Tool::parse(&cli.tool).ok_or_else(|| {
    format!(
      "unknown tool `{}`; expected one of: pact, chainweb-node, pactbox-chainweb-miner",
      cli.tool
    )
  })?;
  let store = Store::default_root()?;
  match cli.command {
    Cmd::Install { version } => cmd_install(&store, tool, version.as_deref()),
    Cmd::Use {
      version,
      silent_if_unchanged,
    } => cmd_use(&store, tool, version.as_deref(), silent_if_unchanged),
    Cmd::Default { version } => {
      let resolved = store.resolve_installed(tool, &version)?;
      store.set_alias(tool, &resolved, "default")?;
      store.activate(tool, &resolved)?;
      println!("Default {tool} set to {resolved}");
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Alias { version, name } => {
      let resolved = store.resolve_installed(tool, &version)?;
      store.set_alias(tool, &resolved, &name)?;
      println!("Aliased {tool} `{name}` -> {resolved}");
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Unalias { name } => {
      store.remove_alias(tool, &name)?;
      println!("Removed alias `{name}` for {tool}");
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Ls => cmd_ls(&store, tool),
    Cmd::LsRemote => cmd_ls_remote(&store, tool),
    Cmd::Current => {
      if let Some(v) = store.current(tool) {
        println!("{v}");
      } else {
        println!("none");
      }
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Which => {
      let Some(path) = store.which(tool)? else {
        return Err(format!("no active version of {tool}"));
      };
      println!("{}", path.display());
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Exec { using, args } => cmd_exec(&store, tool, using.as_deref(), &args),
    Cmd::Env { shell, use_on_cd } => {
      let sh = match shell {
        Some(name) => Shell::parse(&name).ok_or_else(|| format!("unsupported shell `{name}`"))?,
        None => Shell::detect(),
      };
      print!("{}", env_script(sh, &store.root, &store.bin_dir(), use_on_cd));
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Uninstall { version } => {
      let v = Version::parse(&version)?;
      store.uninstall(tool, &v)?;
      println!("Uninstalled {tool} {v}");
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Completions { shell } => {
      let sh = Shell::parse(&shell).ok_or_else(|| format!("unsupported shell `{shell}`"))?;
      print!("{}", completions_script(sh));
      Ok(ExitCode::SUCCESS)
    },
  }
}

fn cmd_install(store: &Store, tool: Tool, version: Option<&str>) -> Result<ExitCode, String> {
  let requested = if let Some(v) = version {
    v.to_owned()
  } else {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    discover_version(&cwd)?.map_or_else(|| "latest".to_owned(), |d| d.version)
  };
  let target = host_target()?;
  let client = ReleasesClient::new(store.cache_dir());
  let releases = client.list_releases(&tool.repo())?;
  let release = if requested == "latest" {
    releases
      .iter()
      .find(|r| !r.prerelease)
      .or_else(|| releases.first())
      .ok_or_else(|| format!("no releases found in {}", tool.repo()))?
  } else {
    let wanted = Version::parse(&requested)?;
    releases
      .iter()
      .find(|r| r.version == wanted)
      .ok_or_else(|| format!("release {wanted} not found in {}", tool.repo()))?
  };
  let installed = store.install_release(&client, tool, release, target)?;
  if store.current(tool).is_none() {
    store.set_alias(tool, &release.version, "default")?;
    store.activate(tool, &release.version)?;
  }
  println!("Installed {tool} {} at {}", release.version, installed.display());
  Ok(ExitCode::SUCCESS)
}

fn cmd_use(store: &Store, tool: Tool, version: Option<&str>, silent_if_unchanged: bool) -> Result<ExitCode, String> {
  let spec = if let Some(v) = version {
    v.to_owned()
  } else {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    match discover_version(&cwd)? {
      Some(found) => found.version,
      None if silent_if_unchanged => return Ok(ExitCode::SUCCESS),
      None => return Err("no version given and no pact.toml/.pact-version/.pactrc/package.json pin found".to_owned()),
    }
  };
  let resolved = store.resolve_installed(tool, &spec)?;
  if silent_if_unchanged && store.current(tool).as_ref() == Some(&resolved) {
    return Ok(ExitCode::SUCCESS);
  }
  store.activate(tool, &resolved)?;
  println!("Using {tool} {resolved}");
  Ok(ExitCode::SUCCESS)
}

fn cmd_ls(store: &Store, tool: Tool) -> Result<ExitCode, String> {
  let installed = store.installed(tool)?;
  let current = store.current(tool);
  let aliases = store.aliases(tool);
  if installed.is_empty() {
    println!("No versions of {tool} installed.");
    return Ok(ExitCode::SUCCESS);
  }
  for v in &installed {
    let marker = if current.as_ref() == Some(v) { "*" } else { " " };
    let names: Vec<&str> = aliases
      .iter()
      .filter_map(|(k, target)| (target == &v.to_string()).then_some(k.as_str()))
      .collect();
    if names.is_empty() {
      println!("{marker} {v}");
    } else {
      println!("{marker} {v} ({})", names.join(", "));
    }
  }
  Ok(ExitCode::SUCCESS)
}

fn cmd_ls_remote(store: &Store, tool: Tool) -> Result<ExitCode, String> {
  let client = ReleasesClient::new(store.cache_dir());
  let releases = client.list_releases(&tool.repo())?;
  for r in releases {
    if r.prerelease {
      println!("{} (prerelease)", r.version);
    } else {
      println!("{}", r.version);
    }
  }
  Ok(ExitCode::SUCCESS)
}

fn cmd_exec(store: &Store, tool: Tool, using: Option<&str>, args: &[String]) -> Result<ExitCode, String> {
  let version = if let Some(spec) = using {
    store.resolve_installed(tool, spec)?
  } else {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    if let Some(found) = discover_version(&cwd)? {
      store.resolve_installed(tool, &found.version)?
    } else {
      store
        .current(tool)
        .ok_or_else(|| format!("no active version of {tool}"))?
    }
  };
  let target = host_target()?;
  let bin = store.binary_path(tool, &version, target);
  if !bin.is_file() {
    return Err(format!("missing binary {}", bin.display()));
  }
  let status = Command::new(&bin)
    .args(args)
    .status()
    .map_err(|e| format!("running {}: {e}", bin.display()))?;
  Ok(match status.code() {
    Some(0) => ExitCode::SUCCESS,
    Some(n) => ExitCode::from(u8::try_from(n).unwrap_or(1)),
    None => ExitCode::FAILURE,
  })
}

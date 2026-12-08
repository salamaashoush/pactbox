//! `pactup` CLI entry point.

use std::io::{self, IsTerminal as _, Write as _};
use std::process::{Command, ExitCode};

use clap::{Parser, Subcommand};
use pactbox_up::github::ReleasesClient;
use pactbox_up::registry::{Profile, Tool, default_repo, host_target, parse_tool_list};
use pactbox_up::shell::{Shell, completions_script, env_script, remove_all_shell_profiles};
use pactbox_up::store::Store;
use pactbox_up::version::{Version, discover_version};
use pactbox_up::wizard::{InitOptions, ShellConfig, run_init, select_release};

#[derive(Parser)]
#[command(
  name = "pactup",
  version,
  about = "Installer and version manager for PactBox (pact, chainweb-node, pactbox-chainweb-miner, pactbox-chainweb-indexer)"
)]
struct Cli {
  /// Managed tool (`pact`, `chainweb-node`, `pactbox-chainweb-miner`, `pactbox-chainweb-indexer`, or `all`).
  #[arg(long, global = true, default_value = "pact")]
  tool: String,

  #[command(subcommand)]
  command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
  #[command(
    visible_alias = "setup",
    about = "Run the interactive PactBox setup wizard (installs pactup, binaries, and shell PATH)"
  )]
  Init {
    /// Disable confirmation prompts and accept defaults.
    #[arg(short = 'y', long)]
    yes: bool,
    /// Installation profile (`complete` installs all 4 binaries; `minimal` installs `pact` only).
    #[arg(long, default_value = "complete")]
    profile: String,
    /// Explicit comma-separated list of binaries to install (overrides `--profile`).
    #[arg(long)]
    tools: Option<String>,
    /// Release version to install (`latest` or e.g. `0.1.0`).
    #[arg(long = "release", alias = "version", default_value = "latest")]
    release: String,
    /// Do not modify shell profile files (`~/.zshrc`, `~/.bashrc`, etc.).
    #[arg(long)]
    no_modify_path: bool,
    /// Do not enable automatic version switching on `cd`.
    #[arg(long)]
    no_use_on_cd: bool,
    /// Shell to configure (`bash`, `zsh`, `fish`, `pwsh`; auto-detected by default).
    #[arg(long)]
    shell: Option<String>,
  },
  /// Download, verify (`SHA256SUMS`), and install a release version.
  Install {
    /// Version to install (`0.1.0`, `latest`, or omitted to read version file).
    version: Option<String>,
    #[arg(
      long,
      help = "Install all four PactBox binaries (pact, chainweb-node, pactbox-chainweb-miner, pactbox-chainweb-indexer)"
    )]
    all: bool,
  },
  #[command(
    visible_alias = "upgrade",
    about = "Update installed PactBox binaries (and pactup itself) to the latest release"
  )]
  Update {
    #[arg(
      long,
      help = "Install/update all four PactBox binaries even if not previously installed"
    )]
    all: bool,
    /// Skip self-updating `pactup`.
    #[arg(long)]
    no_self_update: bool,
  },
  #[command(
    visible_alias = "status",
    about = "Show host environment, PATH status, and installed/active PactBox binaries"
  )]
  Show,
  /// Activate an installed version (or read `.pact-version` / `pact.toml`).
  Use {
    /// Version or alias to activate.
    version: Option<String>,
    #[arg(long, help = "Apply to all installed PactBox tools")]
    all: bool,
    /// Stay silent if no version file is found or version is already active.
    #[arg(long)]
    silent_if_unchanged: bool,
  },
  /// Set the `default` alias to an installed version and activate it.
  Default {
    version: String,
    #[arg(long, help = "Apply to all installed PactBox tools")]
    all: bool,
  },
  /// Create a named alias pointing to an installed version.
  Alias { version: String, name: String },
  /// Remove a named alias.
  Unalias { name: String },
  /// List locally installed versions and aliases.
  Ls {
    #[arg(long, help = "Show installed versions for all PactBox tools")]
    all: bool,
  },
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
  Uninstall {
    version: String,
    #[arg(long, help = "Uninstall from all PactBox tools")]
    all: bool,
  },
  /// Manage `pactup` itself (`self update`, `self uninstall`).
  #[command(name = "self")]
  SelfManage {
    #[command(subcommand)]
    action: SelfAction,
  },
  /// Print shell completions.
  Completions { shell: String },
}

#[derive(Subcommand)]
enum SelfAction {
  /// Download, verify, and update `pactup` itself to the latest release.
  Update {
    /// Release version to update to (`latest` or e.g. `0.1.0`).
    #[arg(default_value = "latest")]
    version: String,
  },
  /// Remove `$PACTUP_DIR` and clean pactup entries from shell profiles.
  Uninstall {
    /// Skip confirmation prompt.
    #[arg(short = 'y', long)]
    yes: bool,
  },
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

fn invoked_as_init() -> bool {
  std::env::args()
    .next()
    .and_then(|arg| {
      std::path::Path::new(&arg)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_owned)
    })
    .is_some_and(|stem| stem.eq_ignore_ascii_case("pactup-init"))
}

fn resolve_tools(tool_flag: &str, all_flag: bool) -> Result<Vec<Tool>, String> {
  if all_flag || tool_flag.trim().eq_ignore_ascii_case("all") {
    return Ok(Tool::ALL.to_vec());
  }
  Ok(vec![parse_single_tool(tool_flag)?])
}

fn parse_single_tool(tool_flag: &str) -> Result<Tool, String> {
  Tool::parse(tool_flag).ok_or_else(|| {
    format!(
      "unknown tool `{tool_flag}`; expected one of: pact, chainweb-node, pactbox-chainweb-miner, pactbox-chainweb-indexer"
    )
  })
}

fn run(cli: Cli) -> Result<ExitCode, String> {
  let store = Store::default_root()?;
  let Some(command) = cli.command else {
    return run_default_entry(&store);
  };

  match command {
    Cmd::Init {
      yes,
      profile,
      tools,
      release,
      no_modify_path,
      no_use_on_cd,
      shell,
    } => cmd_init(
      &store,
      yes,
      &profile,
      tools.as_deref(),
      release,
      no_modify_path,
      no_use_on_cd,
      shell.as_deref(),
    ),
    Cmd::Install { version, all } => {
      let tools = resolve_tools(&cli.tool, all)?;
      cmd_install(&store, &tools, version.as_deref())
    },
    Cmd::Update { all, no_self_update } => cmd_update(&store, &cli.tool, all, !no_self_update),
    Cmd::Show => cmd_show(&store),
    Cmd::Use {
      version,
      all,
      silent_if_unchanged,
    } => {
      let tools = resolve_tools(&cli.tool, all)?;
      cmd_use(&store, &tools, version.as_deref(), silent_if_unchanged)
    },
    Cmd::Default { version, all } => cmd_default(&store, &cli.tool, &version, all),
    Cmd::Alias { version, name } => {
      let tool = parse_single_tool(&cli.tool)?;
      let resolved = store.resolve_installed(tool, &version)?;
      store.set_alias(tool, &resolved, &name)?;
      println!("Aliased {tool} `{name}` -> {resolved}");
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Unalias { name } => {
      let tool = parse_single_tool(&cli.tool)?;
      store.remove_alias(tool, &name)?;
      println!("Removed alias `{name}` for {tool}");
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Ls { all } => {
      let tools = resolve_tools(&cli.tool, all)?;
      cmd_ls(&store, &tools)
    },
    Cmd::LsRemote => cmd_ls_remote(&store),
    Cmd::Current => {
      let tool = parse_single_tool(&cli.tool)?;
      if let Some(v) = store.current(tool) {
        println!("{v}");
      } else {
        println!("none");
      }
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Which => {
      let tool = parse_single_tool(&cli.tool)?;
      let Some(path) = store.which(tool)? else {
        return Err(format!("no active version of {tool}"));
      };
      println!("{}", path.display());
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Exec { using, args } => {
      let tool = parse_single_tool(&cli.tool)?;
      cmd_exec(&store, tool, using.as_deref(), &args)
    },
    Cmd::Env { shell, use_on_cd } => {
      let sh = match shell {
        Some(name) => Shell::parse(&name).ok_or_else(|| format!("unsupported shell `{name}`"))?,
        None => Shell::detect(),
      };
      print!("{}", env_script(sh, &store.root, &store.bin_dir(), use_on_cd));
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Uninstall { version, all } => cmd_uninstall(&store, &cli.tool, &version, all),
    Cmd::SelfManage { action } => match action {
      SelfAction::Update { version } => cmd_self_update(&store, &version),
      SelfAction::Uninstall { yes } => cmd_self_uninstall(&store, yes),
    },
    Cmd::Completions { shell } => {
      let sh = Shell::parse(&shell).ok_or_else(|| format!("unsupported shell `{shell}`"))?;
      print!("{}", completions_script(sh));
      Ok(ExitCode::SUCCESS)
    },
  }
}

#[expect(clippy::too_many_arguments, reason = "maps directly from CLI flags on `pactup init`")]
fn cmd_init(
  store: &Store,
  yes: bool,
  profile: &str,
  tools: Option<&str>,
  release: String,
  no_modify_path: bool,
  no_use_on_cd: bool,
  shell: Option<&str>,
) -> Result<ExitCode, String> {
  let parsed_profile =
    Profile::parse(profile).ok_or_else(|| format!("unknown profile `{profile}`; expected `complete` or `minimal`"))?;
  let parsed_tools = tools.map(parse_tool_list).transpose()?;
  let parsed_shell = match shell {
    Some(name) => Shell::parse(name).ok_or_else(|| format!("unsupported shell `{name}`"))?,
    None => Shell::detect(),
  };
  let _ = run_init(
    store,
    InitOptions {
      yes,
      profile: parsed_profile,
      tools: parsed_tools,
      version: release,
      shell_config: ShellConfig::from_flags(!no_modify_path, !no_use_on_cd),
      shell: parsed_shell,
      install_self: true,
    },
  )?;
  Ok(ExitCode::SUCCESS)
}

fn cmd_default(store: &Store, tool_flag: &str, version: &str, all: bool) -> Result<ExitCode, String> {
  for tool in resolve_tools(tool_flag, all)? {
    let resolved = store.resolve_installed(tool, version)?;
    store.set_alias(tool, &resolved, "default")?;
    store.activate(tool, &resolved)?;
    println!("Default {tool} set to {resolved}");
  }
  Ok(ExitCode::SUCCESS)
}

fn cmd_uninstall(store: &Store, tool_flag: &str, version: &str, all: bool) -> Result<ExitCode, String> {
  let v = Version::parse(version)?;
  for tool in resolve_tools(tool_flag, all)? {
    if all && !store.version_dir(tool, &v).is_dir() {
      continue;
    }
    store.uninstall(tool, &v)?;
    println!("Uninstalled {tool} {v}");
  }
  Ok(ExitCode::SUCCESS)
}

fn run_default_entry(store: &Store) -> Result<ExitCode, String> {
  if invoked_as_init() || (!store.has_any_installed() && io::stdin().is_terminal()) {
    let _ = run_init(
      store,
      InitOptions {
        yes: false,
        profile: Profile::Complete,
        tools: None,
        version: "latest".to_owned(),
        shell_config: ShellConfig::AutoSwitch,
        shell: Shell::detect(),
        install_self: true,
      },
    )?;
    return Ok(ExitCode::SUCCESS);
  }
  if store.has_any_installed() {
    return cmd_show(store);
  }
  println!("No PactBox binaries installed yet.");
  println!("Run `pactup init` for the interactive setup wizard, or `pactup install --all latest`.");
  Ok(ExitCode::SUCCESS)
}

fn cmd_install(store: &Store, tools: &[Tool], version: Option<&str>) -> Result<ExitCode, String> {
  let requested = if let Some(v) = version {
    v.to_owned()
  } else {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    discover_version(&cwd)?.map_or_else(|| "latest".to_owned(), |d| d.version)
  };
  let target = host_target()?;
  let repo = default_repo();
  let client = ReleasesClient::new(store.cache_dir());
  let releases = client.list_releases(&repo)?;
  let release = select_release(&releases, &requested, &repo)?;

  let installed = store.install_tools(&client, tools, release, target)?;
  for (tool, path) in installed {
    if store.current(tool).is_none() {
      store.set_alias(tool, &release.version, "default")?;
      store.activate(tool, &release.version)?;
    }
    println!("Installed {tool} {} at {}", release.version, path.display());
  }
  Ok(ExitCode::SUCCESS)
}

fn cmd_update(store: &Store, tool_flag: &str, all: bool, update_self: bool) -> Result<ExitCode, String> {
  let target = host_target()?;
  let repo = default_repo();
  let client = ReleasesClient::new(store.cache_dir());
  let releases = client.list_releases(&repo)?;
  let release = select_release(&releases, "latest", &repo)?;

  let tools: Vec<Tool> = if all || tool_flag.trim().eq_ignore_ascii_case("all") {
    Tool::ALL.to_vec()
  } else {
    let installed_tools: Vec<Tool> = Tool::ALL
      .iter()
      .copied()
      .filter(|&t| store.installed(t).is_ok_and(|vs| !vs.is_empty()))
      .collect();
    if installed_tools.is_empty() {
      Tool::ALL.to_vec()
    } else {
      installed_tools
    }
  };

  let installed = store.install_tools(&client, &tools, release, target)?;
  for (tool, path) in installed {
    store.set_alias(tool, &release.version, "default")?;
    store.activate(tool, &release.version)?;
    println!("Updated {tool} -> {} ({})", release.version, path.display());
  }

  if update_self {
    let dest = store.self_update(&client, release, target)?;
    println!("Updated pactup -> {} ({})", release.version, dest.display());
  }
  Ok(ExitCode::SUCCESS)
}

fn cmd_show(store: &Store) -> Result<ExitCode, String> {
  let target = host_target().unwrap_or("unknown");
  let on_path = if store.is_bin_on_path() {
    "yes"
  } else {
    "no (run `pactup init` or source `~/.pactup/env`)"
  };
  println!("PactBox toolchain status");
  println!("  host target: {target}");
  println!("  pactup:      {}", env!("CARGO_PKG_VERSION"));
  println!("  store dir:   {}", store.root.display());
  println!("  bin on PATH: {on_path}");

  if let Ok(cwd) = std::env::current_dir()
    && let Ok(Some(pin)) = discover_version(&cwd)
  {
    println!("  project pin: {} (from {})", pin.version, pin.source.display());
  }

  println!("\nManaged binaries:");
  for tool in Tool::ALL {
    let installed = store.installed(tool)?;
    let current = store.current(tool);
    if installed.is_empty() {
      println!("  {:<26} not installed", tool.name());
    } else {
      let active = current.map_or_else(|| "none".to_owned(), |v| v.to_string());
      let list = installed.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
      println!("  {:<26} active: {:<10} installed: {list}", tool.name(), active);
    }
  }
  Ok(ExitCode::SUCCESS)
}

fn cmd_use(
  store: &Store,
  tools: &[Tool],
  version: Option<&str>,
  silent_if_unchanged: bool,
) -> Result<ExitCode, String> {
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
  let multi = tools.len() > 1;
  for &tool in tools {
    if multi && store.installed(tool)?.is_empty() {
      continue;
    }
    let resolved = store.resolve_installed(tool, &spec)?;
    if silent_if_unchanged && store.current(tool).as_ref() == Some(&resolved) {
      continue;
    }
    store.activate(tool, &resolved)?;
    println!("Using {tool} {resolved}");
  }
  Ok(ExitCode::SUCCESS)
}

fn cmd_ls(store: &Store, tools: &[Tool]) -> Result<ExitCode, String> {
  let multi = tools.len() > 1;
  for (idx, &tool) in tools.iter().enumerate() {
    if multi {
      if idx > 0 {
        println!();
      }
      println!("{tool}:");
    }
    let installed = store.installed(tool)?;
    let current = store.current(tool);
    let aliases = store.aliases(tool);
    if installed.is_empty() {
      if multi {
        println!("  (none)");
      } else {
        println!("No versions of {tool} installed.");
      }
      continue;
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
  }
  Ok(ExitCode::SUCCESS)
}

fn cmd_ls_remote(store: &Store) -> Result<ExitCode, String> {
  let repo = default_repo();
  let client = ReleasesClient::new(store.cache_dir());
  let releases = client.list_releases(&repo)?;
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

fn cmd_self_update(store: &Store, requested: &str) -> Result<ExitCode, String> {
  let target = host_target()?;
  let repo = default_repo();
  let client = ReleasesClient::new(store.cache_dir());
  let releases = client.list_releases(&repo)?;
  let release = select_release(&releases, requested, &repo)?;
  let dest = store.self_update(&client, release, target)?;
  println!("Updated pactup to {} at {}", release.version, dest.display());
  Ok(ExitCode::SUCCESS)
}

fn cmd_self_uninstall(store: &Store, yes: bool) -> Result<ExitCode, String> {
  if !yes {
    print!(
      "This will remove `{}` and clean pactup blocks from your shell profiles. Continue? [y/N]: ",
      store.root.display()
    );
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    io::stdin().read_line(&mut line).map_err(|e| e.to_string())?;
    if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
      println!("Uninstall cancelled.");
      return Ok(ExitCode::SUCCESS);
    }
  }
  let cleaned = remove_all_shell_profiles()?;
  for path in cleaned {
    println!("Removed pactup block from {}", path.display());
  }
  store.remove_store()?;
  println!("Removed {}", store.root.display());
  println!("PactBox has been uninstalled.");
  Ok(ExitCode::SUCCESS)
}

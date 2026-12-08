//! `pactup` CLI entry point.

use std::io::{self, IsTerminal as _, Write as _};
use std::process::{Command, ExitCode};

use clap::{Parser, Subcommand};
use pactbox_up::github::ReleasesClient;
use pactbox_up::registry::{Profile, Tool, default_repo, host_target, parse_tool_list};
use pactbox_up::shell::{Shell, completions_script, env_script, remove_all_shell_profiles};
use pactbox_up::store::Store;
use pactbox_up::ui::{self, ColorMode, PromptError, Table};
use pactbox_up::version::{Version, discover_version};
use pactbox_up::wizard::{InitOptions, ShellConfig, run_init, select_release};
use pactbox_up::{out, outln};

#[derive(Parser)]
#[command(
  name = "pactup",
  version,
  about = "Installer and version manager for PactBox (pact, chainweb-node, pactbox-chainweb-miner, pactbox-chainweb-indexer)",
  styles = ui::clap_styles(),
  max_term_width = 100
)]
struct Cli {
  /// Managed tool (`pact`, `chainweb-node`, `pactbox-chainweb-miner`, `pactbox-chainweb-indexer`, or `all`).
  #[arg(long, global = true, default_value = "pact", help_heading = "Global")]
  tool: String,

  /// When to use terminal colours: auto, always, or never.
  #[arg(long, value_enum, global = true, default_value_t = ColorMode::Auto, help_heading = "Global")]
  color: ColorMode,

  /// Suppress incidental notes and hints.
  #[arg(short, long, global = true, help_heading = "Global")]
  quiet: bool,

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
  Show {
    /// Emit machine-readable JSON.
    #[arg(long)]
    json: bool,
  },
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
    /// Emit machine-readable JSON.
    #[arg(long)]
    json: bool,
  },
  /// List available releases from GitHub.
  LsRemote {
    /// Emit machine-readable JSON.
    #[arg(long)]
    json: bool,
  },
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
  ui::init(cli.color, cli.quiet);
  match run(cli) {
    Ok(code) => code,
    Err(msg) => {
      ui::print_error(&msg);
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
    Cmd::Show { json } => cmd_show(&store, json),
    Cmd::Use {
      version,
      all,
      silent_if_unchanged,
    } => {
      let tools = resolve_tools(&cli.tool, all)?;
      cmd_use(&store, &tools, version.as_deref(), silent_if_unchanged)
    },
    Cmd::Default { version, all } => cmd_default(&store, &cli.tool, &version, all),
    Cmd::Alias { version, name } => cmd_alias(&store, &cli.tool, &version, &name),
    Cmd::Unalias { name } => cmd_unalias(&store, &cli.tool, &name),
    Cmd::Ls { all, json } => {
      let tools = resolve_tools(&cli.tool, all)?;
      cmd_ls(&store, &tools, json)
    },
    Cmd::LsRemote { json } => cmd_ls_remote(&store, &cli.tool, json),
    Cmd::Current => {
      let tool = parse_single_tool(&cli.tool)?;
      if let Some(v) = store.current(tool) {
        outln!("{v}");
      } else {
        outln!("none");
      }
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Which => {
      let tool = parse_single_tool(&cli.tool)?;
      let Some(path) = store.which(tool)? else {
        return Err(format!("no active version of {tool}"));
      };
      outln!("{}", path.display());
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
      out!("{}", env_script(sh, &store.root, &store.bin_dir(), use_on_cd));
      Ok(ExitCode::SUCCESS)
    },
    Cmd::Uninstall { version, all } => cmd_uninstall(&store, &cli.tool, &version, all),
    Cmd::SelfManage { action } => match action {
      SelfAction::Update { version } => cmd_self_update(&store, &version),
      SelfAction::Uninstall { yes } => cmd_self_uninstall(&store, yes),
    },
    Cmd::Completions { shell } => {
      let sh = Shell::parse(&shell).ok_or_else(|| format!("unsupported shell `{shell}`"))?;
      out!("{}", completions_script(sh));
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

fn cmd_alias(store: &Store, tool_flag: &str, version: &str, name: &str) -> Result<ExitCode, String> {
  let tool = parse_single_tool(tool_flag)?;
  let resolved = store.resolve_installed(tool, version)?;
  store.set_alias(tool, &resolved, name)?;
  outln!(
    "{}",
    ui::success(&format!(
      "Aliased {} {} → {}",
      ui::bold(tool.name()),
      ui::cyan(name),
      ui::cyan(&resolved.to_string())
    ))
  );
  Ok(ExitCode::SUCCESS)
}

fn cmd_unalias(store: &Store, tool_flag: &str, name: &str) -> Result<ExitCode, String> {
  let tool = parse_single_tool(tool_flag)?;
  store.remove_alias(tool, name)?;
  outln!(
    "{}",
    ui::success(&format!(
      "Removed alias {} for {}",
      ui::cyan(name),
      ui::bold(tool.name())
    ))
  );
  Ok(ExitCode::SUCCESS)
}

fn cmd_default(store: &Store, tool_flag: &str, version: &str, all: bool) -> Result<ExitCode, String> {
  for tool in resolve_tools(tool_flag, all)? {
    let resolved = store.resolve_installed(tool, version)?;
    store.set_alias(tool, &resolved, "default")?;
    store.activate(tool, &resolved)?;
    outln!(
      "{}",
      ui::success(&format!(
        "Default {} set to {}",
        ui::bold(tool.name()),
        ui::cyan(&resolved.to_string())
      ))
    );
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
    outln!(
      "{}",
      ui::success(&format!(
        "Uninstalled {} {}",
        ui::bold(tool.name()),
        ui::cyan(&v.to_string())
      ))
    );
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
    return cmd_show(store, false);
  }
  outln!("{}", ui::info("No PactBox binaries installed yet."));
  ui::print_next_steps(&[
    ("Interactive setup", "pactup init"),
    ("Install all", "pactup install --all latest"),
  ]);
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
    outln!(
      "{}",
      ui::success(&format!(
        "Installed {} {} at {}",
        ui::bold(tool.name()),
        ui::cyan(&release.version.to_string()),
        ui::path(&path.display().to_string())
      ))
    );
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
    outln!(
      "{}",
      ui::success(&format!(
        "Updated {} {} at {}",
        ui::bold(tool.name()),
        ui::cyan(&release.version.to_string()),
        ui::path(&path.display().to_string())
      ))
    );
  }

  if update_self {
    let dest = store.self_update(&client, release, target)?;
    outln!(
      "{}",
      ui::success(&format!(
        "Updated {} {} at {}",
        ui::bold("pactup"),
        ui::cyan(&release.version.to_string()),
        ui::path(&dest.display().to_string())
      ))
    );
  }
  Ok(ExitCode::SUCCESS)
}

type ToolSnapshot = (
  Tool,
  Option<Version>,
  Vec<Version>,
  std::collections::BTreeMap<String, String>,
);

fn print_show_json(
  store: &Store,
  target: &str,
  on_path: bool,
  pin: Option<&pactbox_up::version::DiscoveredVersion>,
  tool_rows: &[ToolSnapshot],
) -> Result<(), String> {
  let tools_json: Vec<serde_json::Value> = tool_rows
    .iter()
    .map(|(tool, current, installed, aliases)| {
      serde_json::json!({
        "name": tool.name(),
        "active": current.as_ref().map(ToString::to_string),
        "installed": installed.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "aliases": aliases,
      })
    })
    .collect();
  let pin_json = pin.map(|p| {
    serde_json::json!({
      "version": p.version,
      "source": p.source.display().to_string(),
    })
  });
  let payload = serde_json::json!({
    "host_target": target,
    "pactup_version": env!("CARGO_PKG_VERSION"),
    "store_dir": store.root.display().to_string(),
    "bin_dir": store.bin_dir().display().to_string(),
    "bin_on_path": on_path,
    "project_pin": pin_json,
    "tools": tools_json,
  });
  let text = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
  outln!("{text}");
  Ok(())
}

fn cmd_show(store: &Store, json: bool) -> Result<ExitCode, String> {
  let target = host_target().unwrap_or("unknown");
  let on_path = store.is_bin_on_path();
  let pin = std::env::current_dir()
    .ok()
    .and_then(|cwd| discover_version(&cwd).ok().flatten());

  let mut tool_rows: Vec<ToolSnapshot> = Vec::with_capacity(Tool::ALL.len());
  for tool in Tool::ALL {
    let installed = store.installed(tool)?;
    let current = store.current(tool);
    let aliases = store.aliases(tool);
    tool_rows.push((tool, current, installed, aliases));
  }

  if json {
    print_show_json(store, target, on_path, pin.as_ref(), &tool_rows)?;
    return Ok(ExitCode::SUCCESS);
  }

  let active_summary = store
    .current(Tool::Pact)
    .or_else(|| tool_rows.iter().find_map(|(_, cur, _, _)| cur.clone()))
    .map_or_else(|| ui::dim("none"), |v| ui::green(&v.to_string()));
  let path_status = if on_path {
    ui::success(&ui::green("in PATH"))
  } else {
    ui::warning(&ui::yellow("not in PATH"))
  };

  ui::print_header("PactBox Toolchain");
  let key_w = 8;
  ui::print_kv("Host", target, key_w);
  ui::print_kv("Pactup", &ui::cyan(&format!("v{}", env!("CARGO_PKG_VERSION"))), key_w);
  ui::print_kv("Store", &ui::path(&store.root.display().to_string()), key_w);
  ui::print_kv("Active", &active_summary, key_w);
  ui::print_kv("PATH", &path_status, key_w);
  if let Some(found) = pin {
    ui::print_kv(
      "Pin",
      &format!(
        "{} {}",
        ui::cyan(&found.version),
        ui::dim(&format!("({})", found.source.display()))
      ),
      key_w,
    );
  }

  ui::print_section("Managed Binaries");
  let mut table = Table::new(&["Tool", "Active", "Installed"]).flex(2);
  for (tool, current, installed, _) in &tool_rows {
    let tool_cell = if installed.is_empty() {
      ui::dim(tool.name())
    } else {
      ui::bold(tool.name())
    };
    let active_cell = match current {
      Some(v) => ui::green(&v.to_string()),
      None if installed.is_empty() => ui::dim("—"),
      None => ui::dim("none"),
    };
    let installed_cell = if installed.is_empty() {
      ui::dim("not installed")
    } else {
      installed.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
    };
    table.row([tool_cell, active_cell, installed_cell]);
  }
  table.print();

  let any_installed = tool_rows.iter().any(|(_, _, vs, _)| !vs.is_empty());
  if !any_installed {
    ui::print_next_steps(&[
      ("Setup wizard", "pactup init"),
      ("Install all", "pactup install --all latest"),
    ]);
  } else if !on_path {
    let hint = Shell::detect().source_hint(&store.root);
    ui::print_next_steps(&[("Load PATH", &hint), ("Configure shell", "pactup init")]);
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
    outln!(
      "{}",
      ui::success(&format!(
        "Using {} {}",
        ui::bold(tool.name()),
        ui::cyan(&resolved.to_string())
      ))
    );
  }
  Ok(ExitCode::SUCCESS)
}

fn cmd_ls(store: &Store, tools: &[Tool], json: bool) -> Result<ExitCode, String> {
  if json {
    let mut entries = Vec::with_capacity(tools.len());
    for &tool in tools {
      let installed = store.installed(tool)?;
      let current = store.current(tool);
      let aliases = store.aliases(tool);
      entries.push(serde_json::json!({
        "name": tool.name(),
        "active": current.as_ref().map(ToString::to_string),
        "installed": installed.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "aliases": aliases,
      }));
    }
    let payload = serde_json::json!({ "tools": entries });
    let text = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
    outln!("{text}");
    return Ok(ExitCode::SUCCESS);
  }

  let multi = tools.len() > 1;
  let mut any_installed = false;
  for (idx, &tool) in tools.iter().enumerate() {
    let title = format!("{tool} versions");
    if idx == 0 {
      ui::print_header(&title);
    } else {
      ui::print_section(&title);
    }
    let installed = store.installed(tool)?;
    let current = store.current(tool);
    let aliases = store.aliases(tool);
    if installed.is_empty() {
      outln!("  {}", ui::info("no versions installed"));
      continue;
    }
    any_installed = true;
    let mut table = Table::new(&["Version", "Aliases"]).flex(1);
    for v in &installed {
      let ver_str = v.to_string();
      let ver_cell = if current.as_ref() == Some(v) {
        format!("{} {}", ui::glyph_ok(), ui::green(&ver_str))
      } else {
        format!("  {ver_str}")
      };
      let names: Vec<String> = aliases
        .iter()
        .filter(|(_, target)| target.as_str() == ver_str)
        .map(|(k, _)| ui::cyan(&format!("({k})")))
        .collect();
      let alias_cell = if names.is_empty() {
        ui::dim("—")
      } else {
        names.join(" ")
      };
      table.row([ver_cell, alias_cell]);
    }
    table.print();
  }

  if !any_installed {
    let install_cmd = if multi {
      "pactup install --all latest"
    } else {
      "pactup install latest"
    };
    ui::print_next_steps(&[("Install latest", install_cmd), ("List releases", "pactup ls-remote")]);
  }
  Ok(ExitCode::SUCCESS)
}

fn cmd_ls_remote(store: &Store, tool_flag: &str, json: bool) -> Result<ExitCode, String> {
  let repo = default_repo();
  let client = ReleasesClient::new(store.cache_dir());
  let releases = client.list_releases(&repo)?;
  let ref_tool = Tool::parse(tool_flag).unwrap_or(Tool::Pact);
  let local = store.installed(ref_tool).unwrap_or_default();
  let latest = releases.iter().find(|r| !r.prerelease).map(|r| &r.version);

  if json {
    let rows: Vec<serde_json::Value> = releases
      .iter()
      .map(|r| {
        serde_json::json!({
          "version": r.version.to_string(),
          "tag": r.tag,
          "prerelease": r.prerelease,
          "latest": latest == Some(&r.version),
          "installed": local.contains(&r.version),
        })
      })
      .collect();
    let payload = serde_json::json!({
      "repo": repo,
      "latest": latest.map(ToString::to_string),
      "releases": rows,
    });
    let text = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
    outln!("{text}");
    return Ok(ExitCode::SUCCESS);
  }

  ui::print_header(&format!("Remote Releases ({repo})"));
  if releases.is_empty() {
    outln!("  {}", ui::info("no releases found"));
    return Ok(ExitCode::SUCCESS);
  }

  let mut table = Table::new(&["Version", "Release", "Local"]);
  for r in &releases {
    let is_latest = latest == Some(&r.version);
    let is_installed = local.contains(&r.version);
    let ver_str = r.version.to_string();
    let version_cell = if is_latest {
      ui::green(&ver_str)
    } else if is_installed {
      ui::cyan(&ver_str)
    } else if r.prerelease {
      ui::dim(&ver_str)
    } else {
      ver_str
    };
    let release_cell = if is_latest {
      if ui::is_rich_tty() {
        ui::badge_ok("latest")
      } else {
        "latest".to_owned()
      }
    } else if r.prerelease {
      ui::dim("prerelease")
    } else {
      ui::dim("stable")
    };
    let local_cell = if is_installed {
      if ui::is_rich_tty() {
        ui::badge_info("installed")
      } else {
        "installed".to_owned()
      }
    } else {
      ui::dim("—")
    };
    table.row([version_cell, release_cell, local_cell]);
  }
  table.print();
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
  outln!(
    "{}",
    ui::success(&format!(
      "Updated {} to {} at {}",
      ui::bold("pactup"),
      ui::cyan(&release.version.to_string()),
      ui::path(&dest.display().to_string())
    ))
  );
  Ok(ExitCode::SUCCESS)
}

fn cmd_self_uninstall(store: &Store, yes: bool) -> Result<ExitCode, String> {
  if !yes {
    let confirmed = if ui::is_rich_tty() && io::stdin().is_terminal() {
      let question = format!(
        "Remove {} and clean pactup blocks from shell profiles?",
        ui::path(&store.root.display().to_string())
      );
      match ui::confirm(&question, false) {
        Ok(val) => val,
        Err(PromptError::Cancelled) => false,
        Err(PromptError::Io(e)) => return Err(format!("terminal I/O error: {e}")),
      }
    } else {
      out!(
        "This will remove `{}` and clean pactup blocks from your shell profiles. Continue? [y/N]: ",
        store.root.display()
      );
      io::stdout().flush().map_err(|e| e.to_string())?;
      let mut line = String::new();
      io::stdin().read_line(&mut line).map_err(|e| e.to_string())?;
      matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
    };
    if !confirmed {
      outln!("{}", ui::warning("Uninstall cancelled."));
      return Ok(ExitCode::SUCCESS);
    }
  }
  let cleaned = remove_all_shell_profiles()?;
  for path in cleaned {
    outln!(
      "{}",
      ui::success(&format!(
        "Removed pactup block from {}",
        ui::path(&path.display().to_string())
      ))
    );
  }
  store.remove_store()?;
  outln!(
    "{}",
    ui::success(&format!("Removed {}", ui::path(&store.root.display().to_string())))
  );
  outln!("{}", ui::success("PactBox has been uninstalled."));
  Ok(ExitCode::SUCCESS)
}

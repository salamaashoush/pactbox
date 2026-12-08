//! Interactive setup wizard (`pactup init` / `pactup setup`).
//!
//! Uses a Clack-style arrow-key wizard with `PactBox` Emerald & Braided Cyan
//! styling on interactive human terminals, and falls back to clean plain-text
//! prompts/output on pipes, CI, `--color never`, and coding-agent harnesses.

use std::io::{self, BufRead, IsTerminal as _, Write};
use std::path::PathBuf;
use std::process::Command;

use crate::github::{Release, ReleasesClient};
use crate::registry::{Profile, Tool, default_repo, host_target, parse_tool_list};
use crate::shell::{Shell, configure_shell_profile, write_env_files};
use crate::store::Store;
use crate::ui::{self, Prompt, PromptError, SelectItem};
use crate::version::Version;

/// How `pactup init` should configure shell profiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellConfig {
  /// Add `~/.pactup/bin` to `PATH` and enable `--use-on-cd` version switching.
  AutoSwitch,
  /// Add `~/.pactup/bin` to `PATH` without a `cd` hook.
  PathOnly,
  /// Write `~/.pactup/env*` files only; leave shell profile files untouched.
  Manual,
}

impl ShellConfig {
  #[must_use]
  pub const fn from_flags(modify_path: bool, use_on_cd: bool) -> Self {
    if !modify_path {
      Self::Manual
    } else if use_on_cd {
      Self::AutoSwitch
    } else {
      Self::PathOnly
    }
  }

  #[must_use]
  pub const fn modify_path(self) -> bool {
    !matches!(self, Self::Manual)
  }

  #[must_use]
  pub const fn use_on_cd(self) -> bool {
    matches!(self, Self::AutoSwitch)
  }
}

/// User-supplied flags for `pactup init`.
#[derive(Clone, Debug)]
pub struct InitOptions {
  pub yes: bool,
  pub profile: Profile,
  pub tools: Option<Vec<Tool>>,
  pub version: String,
  pub shell_config: ShellConfig,
  pub shell: Shell,
  pub install_self: bool,
}

impl InitOptions {
  #[must_use]
  pub fn resolved_tools(&self) -> Vec<Tool> {
    self.tools.clone().unwrap_or_else(|| self.profile.tools())
  }
}

/// Finalized installation plan after any interactive customization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedPlan {
  pub tools: Vec<Tool>,
  pub version: String,
  pub shell_config: ShellConfig,
  pub shell: Shell,
  pub install_self: bool,
}

/// Result of running `execute_plan`.
#[derive(Clone, Debug)]
pub struct InitSummary {
  pub version: Version,
  pub installed: Vec<(Tool, PathBuf)>,
  pub updated_profiles: Vec<PathBuf>,
}

/// Runs `pactup init` interactively (when stdin is a TTY and `!opts.yes`) or non-interactively.
///
/// # Errors
///
/// Unsupported host target, network/verification error, or I/O error.
pub fn run_init(store: &Store, opts: InitOptions) -> Result<Option<InitSummary>, String> {
  let target = host_target()?;
  let client = ReleasesClient::new(store.cache_dir());
  let interactive = !opts.yes && io::stdin().is_terminal();

  if ui::is_rich_tty() {
    let prompt = Prompt::new();
    prompt.intro("PactBox", env!("CARGO_PKG_VERSION"), "Toolchain setup");
    let plan = if interactive {
      let Some(plan) = run_rich_wizard(&prompt, opts, target, store)? else {
        prompt.cancel("Installation cancelled.");
        return Ok(None);
      };
      plan
    } else {
      let plan = plan_from_opts(opts);
      print_rich_plan_card(&prompt, &plan, target, store);
      plan
    };
    let summary = execute_plan_rich(store, &client, &plan, target, &prompt)?;
    return Ok(Some(summary));
  }

  let mut stdout = io::stdout().lock();
  let plan = if interactive {
    let mut stdin = io::stdin().lock();
    let Some(plan) = prompt_wizard(opts, target, store, &mut stdin, &mut stdout)? else {
      let _ = writeln!(stdout, "Installation cancelled.");
      return Ok(None);
    };
    plan
  } else {
    plan_from_opts(opts)
  };

  let summary = execute_plan(store, &client, &plan, target, &mut stdout)?;
  Ok(Some(summary))
}

fn plan_from_opts(opts: InitOptions) -> ResolvedPlan {
  ResolvedPlan {
    tools: opts.resolved_tools(),
    version: opts.version,
    shell_config: opts.shell_config,
    shell: opts.shell,
    install_self: opts.install_self,
  }
}

fn run_rich_wizard(
  prompt: &Prompt,
  opts: InitOptions,
  target: &str,
  store: &Store,
) -> Result<Option<ResolvedPlan>, String> {
  let mut plan = plan_from_opts(opts);

  loop {
    print_rich_plan_card(prompt, &plan, target, store);
    let choices = [
      SelectItem::new("Install now", Some("selected binaries & shell config")).with_badge("recommended"),
      SelectItem::new("Customize installation", Some("change profile, version, or shell")),
      SelectItem::new("Cancel", Some("exit without changes")),
    ];
    match prompt.select("Proceed with installation?", &choices, 0) {
      Ok(0) => return Ok(Some(plan)),
      Ok(1) => {
        if !customize_rich_plan(prompt, &mut plan)? {
          return Ok(None);
        }
      },
      Ok(_) | Err(PromptError::Cancelled) => return Ok(None),
      Err(PromptError::Io(e)) => return Err(io_err(&e)),
    }
  }
}

fn customize_rich_plan(prompt: &Prompt, plan: &mut ResolvedPlan) -> Result<bool, String> {
  let default_profile = if plan.tools.len() == Tool::ALL.len() {
    0
  } else if plan.tools == [Tool::Pact] {
    1
  } else {
    2
  };
  let profiles = [
    SelectItem::new("Complete", Some("pact, chainweb-node, miner & indexer")).with_badge("recommended"),
    SelectItem::new("Minimal", Some("pact CLI only")),
    SelectItem::new("Custom", Some("enter comma-separated binaries")),
  ];
  match prompt.select("Installation profile", &profiles, default_profile) {
    Ok(0) => plan.tools = Profile::Complete.tools(),
    Ok(1) => plan.tools = Profile::Minimal.tools(),
    Ok(_) => {
      let current = format_tool_list(&plan.tools);
      let raw = match prompt.text("Binaries to install", &current, |v| parse_tool_list(v).map(|_| ())) {
        Ok(v) => v,
        Err(PromptError::Cancelled) => return Ok(false),
        Err(PromptError::Io(e)) => return Err(io_err(&e)),
      };
      plan.tools = parse_tool_list(&raw)?;
    },
    Err(PromptError::Cancelled) => return Ok(false),
    Err(PromptError::Io(e)) => return Err(io_err(&e)),
  }

  let version = match prompt.text("Release version", &plan.version, |v| {
    if v.eq_ignore_ascii_case("latest") {
      Ok(())
    } else {
      Version::parse(v).map(|_| ())
    }
  }) {
    Ok(v) => v,
    Err(PromptError::Cancelled) => return Ok(false),
    Err(PromptError::Io(e)) => return Err(io_err(&e)),
  };
  plan.version = if version.eq_ignore_ascii_case("latest") {
    "latest".to_owned()
  } else {
    Version::parse(&version)?.to_string()
  };

  let default_shell_cfg = match plan.shell_config {
    ShellConfig::AutoSwitch => 0,
    ShellConfig::PathOnly => 1,
    ShellConfig::Manual => 2,
  };
  let shell_cfgs = [
    SelectItem::new(
      "PATH + auto-switch on cd",
      Some("updates shell profile & switches per project"),
    )
    .with_badge("recommended"),
    SelectItem::new("PATH only", Some("updates shell profile without cd hook")),
    SelectItem::new("Manual", Some("writes env files only; profile untouched")),
  ];
  match prompt.select("Shell configuration", &shell_cfgs, default_shell_cfg) {
    Ok(0) => plan.shell_config = ShellConfig::AutoSwitch,
    Ok(1) => plan.shell_config = ShellConfig::PathOnly,
    Ok(_) => plan.shell_config = ShellConfig::Manual,
    Err(PromptError::Cancelled) => return Ok(false),
    Err(PromptError::Io(e)) => return Err(io_err(&e)),
  }

  if plan.shell_config.modify_path() {
    let detected = Shell::detect();
    let shells = [Shell::Zsh, Shell::Bash, Shell::Fish, Shell::Pwsh];
    let default_idx = shells.iter().position(|&s| s == plan.shell).unwrap_or(0);
    let items: Vec<SelectItem<'_>> = shells
      .iter()
      .map(|&s| {
        let item = SelectItem::new(s.name(), None);
        if s == detected {
          item.with_badge("detected")
        } else {
          item
        }
      })
      .collect();
    match prompt.select("Target shell", &items, default_idx) {
      Ok(idx) => {
        if let Some(&sh) = shells.get(idx) {
          plan.shell = sh;
        }
      },
      Err(PromptError::Cancelled) => return Ok(false),
      Err(PromptError::Io(e)) => return Err(io_err(&e)),
    }
  }

  Ok(true)
}

fn print_rich_plan_card(prompt: &Prompt, plan: &ResolvedPlan, target: &str, store: &Store) {
  let profile = format!(
    "{} {}",
    ui::bold(profile_label(&plan.tools)),
    ui::dim(&format!("({})", format_tool_list(&plan.tools)))
  );
  let rows = [
    ("Host", target.to_owned()),
    ("Store", ui::path(&store.root.display().to_string())),
    ("Release", ui::cyan(&plan.version)),
    ("Profile", profile),
    ("Shell", shell_config_desc(plan)),
  ];
  prompt.card("Installation plan", &rows);
}

fn execute_plan_rich(
  store: &Store,
  client: &ReleasesClient,
  plan: &ResolvedPlan,
  target: &str,
  prompt: &Prompt,
) -> Result<InitSummary, String> {
  if plan.install_self
    && let Ok(exe) = std::env::current_exe()
    && exe.is_file()
  {
    let dest = store.install_self_from_exe(&exe, target)?;
    prompt.step_done(&format!(
      "Installed {} at {}",
      ui::bold("pactup"),
      ui::path(&dest.display().to_string())
    ));
  }

  let repo = default_repo();
  prompt.step_info(&format!("Fetching release metadata from {}…", ui::cyan(&repo)));

  let releases = client.list_releases(&repo)?;
  let release = select_release(&releases, &plan.version, &repo)?;

  prompt.step_info(&format!(
    "Downloading & verifying PactBox {} {}…",
    ui::cyan(&release.version.to_string()),
    ui::dim(&format!("({target})"))
  ));

  let installed = store.install_tools(client, &plan.tools, release, target)?;
  for (tool, path) in &installed {
    store.set_alias(*tool, &release.version, "default")?;
    store.activate(*tool, &release.version)?;
    prompt.step_done(&format!(
      "{:<26} {}  {}",
      ui::bold(tool.name()),
      ui::cyan(&release.version.to_string()),
      ui::dim(&path.display().to_string())
    ));
  }

  let updated_profiles = if plan.shell_config.modify_path() {
    let touched = configure_shell_profile(plan.shell, &store.root, &store.bin_dir(), plan.shell_config.use_on_cd())?;
    for p in &touched {
      prompt.step_done(&format!("Updated shell profile {}", ui::path(&p.display().to_string())));
    }
    touched
  } else {
    write_env_files(&store.root, &store.bin_dir(), plan.shell_config.use_on_cd())?;
    prompt.step_done(&format!(
      "Wrote env scripts in {}",
      ui::path(&store.root.display().to_string())
    ));
    Vec::new()
  };

  if !has_z3() {
    prompt.step_warn("Optional: install Z3 for `pact verify` (`brew install z3` or `sudo apt-get install z3`)");
  }

  prompt.finish(&format!("PactBox {} is installed!", release.version));

  let source_hint = plan.shell.source_hint(&store.root);
  let mut steps: Vec<(&str, &str)> = Vec::new();
  if !store.is_bin_on_path() {
    steps.push(("Load shell", &source_hint));
  }
  steps.push(("Verify", "pact --version"));
  steps.push(("New project", "pact new my-app --app --template todo"));
  steps.push(("Status", "pactup show"));
  ui::print_next_steps(&steps);

  Ok(InitSummary {
    version: release.version.clone(),
    installed,
    updated_profiles,
  })
}

/// Interactive prompt loop for `pactup init` (separated for deterministic testing).
///
/// # Errors
///
/// Terminal I/O error.
pub fn prompt_wizard<R: BufRead, W: Write>(
  opts: InitOptions,
  target: &str,
  store: &Store,
  reader: &mut R,
  writer: &mut W,
) -> Result<Option<ResolvedPlan>, String> {
  let mut plan = plan_from_opts(opts);

  writeln!(writer, "\nWelcome to PactBox!\n").map_err(|e| io_err(&e))?;
  writeln!(
    writer,
    "This will download and install the PactBox Rust toolchain (`pact`, `pactup`,\n\
     and Chainweb binaries) and configure your shell environment.\n"
  )
  .map_err(|e| io_err(&e))?;

  loop {
    print_plan_summary(&plan, target, store, writer)?;
    writeln!(
      writer,
      "1) Proceed with standard installation (default — selected binaries)"
    )
    .map_err(|e| io_err(&e))?;
    writeln!(writer, "2) Minimal installation (pact CLI only)").map_err(|e| io_err(&e))?;
    writeln!(writer, "3) Customize installation").map_err(|e| io_err(&e))?;
    writeln!(writer, "4) Cancel installation").map_err(|e| io_err(&e))?;
    write!(writer, "> ").map_err(|e| io_err(&e))?;
    writer.flush().map_err(|e| io_err(&e))?;

    let Some(choice) = read_line_trimmed(reader)? else {
      return Ok(None);
    };
    match choice.as_str() {
      "" | "1" => return Ok(Some(plan)),
      "2" => {
        plan.tools = Profile::Minimal.tools();
        return Ok(Some(plan));
      },
      "3" => {
        customize_plan(&mut plan, reader, writer)?;
      },
      "4" | "q" | "quit" | "cancel" => return Ok(None),
      other => {
        writeln!(writer, "Unknown option `{other}`; enter 1, 2, 3, or 4.\n").map_err(|e| io_err(&e))?;
      },
    }
  }
}

fn customize_plan<R: BufRead, W: Write>(plan: &mut ResolvedPlan, reader: &mut R, writer: &mut W) -> Result<(), String> {
  writeln!(writer, "\nAvailable binaries:").map_err(|e| io_err(&e))?;
  for tool in Tool::ALL {
    writeln!(writer, "  - {:<26} {}", tool.name(), tool.description()).map_err(|e| io_err(&e))?;
  }
  writeln!(writer).map_err(|e| io_err(&e))?;

  loop {
    let current = format_tool_list(&plan.tools);
    write!(
      writer,
      "Binaries to install (all, minimal, or comma-separated) [{current}]: "
    )
    .map_err(|e| io_err(&e))?;
    writer.flush().map_err(|e| io_err(&e))?;
    let Some(line) = read_line_trimmed(reader)? else {
      return Ok(());
    };
    if line.is_empty() {
      break;
    }
    match parse_tool_list(&line) {
      Ok(tools) => {
        plan.tools = tools;
        break;
      },
      Err(err) => {
        writeln!(writer, "  {err}").map_err(|e| io_err(&e))?;
      },
    }
  }

  loop {
    write!(
      writer,
      "Release version (`latest` or e.g. `0.1.0`) [{}]: ",
      plan.version
    )
    .map_err(|e| io_err(&e))?;
    writer.flush().map_err(|e| io_err(&e))?;
    let Some(line) = read_line_trimmed(reader)? else {
      return Ok(());
    };
    if line.is_empty() {
      break;
    }
    if line.eq_ignore_ascii_case("latest") {
      "latest".clone_into(&mut plan.version);
      break;
    }
    match Version::parse(&line) {
      Ok(v) => {
        plan.version = v.to_string();
        break;
      },
      Err(err) => {
        writeln!(writer, "  {err}").map_err(|e| io_err(&e))?;
      },
    }
  }

  let mut modify_path = plan.shell_config.modify_path();
  let mut use_on_cd = plan.shell_config.use_on_cd();
  if let Some(modify) = prompt_yes_no(
    "Modify PATH / shell profile automatically?",
    modify_path,
    reader,
    writer,
  )? {
    modify_path = modify;
  }

  if modify_path
    && let Some(cd_hook) = prompt_yes_no(
      "Auto-switch `pact` version when changing directories (--use-on-cd)?",
      use_on_cd,
      reader,
      writer,
    )?
  {
    use_on_cd = cd_hook;
  }
  plan.shell_config = ShellConfig::from_flags(modify_path, use_on_cd);

  writeln!(writer).map_err(|e| io_err(&e))?;
  Ok(())
}

fn prompt_yes_no<R: BufRead, W: Write>(
  question: &str,
  default: bool,
  reader: &mut R,
  writer: &mut W,
) -> Result<Option<bool>, String> {
  let hint = if default { "Y/n" } else { "y/N" };
  loop {
    write!(writer, "{question} [{hint}]: ").map_err(|e| io_err(&e))?;
    writer.flush().map_err(|e| io_err(&e))?;
    let Some(line) = read_line_trimmed(reader)? else {
      return Ok(None);
    };
    match line.to_ascii_lowercase().as_str() {
      "" => return Ok(Some(default)),
      "y" | "yes" => return Ok(Some(true)),
      "n" | "no" => return Ok(Some(false)),
      _ => writeln!(writer, "  Please enter `y` or `n`.").map_err(|e| io_err(&e))?,
    }
  }
}

fn print_plan_summary<W: Write>(
  plan: &ResolvedPlan,
  target: &str,
  store: &Store,
  writer: &mut W,
) -> Result<(), String> {
  let label = profile_label(&plan.tools);
  let shell_desc = shell_config_desc(plan);

  writeln!(writer, "Current installation options:\n").map_err(|e| io_err(&e))?;
  writeln!(writer, "   host target:     {target}").map_err(|e| io_err(&e))?;
  writeln!(writer, "   install dir:     {}", store.root.display()).map_err(|e| io_err(&e))?;
  writeln!(writer, "   release version: {}", plan.version).map_err(|e| io_err(&e))?;
  writeln!(
    writer,
    "   profile:         {label} ({})",
    format_tool_list(&plan.tools)
  )
  .map_err(|e| io_err(&e))?;
  writeln!(writer, "   modify PATH:     {shell_desc}\n").map_err(|e| io_err(&e))?;
  Ok(())
}

/// Executes a finalized `ResolvedPlan`: installs `pactup` into `bin/`, downloads and
/// verifies the selected toolchain binaries, sets defaults, and updates shell config.
///
/// # Errors
///
/// Release resolution, download, SHA-256 verification, extraction, or shell config error.
pub fn execute_plan<W: Write>(
  store: &Store,
  client: &ReleasesClient,
  plan: &ResolvedPlan,
  target: &str,
  writer: &mut W,
) -> Result<InitSummary, String> {
  if plan.install_self
    && let Ok(exe) = std::env::current_exe()
    && exe.is_file()
  {
    let dest = store.install_self_from_exe(&exe, target)?;
    writeln!(writer, "  [ok] Installed pactup at {}", dest.display()).map_err(|e| io_err(&e))?;
  }

  let repo = default_repo();
  writeln!(writer, "  [..] Fetching release metadata from {repo}...").map_err(|e| io_err(&e))?;
  writer.flush().map_err(|e| io_err(&e))?;

  let releases = client.list_releases(&repo)?;
  let release = select_release(&releases, &plan.version, &repo)?;

  writeln!(
    writer,
    "  [..] Downloading & verifying PactBox {} ({target})...",
    release.version
  )
  .map_err(|e| io_err(&e))?;
  writer.flush().map_err(|e| io_err(&e))?;

  let installed = store.install_tools(client, &plan.tools, release, target)?;
  for (tool, path) in &installed {
    store.set_alias(*tool, &release.version, "default")?;
    store.activate(*tool, &release.version)?;
    writeln!(
      writer,
      "  [ok] {:<26} {} ({})",
      tool.name(),
      release.version,
      path.display()
    )
    .map_err(|e| io_err(&e))?;
  }

  let updated_profiles = if plan.shell_config.modify_path() {
    let touched = configure_shell_profile(plan.shell, &store.root, &store.bin_dir(), plan.shell_config.use_on_cd())?;
    for p in &touched {
      writeln!(writer, "  [ok] Updated shell profile {}", p.display()).map_err(|e| io_err(&e))?;
    }
    touched
  } else {
    write_env_files(&store.root, &store.bin_dir(), plan.shell_config.use_on_cd())?;
    Vec::new()
  };

  writeln!(writer, "\nPactBox {} is installed now. Great!\n", release.version).map_err(|e| io_err(&e))?;

  if !store.is_bin_on_path() {
    writeln!(writer, "To configure your current shell, run:").map_err(|e| io_err(&e))?;
    writeln!(writer, "  {}\n", plan.shell.source_hint(&store.root)).map_err(|e| io_err(&e))?;
  }

  writeln!(writer, "Quick start:").map_err(|e| io_err(&e))?;
  writeln!(writer, "  pact --version").map_err(|e| io_err(&e))?;
  writeln!(writer, "  pact new my-app --app --template todo").map_err(|e| io_err(&e))?;
  writeln!(writer, "  pactup show\n").map_err(|e| io_err(&e))?;

  if !has_z3() {
    writeln!(
      writer,
      "Tip: install Z3 for formal verification (`pact verify`): `brew install z3` or `sudo apt-get install z3`."
    )
    .map_err(|e| io_err(&e))?;
  }

  Ok(InitSummary {
    version: release.version.clone(),
    installed,
    updated_profiles,
  })
}

/// Resolves `requested` (`latest` or explicit semver) against `releases`.
///
/// # Errors
///
/// Invalid version string or release not found.
pub fn select_release<'a>(releases: &'a [Release], requested: &str, repo: &str) -> Result<&'a Release, String> {
  if requested.eq_ignore_ascii_case("latest") {
    releases
      .iter()
      .find(|r| !r.prerelease)
      .or_else(|| releases.first())
      .ok_or_else(|| format!("no releases found in {repo}"))
  } else {
    let wanted = Version::parse(requested)?;
    releases
      .iter()
      .find(|r| r.version == wanted)
      .ok_or_else(|| format!("release {wanted} not found in {repo}"))
  }
}

fn profile_label(tools: &[Tool]) -> &'static str {
  if tools.len() == Tool::ALL.len() {
    "complete"
  } else if tools == [Tool::Pact] {
    "minimal"
  } else {
    "custom"
  }
}

fn shell_config_desc(plan: &ResolvedPlan) -> String {
  if plan.shell_config.modify_path() {
    let profiles = plan.shell.profile_paths();
    let target_file = profiles
      .first()
      .map_or_else(|| plan.shell.name().to_owned(), |p| p.display().to_string());
    let cd_note = if plan.shell_config.use_on_cd() {
      ", auto-switch on cd"
    } else {
      ""
    };
    format!("yes ({target_file}{cd_note})")
  } else {
    "no (manual PATH setup)".to_owned()
  }
}

fn format_tool_list(tools: &[Tool]) -> String {
  tools.iter().copied().map(Tool::name).collect::<Vec<_>>().join(", ")
}

fn read_line_trimmed<R: BufRead>(reader: &mut R) -> Result<Option<String>, String> {
  let mut line = String::new();
  let n = reader.read_line(&mut line).map_err(|e| io_err(&e))?;
  if n == 0 {
    return Ok(None);
  }
  Ok(Some(line.trim().to_owned()))
}

fn has_z3() -> bool {
  Command::new("z3")
    .arg("--version")
    .output()
    .is_ok_and(|o| o.status.success())
}

fn io_err(err: &io::Error) -> String {
  format!("terminal I/O error: {err}")
}

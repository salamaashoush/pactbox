//! `pact new`: scaffolds a contracts-only or full-stack Pact project from
//! the embedded `templates/` layers, with an interactive arrow-key wizard on a
//! terminal, non-interactive flags for scripts/CI, automatic dependency
//! locking for templates with `[dependencies]`, initial codegen, git init, and
//! package manager install.

use std::io::{IsTerminal as _, Write as _};
use std::path::Path;
use std::process::{Command, ExitCode};

use clap::{Args, ValueEnum};
use pactbox_project::{
  Bundler, Framework, ProjectFiles, ProjectKind, ScaffoldOptions, Template, TestRunner, scaffold_with,
};

use crate::codegen::{SyncOptions, sync_project};
use crate::prompt::{PromptError, SelectItem, Wizard};

#[derive(Args)]
pub(crate) struct NewArgs {
  /// The project's name: its directory, its home namespace and its
  /// module's name. Prompted interactively when omitted on a terminal.
  name: Option<String>,

  #[command(flatten)]
  kind: KindFlags,

  /// Starter template: todo, token, nft, escrow, crowdfund, multisig, or amm.
  #[arg(short = 't', long, value_enum)]
  template: Option<TemplateArg>,

  /// App framework (implies `--app`): react, vanilla, or next.
  #[arg(long, value_enum)]
  framework: Option<FrameworkArg>,

  /// App bundler (implies `--app`; not valid with `--framework next`):
  /// vite or rsbuild.
  #[arg(long, value_enum)]
  bundler: Option<BundlerArg>,

  /// JS test runner for an app project: vitest, rstest, or none.
  #[arg(long = "test", value_enum)]
  test_runner: Option<TestRunnerArg>,

  /// Package manager used to install dependencies: npm, pnpm, yarn, or bun.
  #[arg(long, value_enum)]
  pm: Option<PackageManager>,

  #[command(flatten)]
  actions: ActionFlags,
}

#[derive(Args)]
struct KindFlags {
  /// Scaffold contracts and a web app.
  #[arg(long, conflicts_with = "contracts")]
  app: bool,

  /// Scaffold contracts only (no package.json or bundler).
  #[arg(long, conflicts_with = "app")]
  contracts: bool,

  /// Allow writing into an existing directory without overwriting existing files.
  #[arg(long)]
  force: bool,
}

#[derive(Args)]
struct ActionFlags {
  /// Skip running `<pm> install`.
  #[arg(long)]
  no_install: bool,

  /// Skip running `git init`.
  #[arg(long)]
  no_git: bool,

  /// Accept defaults for every unanswered prompt without asking.
  #[arg(short, long)]
  yes: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum TemplateArg {
  Todo,
  Token,
  Nft,
  Escrow,
  Crowdfund,
  Multisig,
  Amm,
}

impl From<TemplateArg> for Template {
  fn from(value: TemplateArg) -> Self {
    match value {
      TemplateArg::Todo => Self::Todo,
      TemplateArg::Token => Self::Token,
      TemplateArg::Nft => Self::Nft,
      TemplateArg::Escrow => Self::Escrow,
      TemplateArg::Crowdfund => Self::Crowdfund,
      TemplateArg::Multisig => Self::Multisig,
      TemplateArg::Amm => Self::Amm,
    }
  }
}

#[derive(Clone, Copy, ValueEnum)]
enum FrameworkArg {
  React,
  Vanilla,
  Next,
}

#[derive(Clone, Copy, ValueEnum)]
enum BundlerArg {
  Vite,
  Rsbuild,
}

#[derive(Clone, Copy, ValueEnum)]
enum TestRunnerArg {
  Vitest,
  Rstest,
  None,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum PackageManager {
  Npm,
  Pnpm,
  Yarn,
  Bun,
}

impl PackageManager {
  const fn as_str(self) -> &'static str {
    match self {
      Self::Npm => "npm",
      Self::Pnpm => "pnpm",
      Self::Yarn => "yarn",
      Self::Bun => "bun",
    }
  }
}

impl From<FrameworkArg> for Framework {
  fn from(value: FrameworkArg) -> Self {
    match value {
      FrameworkArg::React => Self::React,
      FrameworkArg::Vanilla => Self::Vanilla,
      FrameworkArg::Next => Self::Next,
    }
  }
}

impl From<BundlerArg> for Bundler {
  fn from(value: BundlerArg) -> Self {
    match value {
      BundlerArg::Vite => Self::Vite,
      BundlerArg::Rsbuild => Self::Rsbuild,
    }
  }
}

impl From<TestRunnerArg> for TestRunner {
  fn from(value: TestRunnerArg) -> Self {
    match value {
      TestRunnerArg::Vitest => Self::Vitest,
      TestRunnerArg::Rstest => Self::Rstest,
      TestRunnerArg::None => Self::None,
    }
  }
}

struct ResolvedNew {
  name: String,
  scaffold: ScaffoldOptions,
  pm: PackageManager,
  install: bool,
  git: bool,
  interactive: bool,
}

enum ResolveError {
  Usage(String),
  Cancelled,
  Io(String),
}

impl From<PromptError> for ResolveError {
  fn from(err: PromptError) -> Self {
    match err {
      PromptError::Cancelled => Self::Cancelled,
      PromptError::Io(e) => Self::Io(e.to_string()),
    }
  }
}

pub(crate) fn run(args: &NewArgs) -> ExitCode {
  let wizard = Wizard::new();
  let resolved = match resolve_options(args, &wizard) {
    Ok(r) => r,
    Err(ResolveError::Cancelled) => {
      wizard.cancel("Cancelled — no files were written.");
      return ExitCode::from(130);
    },
    Err(ResolveError::Usage(e)) => {
      eprintln!("pact: {e}");
      return ExitCode::from(2);
    },
    Err(ResolveError::Io(e)) => {
      eprintln!("pact: {e}");
      return ExitCode::FAILURE;
    },
  };
  let files = match scaffold_with(&resolved.name, &resolved.scaffold) {
    Ok(files) => files,
    Err(e) => {
      eprintln!("pact: {e}");
      return ExitCode::FAILURE;
    },
  };
  let root = Path::new(&resolved.name);
  if let Err(e) = check_target_dir(root, args.kind.force) {
    eprintln!("pact: {e}");
    return ExitCode::FAILURE;
  }
  let Ok((mut written, skipped)) = write_scaffold_files(root, &files) else {
    return ExitCode::FAILURE;
  };
  if resolved.interactive {
    wizard.step_done(&format!("Scaffolded {} files in {}/", written.len(), resolved.name));
  }
  post_scaffold_steps(root, &resolved, &wizard, &mut written);
  print_summary(&resolved, &wizard, &written, &skipped);
  ExitCode::SUCCESS
}

fn write_scaffold_files(
  root: &Path,
  files: &[pactbox_project::ScaffoldFile],
) -> Result<(Vec<String>, Vec<String>), ()> {
  let mut written = Vec::new();
  let mut skipped = Vec::new();
  for file in files {
    let path = root.join(&file.path);
    if path.exists() {
      skipped.push(file.path.clone());
      continue;
    }
    let result = path
      .parent()
      .map_or(Ok(()), std::fs::create_dir_all)
      .and_then(|()| std::fs::OpenOptions::new().write(true).create_new(true).open(&path))
      .and_then(|mut f| f.write_all(file.contents.as_bytes()));
    if let Err(e) = result {
      eprintln!("pact: {}: {e}", path.display());
      return Err(());
    }
    written.push(file.path.clone());
  }
  Ok((written, skipped))
}

fn post_scaffold_steps(root: &Path, resolved: &ResolvedNew, wizard: &Wizard, written: &mut Vec<String>) {
  // Resolve and lock Pact package dependencies (e.g. marmalade-v2) before codegen.
  if resolved.scaffold.template.has_dependencies() && !root.join("pact.lock").exists() {
    match crate::package::resolve_project(root) {
      Ok(_) => {
        written.push("pact.lock".to_owned());
        if resolved.interactive {
          wizard.step_done("Locked Pact package dependencies (pact.lock)");
        }
      },
      Err(e) if resolved.interactive => wizard.step_warn(&format!("Dependencies: {e} (run `pact update` to lock)")),
      Err(e) => eprintln!("pact: dependencies: {e} (run `pact update` to lock dependencies)"),
    }
  }

  // Generate initial TypeScript bindings so an app project type-checks before its first `dev`.
  if resolved.scaffold.kind == ProjectKind::App {
    let codegen_res = ProjectFiles::load(root).map_err(|e| e.to_string()).and_then(|project| {
      sync_project(
        &project,
        &SyncOptions {
          out_override: None,
          declared_only: false,
          runtime: None,
          check: false,
          verbose: false,
        },
      )
    });
    match codegen_res {
      Ok(_) if resolved.interactive => wizard.step_done("Generated TypeScript bindings (src/pact/)"),
      Ok(_) => {},
      Err(e) if resolved.interactive => wizard.step_warn(&format!("Codegen: {e}")),
      Err(e) => eprintln!("pact: codegen: {e}"),
    }
  }

  if resolved.git && init_git(root) && resolved.interactive {
    wizard.step_done("Initialised git repository");
  }
  if resolved.scaffold.kind == ProjectKind::App
    && resolved.install
    && install_deps(root, resolved.pm)
    && resolved.interactive
  {
    wizard.step_done(&format!("Installed dependencies via {}", resolved.pm.as_str()));
  }
}

fn print_summary(resolved: &ResolvedNew, wizard: &Wizard, written: &[String], skipped: &[String]) {
  if resolved.interactive {
    if !skipped.is_empty() {
      wizard.step_warn(&format!("Skipped {} existing files", skipped.len()));
    }
    let commands = if resolved.scaffold.kind == ProjectKind::App {
      vec![
        format!("cd {}", resolved.name),
        format!("{} run dev", resolved.pm.as_str()),
        "pact test".to_owned(),
      ]
    } else {
      vec![format!("cd {}", resolved.name), "pact test".to_owned()]
    };
    wizard.outro("Ready! Next steps:", &commands);
  } else {
    crate::outln!("Created {}/", resolved.name);
    for path in written {
      crate::outln!("  {path}");
    }
    if !skipped.is_empty() {
      crate::outln!("Skipped existing files:");
      for path in skipped {
        crate::outln!("  {path}");
      }
    }
    if resolved.scaffold.kind == ProjectKind::App {
      crate::outln!(
        "Next steps:\n  cd {}\n  {} run dev",
        resolved.name,
        resolved.pm.as_str()
      );
    } else {
      crate::outln!("Run its tests with: cd {} && pact test", resolved.name);
    }
  }
}

fn validate_project_name(name: &str, force: bool) -> Result<(), String> {
  let mut chars = name.chars();
  let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
    && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
  if !valid {
    return Err(format!(
      "`{name}` is not a valid project name: start with a letter, then use letters, digits, `-` or `_`"
    ));
  }
  check_target_dir(Path::new(name), force)
}

fn check_target_dir(root: &Path, force: bool) -> Result<(), String> {
  if !root.exists() {
    return Ok(());
  }
  if !root.is_dir() {
    return Err(format!("{} already exists and is not a directory", root.display()));
  }
  let non_empty = std::fs::read_dir(root)
    .map_err(|e| format!("{}: {e}", root.display()))?
    .next()
    .is_some();
  if non_empty && !force {
    return Err(format!("{} already exists", root.display()));
  }
  Ok(())
}

fn validate_flag_combinations(args: &NewArgs) -> Result<(), ResolveError> {
  if args.kind.contracts && (args.framework.is_some() || args.bundler.is_some() || args.test_runner.is_some()) {
    return Err(ResolveError::Usage(
      "`--contracts` cannot be combined with `--framework`, `--bundler`, or `--test`".to_owned(),
    ));
  }
  if matches!(args.framework, Some(FrameworkArg::Next)) && args.bundler.is_some() {
    let b: Bundler = args.bundler.map_or_default(Bundler::from);
    return Err(ResolveError::Usage(format!(
      "`--framework next` cannot be combined with `--bundler {}`: Next.js brings its own bundler",
      b.as_str()
    )));
  }
  if matches!(args.framework, Some(FrameworkArg::Vanilla)) && matches!(args.bundler, Some(BundlerArg::Rsbuild)) {
    return Err(ResolveError::Usage(
      "`--framework vanilla` currently supports `--bundler vite` only".to_owned(),
    ));
  }
  Ok(())
}

fn resolve_options(args: &NewArgs, wizard: &Wizard) -> Result<ResolvedNew, ResolveError> {
  validate_flag_combinations(args)?;
  let implied_app = args.kind.app || args.framework.is_some() || args.bundler.is_some() || args.test_runner.is_some();

  let interactive = std::io::stdin().is_terminal()
    && std::io::stdout().is_terminal()
    && std::env::var_os("CI").is_none()
    && !args.actions.yes;

  if interactive {
    wizard.intro("PactBox", env!("CARGO_PKG_VERSION"), "Create a new Pact 5 project");
  }

  let name = match &args.name {
    Some(n) => {
      if interactive {
        validate_project_name(n, args.kind.force).map_err(ResolveError::Usage)?;
      }
      n.clone()
    },
    None if interactive => wizard.text("Project name", "my-pact-app", |candidate| {
      validate_project_name(candidate, args.kind.force)
    })?,
    None => return Err(ResolveError::Usage("missing project name".to_owned())),
  };

  let template = match args.template {
    Some(t) => Template::from(t),
    None if interactive => prompt_template(wizard)?,
    None => Template::Todo,
  };

  if matches!(args.framework, Some(FrameworkArg::Vanilla)) && template != Template::Todo {
    return Err(ResolveError::Usage(format!(
      "`--framework vanilla` is only available for `--template todo`; use `--framework react` or `--framework next` for `--template {}`",
      template.as_str()
    )));
  }

  let has_any_flag = implied_app || args.kind.contracts || args.actions.yes;
  let kind = resolve_project_kind(args, implied_app, has_any_flag, interactive, wizard)?;

  let default_pm = detect_package_manager();
  if kind == ProjectKind::Contracts {
    let git = !args.actions.no_git && interactive && wizard.confirm("Initialise git repository?", true)?;
    return Ok(ResolvedNew {
      name,
      scaffold: ScaffoldOptions {
        kind: ProjectKind::Contracts,
        template,
        ..ScaffoldOptions::default()
      },
      pm: args.pm.unwrap_or(default_pm),
      install: false,
      git,
      interactive,
    });
  }
  resolve_app_options(args, name, template, interactive, default_pm, wizard)
}

fn prompt_template(wizard: &Wizard) -> Result<Template, ResolveError> {
  let items: Vec<SelectItem<'_>> = Template::all()
    .iter()
    .map(|t| {
      let item = SelectItem::new(t.title(), Some(t.description()));
      if t.has_dependencies() {
        item.with_badge("marmalade-v2")
      } else {
        item
      }
    })
    .collect();
  Ok(Template::all()[wizard.select("Starter template", &items, 0)?])
}

fn resolve_project_kind(
  args: &NewArgs,
  implied_app: bool,
  has_any_flag: bool,
  interactive: bool,
  wizard: &Wizard,
) -> Result<ProjectKind, ResolveError> {
  if args.kind.contracts {
    Ok(ProjectKind::Contracts)
  } else if implied_app {
    Ok(ProjectKind::App)
  } else if interactive {
    let items = [
      SelectItem::new(
        "Contracts + App",
        Some("Smart contracts, typed bindings, wallet UI & web app"),
      )
      .with_badge("recommended"),
      SelectItem::new("Contracts only", Some("Pact modules, .repl tests, and pact.toml")),
    ];
    if wizard.select("Project kind", &items, 0)? == 0 {
      Ok(ProjectKind::App)
    } else {
      Ok(ProjectKind::Contracts)
    }
  } else if !has_any_flag {
    // Non-interactive `pact new NAME` with no app flags keeps writing a contracts-only project.
    Ok(ProjectKind::Contracts)
  } else {
    Ok(ProjectKind::App)
  }
}

fn resolve_app_options(
  args: &NewArgs,
  name: String,
  template: Template,
  interactive: bool,
  default_pm: PackageManager,
  wizard: &Wizard,
) -> Result<ResolvedNew, ResolveError> {
  let framework = match args.framework {
    Some(f) => Framework::from(f),
    None if interactive => prompt_framework(template, wizard)?,
    None => Framework::React,
  };

  let bundler = match (framework, args.bundler) {
    (Framework::Next, _) => None,
    (Framework::React, Some(b)) => Some(Bundler::from(b)),
    (Framework::React, None) if interactive => {
      let items = [
        SelectItem::new("Vite", Some("Fast HMR dev server with @pactbox/unplugin")).with_badge("recommended"),
        SelectItem::new("Rsbuild", Some("Rspack-powered bundler with @pactbox/unplugin")),
      ];
      Some(if wizard.select("Bundler", &items, 0)? == 1 {
        Bundler::Rsbuild
      } else {
        Bundler::Vite
      })
    },
    (Framework::Vanilla, _) | (Framework::React, None) => Some(Bundler::Vite),
  };

  let default_runner = match bundler {
    Some(Bundler::Rsbuild) => TestRunner::Rstest,
    _ => TestRunner::Vitest,
  };
  let test_runner = match args.test_runner {
    Some(r) => TestRunner::from(r),
    None if interactive => prompt_test_runner(default_runner, wizard)?,
    None => default_runner,
  };

  let pm = match args.pm {
    Some(pm) => pm,
    None if interactive => prompt_package_manager(default_pm, wizard)?,
    None => default_pm,
  };

  let install = !args.actions.no_install && (!interactive || wizard.confirm("Install dependencies now?", true)?);
  let git = !args.actions.no_git && (!interactive || wizard.confirm("Initialise git repository?", true)?);

  Ok(ResolvedNew {
    name,
    scaffold: ScaffoldOptions {
      kind: ProjectKind::App,
      template,
      framework,
      bundler,
      test_runner,
      version: env!("CARGO_PKG_VERSION").to_owned(),
    },
    pm,
    install,
    git,
    interactive,
  })
}

fn prompt_framework(template: Template, wizard: &Wizard) -> Result<Framework, ResolveError> {
  if template == Template::Todo {
    let items = [
      SelectItem::new("React", Some("React 19 SPA with @pactbox/react hooks")).with_badge("recommended"),
      SelectItem::new("Next.js", Some("Full-stack App Router with server & client bindings")),
      SelectItem::new("Vanilla TypeScript", Some("Zero-framework TypeScript starter")),
    ];
    Ok(match wizard.select("Framework", &items, 0)? {
      1 => Framework::Next,
      2 => Framework::Vanilla,
      _ => Framework::React,
    })
  } else {
    let items = [
      SelectItem::new("React", Some("React 19 SPA with @pactbox/react hooks")).with_badge("recommended"),
      SelectItem::new("Next.js", Some("Full-stack App Router with server & client bindings")),
    ];
    Ok(if wizard.select("Framework", &items, 0)? == 1 {
      Framework::Next
    } else {
      Framework::React
    })
  }
}

fn prompt_test_runner(default_runner: TestRunner, wizard: &Wizard) -> Result<TestRunner, ResolveError> {
  let default_idx = usize::from(default_runner == TestRunner::Rstest);
  let items = [
    SelectItem::new("Vitest", Some("Vite-native JS contract tests (@pactbox/vitest)")),
    SelectItem::new("Rstest", Some("Rsbuild-native JS contract tests (@pactbox/rstest)")),
    SelectItem::new("None", Some("Pact .repl tests only")),
  ];
  Ok(match wizard.select("JS test runner", &items, default_idx)? {
    0 => TestRunner::Vitest,
    1 => TestRunner::Rstest,
    _ => TestRunner::None,
  })
}

fn prompt_package_manager(default_pm: PackageManager, wizard: &Wizard) -> Result<PackageManager, ResolveError> {
  let default_idx = match default_pm {
    PackageManager::Npm => 0,
    PackageManager::Pnpm => 1,
    PackageManager::Yarn => 2,
    PackageManager::Bun => 3,
  };
  let badge_for = |pm: PackageManager| (pm == default_pm).then_some("detected");
  let items = [
    SelectItem {
      label: "npm",
      hint: Some("Node package manager"),
      badge: badge_for(PackageManager::Npm),
    },
    SelectItem {
      label: "pnpm",
      hint: Some("Fast disk-efficient workspaces"),
      badge: badge_for(PackageManager::Pnpm),
    },
    SelectItem {
      label: "yarn",
      hint: Some("Yarn package manager"),
      badge: badge_for(PackageManager::Yarn),
    },
    SelectItem {
      label: "bun",
      hint: Some("All-in-one JS runtime & installer"),
      badge: badge_for(PackageManager::Bun),
    },
  ];
  Ok(match wizard.select("Package manager", &items, default_idx)? {
    1 => PackageManager::Pnpm,
    2 => PackageManager::Yarn,
    3 => PackageManager::Bun,
    _ => PackageManager::Npm,
  })
}

fn detect_package_manager() -> PackageManager {
  if let Ok(ua) = std::env::var("npm_config_user_agent") {
    let lower = ua.to_ascii_lowercase();
    if lower.starts_with("pnpm/") {
      return PackageManager::Pnpm;
    }
    if lower.starts_with("yarn/") {
      return PackageManager::Yarn;
    }
    if lower.starts_with("bun/") {
      return PackageManager::Bun;
    }
    if lower.starts_with("npm/") {
      return PackageManager::Npm;
    }
  }
  if let Ok(cwd) = std::env::current_dir() {
    for dir in cwd.ancestors() {
      if dir.join("pnpm-lock.yaml").is_file() {
        return PackageManager::Pnpm;
      }
      if dir.join("yarn.lock").is_file() {
        return PackageManager::Yarn;
      }
      if dir.join("bun.lock").is_file() || dir.join("bun.lockb").is_file() {
        return PackageManager::Bun;
      }
      if dir.join("package-lock.json").is_file() {
        return PackageManager::Npm;
      }
    }
  }
  PackageManager::Npm
}

fn init_git(root: &Path) -> bool {
  if root.join(".git").exists() {
    return true;
  }
  match Command::new("git").args(["init", "-q"]).current_dir(root).status() {
    Ok(s) if s.success() => true,
    Ok(s) => {
      eprintln!("pact: git init exited with {s}");
      false
    },
    Err(e) => {
      eprintln!("pact: git init failed: {e}");
      false
    },
  }
}

fn install_deps(root: &Path, pm: PackageManager) -> bool {
  match Command::new(pm.as_str()).arg("install").current_dir(root).status() {
    Ok(s) if s.success() => true,
    Ok(s) => {
      eprintln!("pact: {} install exited with {s}", pm.as_str());
      false
    },
    Err(e) => {
      eprintln!("pact: {} install failed: {e}", pm.as_str());
      false
    },
  }
}

//! `pact new`: scaffolds a contracts-only or full-stack Pact project from
//! the embedded `templates/` layers, with interactive prompts on a terminal,
//! non-interactive flags for scripts/CI, automatic dependency locking for
//! templates with `[dependencies]`, initial codegen, git init, and package
//! manager install.

use std::io::{BufRead as _, IsTerminal as _, Write as _};
use std::path::Path;
use std::process::{Command, ExitCode};

use clap::{Args, ValueEnum};
use kda_pact_project::{
  Bundler, Framework, ProjectFiles, ProjectKind, ScaffoldOptions, Template, TestRunner, scaffold_with,
};

use crate::codegen::{SyncOptions, sync_project};

#[derive(Args)]
pub(crate) struct NewArgs {
  /// The project's name: its directory, its home namespace and its
  /// module's name.
  name: String,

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
  scaffold: ScaffoldOptions,
  pm: PackageManager,
  install: bool,
  git: bool,
}

pub(crate) fn run(args: &NewArgs) -> ExitCode {
  let resolved = match resolve_options(args) {
    Ok(r) => r,
    Err(e) => {
      eprintln!("pact: {e}");
      return ExitCode::from(2);
    },
  };
  let files = match scaffold_with(&args.name, &resolved.scaffold) {
    Ok(files) => files,
    Err(e) => {
      eprintln!("pact: {e}");
      return ExitCode::FAILURE;
    },
  };
  let root = Path::new(&args.name);
  if let Err(e) = check_target_dir(root, args.kind.force) {
    eprintln!("pact: {e}");
    return ExitCode::FAILURE;
  }
  let mut written = Vec::new();
  let mut skipped = Vec::new();
  for file in &files {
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
      return ExitCode::FAILURE;
    }
    written.push(file.path.clone());
  }

  // Resolve and lock Pact package dependencies (e.g. marmalade-v2) before codegen.
  if resolved.scaffold.template.has_dependencies() && !root.join("pact.lock").exists() {
    match crate::package::resolve_project(root) {
      Ok(_) => written.push("pact.lock".to_owned()),
      Err(e) => eprintln!("pact: dependencies: {e} (run `pact update` to lock dependencies)"),
    }
  }

  // Generate initial TypeScript bindings so an app project type-checks before its first `dev`.
  if resolved.scaffold.kind == ProjectKind::App {
    match ProjectFiles::load(root) {
      Ok(project) => {
        if let Err(e) = sync_project(
          &project,
          &SyncOptions {
            out_override: None,
            declared_only: false,
            runtime: None,
            check: false,
            verbose: false,
          },
        ) {
          eprintln!("pact: codegen: {e}");
        }
      },
      Err(e) => eprintln!("pact: codegen: {e}"),
    }
  }

  if resolved.git {
    init_git(root);
  }
  if resolved.scaffold.kind == ProjectKind::App && resolved.install {
    install_deps(root, resolved.pm);
  }

  crate::outln!("Created {}/", args.name);
  for path in &written {
    crate::outln!("  {path}");
  }
  if !skipped.is_empty() {
    crate::outln!("Skipped existing files:");
    for path in &skipped {
      crate::outln!("  {path}");
    }
  }
  if resolved.scaffold.kind == ProjectKind::App {
    crate::outln!("Next steps:\n  cd {}\n  {} run dev", args.name, resolved.pm.as_str());
  } else {
    crate::outln!("Run its tests with: cd {} && pact test", args.name);
  }
  ExitCode::SUCCESS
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

fn resolve_options(args: &NewArgs) -> Result<ResolvedNew, String> {
  let implied_app = args.kind.app || args.framework.is_some() || args.bundler.is_some() || args.test_runner.is_some();
  if args.kind.contracts && (args.framework.is_some() || args.bundler.is_some() || args.test_runner.is_some()) {
    return Err("`--contracts` cannot be combined with `--framework`, `--bundler`, or `--test`".to_owned());
  }
  if matches!(args.framework, Some(FrameworkArg::Next)) && args.bundler.is_some() {
    let b: Bundler = args.bundler.map(Bundler::from).unwrap_or_default();
    return Err(format!(
      "`--framework next` cannot be combined with `--bundler {}`: Next.js brings its own bundler",
      b.as_str()
    ));
  }
  if matches!(args.framework, Some(FrameworkArg::Vanilla)) && matches!(args.bundler, Some(BundlerArg::Rsbuild)) {
    return Err("`--framework vanilla` currently supports `--bundler vite` only".to_owned());
  }

  let interactive = std::io::stdin().is_terminal()
    && std::io::stdout().is_terminal()
    && std::env::var_os("CI").is_none()
    && !args.actions.yes;

  let template = match args.template {
    Some(t) => Template::from(t),
    None if interactive => {
      let labels: Vec<String> = Template::all()
        .iter()
        .map(|t| format!("{} — {}", t.title(), t.description()))
        .collect();
      let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
      Template::all()[prompt_choice("Starter template", &refs, 0)]
    },
    None => Template::Todo,
  };

  if matches!(args.framework, Some(FrameworkArg::Vanilla)) && template != Template::Todo {
    return Err(format!(
      "`--framework vanilla` is only available for `--template todo`; use `--framework react` or `--framework next` for `--template {}`",
      template.as_str()
    ));
  }

  let has_any_flag = args.kind.app
    || args.kind.contracts
    || args.framework.is_some()
    || args.bundler.is_some()
    || args.test_runner.is_some()
    || args.actions.yes;

  let kind = if args.kind.contracts {
    ProjectKind::Contracts
  } else if implied_app {
    ProjectKind::App
  } else if interactive {
    if prompt_choice("Project kind", &["Contracts only", "Contracts + App"], 1) == 1 {
      ProjectKind::App
    } else {
      ProjectKind::Contracts
    }
  } else if !has_any_flag {
    // Non-interactive `pact new NAME` with no app flags keeps writing a contracts-only project.
    ProjectKind::Contracts
  } else {
    ProjectKind::App
  };

  let default_pm = detect_package_manager();
  if kind == ProjectKind::Contracts {
    return Ok(ResolvedNew {
      scaffold: ScaffoldOptions {
        kind: ProjectKind::Contracts,
        template,
        ..ScaffoldOptions::default()
      },
      pm: args.pm.unwrap_or(default_pm),
      install: false,
      git: !args.actions.no_git && interactive,
    });
  }
  Ok(resolve_app_options(args, template, interactive, default_pm))
}

fn resolve_app_options(
  args: &NewArgs,
  template: Template,
  interactive: bool,
  default_pm: PackageManager,
) -> ResolvedNew {
  let framework = match args.framework {
    Some(f) => Framework::from(f),
    None if interactive && template == Template::Todo => {
      match prompt_choice("Framework", &["React", "Next.js", "Vanilla TypeScript"], 0) {
        1 => Framework::Next,
        2 => Framework::Vanilla,
        _ => Framework::React,
      }
    },
    None if interactive => match prompt_choice("Framework", &["React", "Next.js"], 0) {
      1 => Framework::Next,
      _ => Framework::React,
    },
    None => Framework::React,
  };

  let bundler = match (framework, args.bundler) {
    (Framework::Next, _) => None,
    (Framework::React, Some(b)) => Some(Bundler::from(b)),
    (Framework::React, None) if interactive => {
      if prompt_choice("Bundler", &["Vite", "Rsbuild"], 0) == 1 {
        Some(Bundler::Rsbuild)
      } else {
        Some(Bundler::Vite)
      }
    },
    (Framework::Vanilla, _) | (Framework::React, None) => Some(Bundler::Vite),
  };

  let default_runner = match bundler {
    Some(Bundler::Rsbuild) => TestRunner::Rstest,
    _ => TestRunner::Vitest,
  };
  let test_runner = match args.test_runner {
    Some(r) => TestRunner::from(r),
    None if interactive => {
      let default_idx = usize::from(default_runner == TestRunner::Rstest);
      match prompt_choice("JS test runner", &["Vitest", "Rstest", "None"], default_idx) {
        0 => TestRunner::Vitest,
        1 => TestRunner::Rstest,
        _ => TestRunner::None,
      }
    },
    None => default_runner,
  };

  let pm = match args.pm {
    Some(pm) => pm,
    None if interactive => {
      let default_idx = match default_pm {
        PackageManager::Npm => 0,
        PackageManager::Pnpm => 1,
        PackageManager::Yarn => 2,
        PackageManager::Bun => 3,
      };
      match prompt_choice("Package manager", &["npm", "pnpm", "yarn", "bun"], default_idx) {
        1 => PackageManager::Pnpm,
        2 => PackageManager::Yarn,
        3 => PackageManager::Bun,
        _ => PackageManager::Npm,
      }
    },
    None => default_pm,
  };

  let install = !args.actions.no_install && (!interactive || prompt_yes_no("Install dependencies now?", true));
  let git = !args.actions.no_git && (!interactive || prompt_yes_no("Initialise git repository?", true));

  ResolvedNew {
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
  }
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

fn prompt_choice(question: &str, options: &[&str], default: usize) -> usize {
  let mut out = std::io::stdout().lock();
  let _ = writeln!(out, "◇ {question}");
  for (idx, opt) in options.iter().enumerate() {
    let marker = if idx == default { "●" } else { "○" };
    let _ = writeln!(out, "  {} {}) {opt}", marker, idx + 1);
  }
  let _ = write!(out, "  Select [{}]: ", default + 1);
  let _ = out.flush();
  drop(out);

  let mut line = String::new();
  if std::io::stdin().lock().read_line(&mut line).is_ok() {
    let trimmed = line.trim();
    if let Ok(n) = trimmed.parse::<usize>()
      && (1..=options.len()).contains(&n)
    {
      return n - 1;
    }
  }
  default
}

fn prompt_yes_no(question: &str, default: bool) -> bool {
  let hint = if default { "Y/n" } else { "y/N" };
  let mut out = std::io::stdout().lock();
  let _ = write!(out, "◇ {question} [{hint}]: ");
  let _ = out.flush();
  drop(out);

  let mut line = String::new();
  if std::io::stdin().lock().read_line(&mut line).is_ok() {
    match line.trim().to_ascii_lowercase().as_str() {
      "y" | "yes" => return true,
      "n" | "no" => return false,
      _ => {},
    }
  }
  default
}

fn init_git(root: &Path) {
  if root.join(".git").exists() {
    return;
  }
  match Command::new("git").args(["init", "-q"]).current_dir(root).status() {
    Ok(s) if s.success() => {},
    Ok(s) => eprintln!("pact: git init exited with {s}"),
    Err(e) => eprintln!("pact: git init failed: {e}"),
  }
}

fn install_deps(root: &Path, pm: PackageManager) {
  match Command::new(pm.as_str()).arg("install").current_dir(root).status() {
    Ok(s) if s.success() => {},
    Ok(s) => eprintln!("pact: {} install exited with {s}", pm.as_str()),
    Err(e) => eprintln!("pact: {} install failed: {e}", pm.as_str()),
  }
}

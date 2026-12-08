//! `pact add`, `pact remove`, `pact update` and `pact vendor`: the
//! project's dependencies in `pact.toml`, resolved and pinned in
//! `pact.lock` (`pactbox-packages`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Args;
use pactbox_packages::{
  Cache, Fetcher, Mode, Resolution, VENDOR, add_dependency, cache_for, nodes, read_lock, remove_dependency, resolve,
  write_lock,
};
use pactbox_project::{Dependency, GitPin, MANIFEST, Manifest, find_root};

use crate::ui;

#[derive(Args)]
pub(crate) struct AddArgs {
  /// The dependency's name, its package's `[package].name`.
  name: String,
  /// A git repository; with `--rev` or `--tag`, and `--path` naming the
  /// package's directory in it.
  #[arg(long, conflicts_with = "chain")]
  git: Option<String>,
  /// The commit a git dependency is pinned to.
  #[arg(long, requires = "git", conflicts_with = "tag")]
  rev: Option<String>,
  /// The tag a git dependency is pinned to; the lock records its commit.
  #[arg(long, requires = "git")]
  tag: Option<String>,
  /// A package directory; with `--git`, the package's directory in the
  /// repository.
  #[arg(long)]
  path: Option<String>,
  /// The network an on-chain dependency's modules are on.
  #[arg(long, requires = "modules")]
  chain: Option<String>,
  /// A module an on-chain dependency uses, namespaced; repeated for more.
  #[arg(long = "module", requires = "chain")]
  modules: Vec<String>,
}

#[derive(Args)]
pub(crate) struct RemoveArgs {
  name: String,
}

#[derive(Args)]
pub(crate) struct UpdateArgs {
  /// The dependencies to resolve again; every one when none is named.
  names: Vec<String>,
}

fn fail(e: impl std::fmt::Display) -> ExitCode {
  ui::print_error(&e.to_string());
  ExitCode::FAILURE
}

fn project_root() -> Result<PathBuf, String> {
  let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
  find_root(&cwd).ok_or_else(|| format!("no {MANIFEST} in {} or above it", cwd.display()))
}

fn dependency(args: &AddArgs) -> Result<Dependency, String> {
  match (&args.git, &args.chain, &args.path) {
    (Some(url), None, member) => Ok(Dependency::Git {
      url: url.clone(),
      pin: match (&args.rev, &args.tag) {
        (Some(r), None) => GitPin::Rev(r.clone()),
        (None, Some(t)) => GitPin::Tag(t.clone()),
        _ => return Err("a git dependency is pinned: give --rev or --tag".to_owned()),
      },
      path: member.clone(),
    }),
    (None, Some(network), None) => Ok(Dependency::Chain {
      network: network.clone(),
      modules: args.modules.clone(),
    }),
    (None, None, Some(path)) => Ok(Dependency::Path(path.clone())),
    _ => Err("give one source: --path, --git or --chain".to_owned()),
  }
}

/// Resolves the edited manifest `text` against the current lock; writes
/// the manifest and the new lock only when resolution succeeds.
fn resolve_and_write(root: &Path, text: Option<&str>, mode: &Mode) -> Result<Resolution, String> {
  let path = root.join(MANIFEST);
  let current = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
  let text = text.unwrap_or(&current);
  let manifest = Manifest::parse(&path.display().to_string(), text).map_err(|e| e.to_string())?;
  let lock = read_lock(root)?;
  let cache = cache_for(root).ok_or("no cache directory; set PACT_HOME")?;
  let mut fetch = Fetcher::new(cache, nodes(&manifest));
  let resolution = resolve(root, &manifest, lock.as_ref(), &mut fetch, mode).map_err(|e| e.to_string())?;
  if text != current {
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
  }
  write_lock(root, &resolution.lock)?;
  Ok(resolution)
}

/// Resolves and writes `pact.lock` for a project root, e.g. right after
/// `pact new` writes a manifest that declares `[dependencies]`.
pub(crate) fn resolve_project(root: &Path) -> Result<Resolution, String> {
  resolve_and_write(root, None, &Mode::Normal)
}

fn report(resolution: &Resolution) {
  for r in &resolution.packages {
    let version = r
      .locked
      .version
      .as_deref()
      .map_or_else(String::new, |v| format!(" {v}"));
    crate::outln!("  {}{version} {}", r.name(), r.locked.source);
  }
}

fn report_rich(header: &str, empty_note: Option<&str>, resolution: &Resolution) {
  crate::outln!("{}", ui::success(header));
  if resolution.packages.is_empty() {
    if let Some(note) = empty_note {
      crate::outln!("{}", ui::info(note));
    }
    return;
  }
  let mut table = ui::Table::new(&["Package", "Version", "Source"]).flex(2);
  for r in &resolution.packages {
    let version = r.locked.version.as_deref().map_or_else(|| ui::dim("—"), ui::cyan);
    table.row([ui::bold(r.name()), version, ui::dim(&r.locked.source.to_string())]);
  }
  table.print();
}

pub(crate) fn add(args: &AddArgs) -> ExitCode {
  let run = || -> Result<(), String> {
    let root = project_root()?;
    let dependency = dependency(args)?;
    let path = root.join(MANIFEST);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let edited = add_dependency(&text, &args.name, &dependency)?;
    let resolution = resolve_and_write(&root, Some(&edited), &Mode::Normal)?;
    if ui::is_rich_tty() {
      report_rich(&format!("added `{}`", args.name), None, &resolution);
    } else {
      crate::outln!("Added {}; the project now depends on:", args.name);
      report(&resolution);
    }
    Ok(())
  };
  run().map_or_else(fail, |()| ExitCode::SUCCESS)
}

pub(crate) fn remove(args: &RemoveArgs) -> ExitCode {
  let run = || -> Result<(), String> {
    let root = project_root()?;
    let path = root.join(MANIFEST);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let edited = remove_dependency(&text, &args.name)?;
    let resolution = resolve_and_write(&root, Some(&edited), &Mode::Normal)?;
    if ui::is_rich_tty() {
      report_rich(
        &format!("removed `{}`", args.name),
        Some("no dependencies remaining"),
        &resolution,
      );
    } else {
      crate::outln!("Removed {}; the project now depends on:", args.name);
      report(&resolution);
    }
    Ok(())
  };
  run().map_or_else(fail, |()| ExitCode::SUCCESS)
}

pub(crate) fn update(args: &UpdateArgs) -> ExitCode {
  let run = || -> Result<(), String> {
    let root = project_root()?;
    let names: BTreeSet<String> = args.names.iter().cloned().collect();
    let mode = Mode::Update((!names.is_empty()).then_some(names));
    let resolution = resolve_and_write(&root, None, &mode)?;
    if ui::is_rich_tty() {
      report_rich("updated pact.lock", Some("no dependencies"), &resolution);
    } else {
      crate::outln!("Updated pact.lock:");
      report(&resolution);
    }
    Ok(())
  };
  run().map_or_else(fail, |()| ExitCode::SUCCESS)
}

pub(crate) fn vendor() -> ExitCode {
  let run = || -> Result<(), String> {
    let root = project_root()?;
    let user = Cache::user().ok_or("no cache directory; set PACT_HOME")?;
    let path = root.join(MANIFEST);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let manifest = Manifest::parse(&path.display().to_string(), &text).map_err(|e| e.to_string())?;
    let lock = read_lock(&root)?;
    let mut fetch = Fetcher::new(user.clone(), nodes(&manifest));
    let resolution = resolve(&root, &manifest, lock.as_ref(), &mut fetch, &Mode::Normal).map_err(|e| e.to_string())?;
    user.vendor(&resolution, &Cache::new(root.join(VENDOR)))?;
    write_lock(&root, &resolution.lock)?;
    if ui::is_rich_tty() {
      report_rich(
        &format!("vendored into {VENDOR}/"),
        Some("no dependencies to vendor"),
        &resolution,
      );
    } else {
      crate::outln!("Vendored into {VENDOR}/; pact now reads these packages from there:");
      report(&resolution);
    }
    Ok(())
  };
  run().map_or_else(fail, |()| ExitCode::SUCCESS)
}

/// The packages the lock of the project around the working directory
/// pins, read without the network; none outside a project or without a
/// lock. A lock that cannot be read is reported and ignored, so scripts
/// that load no package still run.
pub(crate) fn locked_here() -> Option<Resolution> {
  let root = find_root(&std::env::current_dir().ok()?)?;
  match pactbox_packages::locked(&root) {
    Ok(r) => r,
    Err(e) => {
      eprintln!("pact: packages: {e}");
      None
    },
  }
}

/// The packages the editor shows beside a workspace folder: those the lock
/// of the folder's project pins, each in its home namespace.
pub(crate) struct EditorPackages;

impl pactbox_lsp::Packages for EditorPackages {
  fn of(&self, folder: &Path) -> Vec<pactbox_lsp::PackageRoot> {
    let Some(root) = find_root(folder) else {
      return Vec::new();
    };
    let Ok(Some(resolution)) = pactbox_packages::locked(&root) else {
      return Vec::new();
    };
    resolution
      .packages
      .iter()
      .filter_map(|r| {
        Some(pactbox_lsp::PackageRoot {
          dir: r.root.clone()?,
          namespace: r.package.as_ref()?.namespace.clone(),
        })
      })
      .collect()
  }
}

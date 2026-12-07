//! `pact codegen`: TypeScript for the project's modules and the
//! dependency modules `[codegen]` lists, written under `[codegen] out`
//! (`docs/plans/js-layer.md` section 3.6).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, ValueEnum};
use kda_pact_codegen::project::generate;
use kda_pact_codegen::{HEADER, Options};
use kda_pact_packages::PackageHost;
use kda_pact_project::CodegenRuntime;
use kda_pact_repl::check::{Disk, Host};

#[derive(Args)]
pub(crate) struct CodegenArgs {
  /// The directory to write to, relative to the working directory;
  /// `[codegen] out` by default.
  #[arg(long, value_name = "DIR")]
  out: Option<PathBuf>,

  /// Write nothing, and fail if the files on disk are not what would be
  /// written.
  #[arg(long)]
  check: bool,

  /// Use declared types only, never inferred ones, as for generated code
  /// a library publishes.
  #[arg(long)]
  declared_only: bool,

  /// The runtime package generated code imports, `@pact-toolbox/wasm` or
  /// `@pact-toolbox/node`; `[codegen] runtime` by default.
  #[arg(long, value_enum)]
  runtime: Option<Runtime>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Runtime {
  Wasm,
  Node,
}

pub(crate) fn run(args: &CodegenArgs) -> ExitCode {
  match codegen(args) {
    Ok(true) => ExitCode::SUCCESS,
    Ok(false) => ExitCode::FAILURE,
    Err(e) => {
      eprintln!("pact: {e}");
      ExitCode::FAILURE
    },
  }
}

pub(crate) struct SyncOptions<'a> {
  pub(crate) out_override: Option<&'a Path>,
  pub(crate) declared_only: bool,
  pub(crate) runtime: Option<CodegenRuntime>,
  pub(crate) check: bool,
  pub(crate) verbose: bool,
}

fn codegen(args: &CodegenArgs) -> Result<bool, String> {
  let project = crate::deploy::project()?;
  let runtime = match args.runtime {
    Some(Runtime::Wasm) => Some(CodegenRuntime::Wasm),
    Some(Runtime::Node) => Some(CodegenRuntime::Node),
    None => None,
  };
  let (ok, _) = sync_project(
    &project,
    &SyncOptions {
      out_override: args.out.as_deref(),
      declared_only: args.declared_only,
      runtime,
      check: args.check,
      verbose: true,
    },
  )?;
  Ok(ok)
}

/// Generates TypeScript for `project` and writes only files whose content
/// changed (and prunes stale generated files). When `opts.check` is true,
/// nothing is written and `Ok((false, ...))` is returned if any file is out of date.
pub(crate) fn sync_project(
  project: &kda_pact_project::ProjectFiles,
  opts: &SyncOptions<'_>,
) -> Result<(bool, Vec<String>), String> {
  let resolution = kda_pact_packages::locked(&project.root)?;
  if resolution.is_none() && !project.manifest.dependencies.is_empty() {
    return Err("pact.toml declares dependencies, but pact.lock is missing; run `pact update` first".to_owned());
  }
  let packages = resolution
    .as_ref()
    .map(PackageHost::new)
    .transpose()
    .map_err(|e| format!("packages: {e}"))?;
  let bound: BTreeSet<String> = resolution
    .iter()
    .flat_map(|r| &r.packages)
    .filter_map(|p| Some(p.package.as_ref()?.namespace.clone()))
    .collect();
  let host: &dyn Host = packages.as_ref().map_or(&Disk, |p| p);
  let options = Options {
    declared_only: opts.declared_only,
    runtime: opts.runtime.unwrap_or(project.manifest.codegen.runtime),
  };
  let (files, errors) = generate(project, host, &bound, options);
  for e in &errors {
    eprintln!("pact: {e}");
  }
  let out = opts
    .out_override
    .map_or_else(|| project.root.join(&project.manifest.codegen.out), Path::to_path_buf);
  let stale = stale(&out, &files);
  if opts.check {
    for path in &stale {
      eprintln!("pact: {} is out of date", out.join(path).display());
    }
    return Ok((errors.is_empty() && stale.is_empty(), stale));
  }
  for path in &stale {
    let file = out.join(path);
    let Some(text) = files.get(path) else {
      std::fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display()))?;
      if opts.verbose {
        crate::outln!("removed {}", file.display());
      }
      continue;
    };
    if let Some(dir) = file.parent() {
      std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    if opts.verbose {
      crate::outln!("wrote {}", file.display());
    }
  }
  Ok((errors.is_empty(), stale))
}

/// The paths under `out` that differ from `files`: missing or other text,
/// and generated files that would no longer be written.
fn stale(out: &Path, files: &BTreeMap<String, String>) -> Vec<String> {
  let mut paths: Vec<String> = files
    .iter()
    .filter(|(path, text)| std::fs::read_to_string(out.join(path)).ok().as_ref() != Some(*text))
    .map(|(path, _)| path.clone())
    .collect();
  let mut on_disk = Vec::new();
  generated(out, "", &mut on_disk);
  paths.extend(on_disk.into_iter().filter(|p| !files.contains_key(p)));
  paths.sort();
  paths
}

/// The `.ts` files under `dir` that `pact codegen` wrote, by their first
/// line, relative to the walk's root.
fn generated(dir: &Path, prefix: &str, out: &mut Vec<String>) {
  let Ok(entries) = std::fs::read_dir(dir) else {
    return;
  };
  for entry in entries.flatten() {
    let name = entry.file_name().to_string_lossy().into_owned();
    let path = entry.path();
    let relative = format!("{prefix}{name}");
    if path.is_dir() {
      generated(&path, &format!("{relative}/"), out);
    } else if path.extension().is_some_and(|e| e == "ts")
      && std::fs::read_to_string(&path).is_ok_and(|t| t.lines().next() == Some(HEADER))
    {
      out.push(relative);
    }
  }
}

#[cfg(test)]
mod tests {
  use kda_pact_project::ProjectFiles;

  use super::{SyncOptions, sync_project};

  #[test]
  fn missing_lockfile_with_dependencies_suggests_pact_update() {
    let dir = std::env::temp_dir().join(format!("kda-pact-cli-codegen-missing-lock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("pact")).unwrap();
    std::fs::write(
      dir.join("pact.toml"),
      r#"
[project]
name = "app"
namespace = "free"
contracts = ["pact/*.pact"]

[dependencies]
kip = { path = "../kip" }
"#,
    )
    .unwrap();
    std::fs::write(
      dir.join("pact/app.pact"),
      "(module app G (defcap G () true) (defun ping:string () \"pong\"))\n",
    )
    .unwrap();
    let project = ProjectFiles::load(&dir).unwrap();
    let err = sync_project(
      &project,
      &SyncOptions {
        out_override: None,
        declared_only: false,
        runtime: None,
        check: true,
        verbose: false,
      },
    )
    .unwrap_err();
    assert!(err.contains("pact update"), "unexpected error: {err}");
    let _ = std::fs::remove_dir_all(&dir);
  }
}

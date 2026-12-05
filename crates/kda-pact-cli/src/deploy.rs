//! `pact deploy`: the project's contracts to one of its networks, as
//! `docs/plans/project-and-deploy.md` designs it, through
//! `kda-pact-project`'s engine and `NodeApi`.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use kda_pact_project::{
  DeployOptions, Manifest, NetworkKind, PlanOptions, ProjectFiles, Report, Secrets, Status, deploy, find_root,
};

use crate::style::Style;

#[derive(Args)]
pub(crate) struct DeployArgs {
  /// The network in pact.toml to deploy to; needed when it has more than
  /// one.
  #[arg(long, value_name = "NAME")]
  network: Option<String>,

  /// Probe and preflight every step and print the plan, sending nothing.
  #[arg(long)]
  dry_run: bool,

  /// Print the report as JSON.
  #[arg(long)]
  json: bool,

  #[command(flatten)]
  plan: PlanArgs,
}

/// What the plan may do that it otherwise refuses.
#[derive(Args)]
struct PlanArgs {
  /// Redefine an existing principal namespace whose user guard is not the
  /// project's keyset.
  #[arg(long)]
  accept_namespace_change: bool,

  /// Run this `once` deploy step again although it ran with other code or
  /// data (repeatable).
  #[arg(long, value_name = "STEP")]
  rerun: Vec<String>,

  /// Upgrade this module although the upgrade breaks its callers
  /// (repeatable).
  #[arg(long, value_name = "MODULE")]
  accept_breaking: Vec<String>,

  /// Write signature data for the keys this process does not hold to
  /// `deployments/<network>/pending/`, to be signed with `pact sign`, and
  /// send them on a later run once every signature is in.
  #[arg(long)]
  offline_sign: bool,
}

/// Key material from this process: environment variables, and the
/// keystore, unlocked through the OS keychain or a prompt.
pub(crate) fn secrets() -> Secrets<'static> {
  Secrets {
    env: &|var| std::env::var(var).ok(),
    keystore: &crate::key::deploy_key,
  }
}

/// The project around the working directory.
pub(crate) fn project() -> Result<ProjectFiles, String> {
  let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
  let root: PathBuf = find_root(&cwd).ok_or_else(|| format!("no pact.toml in {} or above it", cwd.display()))?;
  ProjectFiles::load(&root).map_err(|e| e.to_string())
}

/// The network `name`, or the manifest's only one (only local one, with
/// `local`).
pub(crate) fn network(manifest: &Manifest, name: Option<&str>, local: bool) -> Result<String, String> {
  if let Some(name) = name {
    return if manifest.networks.contains_key(name) {
      Ok(name.to_owned())
    } else {
      Err(format!("pact.toml has no network `{name}`"))
    };
  }
  let candidates: Vec<&String> = manifest
    .networks
    .iter()
    .filter(|(_, n)| !local || matches!(n.kind, NetworkKind::Local(_)))
    .map(|(k, _)| k)
    .collect();
  match candidates.as_slice() {
    [one] => Ok((*one).clone()),
    [] if local => Err("pact.toml has no local network: add a [networks.<name>] with `chains`".to_owned()),
    [] => Err("pact.toml has no networks".to_owned()),
    _ => Err("pact.toml has several networks; choose one with --network".to_owned()),
  }
}

pub(crate) fn run(args: &DeployArgs, style: Style) -> ExitCode {
  let outcome = project().and_then(|files| {
    let network = network(&files.manifest, args.network.as_deref(), false)?;
    let options = DeployOptions {
      dry_run: args.dry_run,
      plan: PlanOptions {
        accept_namespace_change: args.plan.accept_namespace_change,
        rerun: args.plan.rerun.clone(),
        accept_breaking: args.plan.accept_breaking.clone(),
        offline_sign: args.plan.offline_sign,
        chains: None,
      },
      ..DeployOptions::default()
    };
    let input = kda_pact_packages::plan_input(&files.root, &files.manifest, &network)?;
    deploy(&files, &network, &options, &secrets(), input).map_err(|e| e.to_string())
  });
  match outcome {
    Ok(report) => {
      if args.json {
        crate::outln!("{}", report.to_json());
      } else {
        print(&report, style);
      }
      if report.complete() {
        ExitCode::SUCCESS
      } else {
        ExitCode::FAILURE
      }
    },
    Err(e) => {
      eprintln!("pact: {e}");
      ExitCode::FAILURE
    },
  }
}

/// Each step once, with what it did on each chain; outcomes that agree
/// across chains share a line.
pub(crate) fn print(report: &Report, style: Style) {
  let mut steps: Vec<&str> = Vec::new();
  for o in &report.outcomes {
    if !steps.contains(&o.step.as_str()) {
      steps.push(&o.step);
    }
  }
  for step in steps {
    crate::outln!("{step}");
    let mut lines: Vec<(String, Vec<String>)> = Vec::new();
    for o in report.outcomes.iter().filter(|o| o.step == step) {
      let what = match o.status {
        Status::Skipped => format!("skip: {}", o.detail),
        Status::Done => format!("{}: {}", o.action, o.detail),
        Status::Planned => format!("would {}: {}", o.action, o.detail),
        Status::Deferred => format!("checked after earlier steps land: {}", o.detail),
        Status::Refused => style.error(&format!("refused: {}", o.detail)),
        Status::Failed => style.error(&format!("failed: {}", o.detail)),
        Status::Waiting => format!("waiting: {}", o.detail),
      };
      let what = match o.gas {
        Some(gas) => format!("{what} (gas {gas})"),
        None => what,
      };
      match lines.iter_mut().find(|(w, _)| *w == what) {
        Some((_, chains)) => chains.push(o.chain.to_string()),
        None => lines.push((what, vec![o.chain.to_string()])),
      }
    }
    for (what, chains) in lines {
      let label = if chains.len() == 1 { "chain" } else { "chains" };
      crate::outln!("  {label} {}: {what}", chains.join(", "));
    }
  }
  let sent = report.sent();
  if let Some(ns) = &report.namespace {
    crate::outln!("{sent} sent; namespace {ns}");
  } else {
    crate::outln!("{sent} sent");
  }
}

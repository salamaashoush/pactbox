//! `pact deploy`: the project's contracts to one of its networks, as
//! `docs/plans/project-and-deploy.md` designs it, through
//! `pactbox-project`'s engine and `NodeApi`.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use pactbox_project::{
  DeployOptions, Manifest, NetworkKind, PlanOptions, ProjectFiles, Report, Secrets, Status, deploy, find_root,
};

use crate::style::Style;
use crate::ui;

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
    let net_name = network(&files.manifest, args.network.as_deref(), false)?;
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
    let input = pactbox_packages::plan_input(&files.root, &files.manifest, &net_name)?;
    let report = deploy(&files, &net_name, &options, &secrets(), input).map_err(|e| e.to_string())?;
    Ok((net_name, report))
  });
  match outcome {
    Ok((net_name, report)) => {
      if args.json {
        crate::outln!("{}", report.to_json());
      } else if style.is_rich_tty() {
        let title = if args.dry_run {
          format!("Deploy {}  {}", ui::cyan(&net_name), ui::badge_info("dry-run"))
        } else {
          format!("Deploy {}", ui::cyan(&net_name))
        };
        ui::print_header(&title);
        print_rich(&report, args.dry_run, args.network.as_deref());
      } else {
        print_plain(&report, style);
      }
      if report.complete() {
        ExitCode::SUCCESS
      } else {
        ExitCode::FAILURE
      }
    },
    Err(e) => {
      ui::print_error(&e);
      ExitCode::FAILURE
    },
  }
}

/// Each step once, with what it did on each chain; outcomes that agree
/// across chains share a line.
pub(crate) fn print(report: &Report, style: Style) {
  if style.is_rich_tty() {
    print_rich(report, false, None);
  } else {
    print_plain(report, style);
  }
}

fn print_plain(report: &Report, style: Style) {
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
        Status::Refused => style.fail(&format!("refused: {}", o.detail)),
        Status::Failed => style.fail(&format!("failed: {}", o.detail)),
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

struct GroupedRow<'a> {
  status: Status,
  action: &'static str,
  detail: &'a str,
  gas: Option<u64>,
  chains: Vec<u16>,
}

fn print_rich(report: &Report, dry_run: bool, network_flag: Option<&str>) {
  let mut steps: Vec<&str> = Vec::new();
  for o in &report.outcomes {
    if !steps.contains(&o.step.as_str()) {
      steps.push(&o.step);
    }
  }
  let mut table = ui::Table::new(&["", "Step", "Chains", "Result", "Gas"])
    .flex(3)
    .right_align(4);
  for step in steps {
    let mut groups: Vec<GroupedRow<'_>> = Vec::new();
    for o in report.outcomes.iter().filter(|o| o.step == step) {
      let chain = u16::try_from(o.chain.0).unwrap_or(u16::MAX);
      if let Some(existing) = groups
        .iter_mut()
        .find(|g| g.status == o.status && g.action == o.action && g.detail == o.detail.as_str() && g.gas == o.gas)
      {
        existing.chains.push(chain);
      } else {
        groups.push(GroupedRow {
          status: o.status,
          action: o.action,
          detail: &o.detail,
          gas: o.gas,
          chains: vec![chain],
        });
      }
    }
    for (idx, group) in groups.into_iter().enumerate() {
      let glyph = status_glyph(group.status);
      let step_cell = if idx == 0 { ui::bold(step) } else { String::new() };
      let chain_prefix = if group.chains.len() == 1 { "chain" } else { "chains" };
      let chains_cell = ui::dim(&format!("{chain_prefix} {}", ui::collapse_chains(&group.chains)));
      let result_cell = format_result(group.status, group.action, group.detail);
      let gas_cell = group
        .gas
        .map_or_else(String::new, |g| ui::dim(&format!("{} gas", ui::format_int(g))));
      table.row([glyph, step_cell, chains_cell, result_cell, gas_cell]);
    }
  }
  table.print();
  print_rich_summary(report, dry_run, network_flag);
}

fn status_glyph(status: Status) -> String {
  match status {
    Status::Done => ui::glyph_ok(),
    Status::Skipped => ui::glyph_info(),
    Status::Planned => ui::glyph_arrow(),
    Status::Waiting | Status::Deferred => ui::glyph_warn(),
    Status::Refused | Status::Failed => ui::glyph_fail(),
  }
}

fn format_result(status: Status, action: &str, detail: &str) -> String {
  match status {
    Status::Done => format!("{}: {detail}", ui::green(action)),
    Status::Skipped => ui::dim(&format!("skip: {detail}")),
    Status::Planned => format!("{} {detail}", ui::cyan(&format!("would {action}:"))),
    Status::Deferred => ui::yellow(&format!("checked after earlier steps land: {detail}")),
    Status::Waiting => ui::yellow(&format!("waiting: {detail}")),
    Status::Refused => ui::red(&format!("refused: {detail}")),
    Status::Failed => ui::red(&format!("failed: {detail}")),
  }
}

fn print_rich_summary(report: &Report, dry_run: bool, network_flag: Option<&str>) {
  let sent = report.sent();
  let installed = report
    .outcomes
    .iter()
    .filter(|o| o.status == Status::Done && o.action == "install")
    .count();
  let upgraded = report
    .outcomes
    .iter()
    .filter(|o| o.status == Status::Done && o.action == "upgrade")
    .count();
  let planned = report.outcomes.iter().filter(|o| o.status == Status::Planned).count();
  let deferred = report.outcomes.iter().filter(|o| o.status == Status::Deferred).count();
  let skipped = report.outcomes.iter().filter(|o| o.status == Status::Skipped).count();
  let waiting = report.outcomes.iter().filter(|o| o.status == Status::Waiting).count();
  let failed = report
    .outcomes
    .iter()
    .filter(|o| matches!(o.status, Status::Failed | Status::Refused))
    .count();

  let mut parts: Vec<String> = Vec::new();
  if dry_run {
    parts.push(format!("{planned} planned"));
    if deferred > 0 {
      parts.push(format!("{deferred} deferred"));
    }
    parts.push(format!("{skipped} skipped"));
  } else {
    parts.push(format!("{sent} sent"));
    if installed > 0 {
      parts.push(format!("{installed} installed"));
    }
    if upgraded > 0 {
      parts.push(format!("{upgraded} upgraded"));
    }
    parts.push(format!("{skipped} skipped"));
    if waiting > 0 {
      parts.push(ui::yellow(&format!("{waiting} waiting")));
    }
  }
  if failed > 0 {
    parts.push(ui::red(&format!("{failed} failed")));
  }
  if let Some(ns) = &report.namespace {
    parts.push(format!("namespace {}", ui::cyan(ns)));
  }

  let glyph = if !report.ok() {
    ui::glyph_fail()
  } else if waiting > 0 {
    ui::glyph_warn()
  } else {
    ui::glyph_ok()
  };
  let sep = ui::dim(" · ");
  crate::outln!("\n{glyph} {}", parts.join(&sep));

  if dry_run && report.ok() {
    let cmd = match network_flag {
      Some(n) => format!("pact deploy --network {n}"),
      None => "pact deploy".to_owned(),
    };
    ui::print_next_steps(&[("deploy", &cmd)]);
  }
}

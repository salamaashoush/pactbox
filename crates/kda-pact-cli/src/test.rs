//! `pact test`: discovers `.repl` files, runs them in parallel, one session
//! each, and reports per file and in total. With `--name` or a path
//! `FILE:LINE` it runs only some tests of one script, and with `--list` it
//! lists the tests instead of running them.

use std::fmt::Write as _;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::Instant;

use clap::{Args, ValueEnum};
use kda_pact_repl::ReplConfig;
use kda_pact_repl::select::{self, SelectedReport, TestSelector, TestUnit, UnitOutcome};
use kda_pact_repl::test_runner::{self, FileReport, FileStatus};
use kda_pact_vm::GasModel;
use kda_pact_vm::gas::to_gas;
use serde_json::json;

use crate::SessionArgs;
use crate::style::Style;

#[derive(Args)]
pub(crate) struct TestArgs {
  /// Files or directories to search for `.repl` files. `FILE:LINE` runs
  /// only the test or transaction at that line of `FILE`.
  #[arg(default_value = ".")]
  paths: Vec<PathBuf>,

  /// Run only this test of the one script given: a transaction's name,
  /// `transaction -> label`, or the label of an expectation. Repeatable.
  #[arg(short, long = "name", value_name = "TEST")]
  names: Vec<String>,

  /// List the transactions and expectations of each script, with the
  /// names `--name` takes, instead of running them.
  #[arg(long)]
  list: bool,

  /// Run only files whose path contains this text.
  #[arg(short, long)]
  filter: Option<String>,

  /// How many files run at once; defaults to the number of CPUs.
  #[arg(short, long)]
  jobs: Option<NonZeroUsize>,

  /// Report format.
  #[arg(long, value_enum, default_value_t = Format::Human)]
  format: Format,

  /// Write the line, branch and function coverage of every file run,
  /// added together, to `coverage/lcov.info` in the current directory.
  #[arg(short, long)]
  coverage: bool,

  /// Report the gas each test and each top-level form used. Meters with
  /// the table model and no effective limit unless `--gas-model` or
  /// `--gas-limit` say otherwise.
  #[arg(long)]
  gas_report: bool,

  #[command(flatten)]
  session: SessionArgs,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
  Human,
  Json,
}

impl TestArgs {
  fn config(&self, coverage: bool) -> ReplConfig {
    let mut config = self.session.config(coverage);
    if self.gas_report {
      if !self.session.has_gas_model() {
        config.gas_model = GasModel::Table;
      }
      config.gas_limit.get_or_insert(u64::MAX);
    }
    config
  }
}

/// The gas of each unit of the script `r` ran, and of each of its
/// top-level forms.
struct GasReport {
  units: Vec<(TestUnit, u64)>,
  total: u64,
}

impl GasReport {
  fn of(r: &FileReport) -> Self {
    let name = r.path.to_string_lossy();
    let units = std::fs::read_to_string(&r.path)
      .map(|text| select::list_tests(&name, &text))
      .unwrap_or_default();
    let gas = select::unit_gas(&units, &r.gas);
    Self {
      units: units.into_iter().zip(gas).collect(),
      total: r.gas.iter().map(|g| g.milligas).sum(),
    }
  }

  fn describe(&self) -> String {
    let mut out = String::new();
    for (u, milligas) in &self.units {
      let _ = writeln!(
        out,
        "gas {:>10}  {} {} (line {})",
        to_gas(*milligas),
        u.kind.as_str(),
        u.path.as_deref().unwrap_or("(unnamed)"),
        u.span.start.line + 1
      );
    }
    let _ = writeln!(out, "gas {:>10}  total", to_gas(self.total));
    out
  }

  fn to_json(&self, r: &FileReport) -> serde_json::Value {
    let units: Vec<serde_json::Value> = self
      .units
      .iter()
      .map(|(u, milligas)| {
        json!({
          "path": u.path,
          "kind": u.kind.as_str(),
          "line": u.span.start.line + 1,
          "gas": to_gas(*milligas),
          "milligas": milligas,
        })
      })
      .collect();
    let calls: Vec<serde_json::Value> = r
      .gas
      .iter()
      .map(|g| {
        json!({
          "line": g.span.start.line + 1,
          "end_line": g.span.end.line + 1,
          "gas": g.gas(),
          "milligas": g.milligas,
        })
      })
      .collect();
    json!({ "total": to_gas(self.total), "milligas": self.total, "units": units, "calls": calls })
  }
}

/// `FILE:LINE` as the file and the line, when `FILE` exists and the whole
/// does not.
fn file_and_line(path: &Path) -> Option<(PathBuf, u32)> {
  if path.exists() {
    return None;
  }
  let text = path.to_str()?;
  let (file, line) = text.rsplit_once(':')?;
  let line = line.parse().ok()?;
  Path::new(file).is_file().then(|| (PathBuf::from(file), line))
}

pub(crate) fn run(args: &TestArgs, style: Style) -> ExitCode {
  let mut paths = Vec::new();
  let mut lines: Vec<(PathBuf, u32)> = Vec::new();
  for p in &args.paths {
    match file_and_line(p) {
      Some(at) => lines.push(at),
      None => paths.push(p.clone()),
    }
  }
  if args.list {
    paths.extend(lines.into_iter().map(|(p, _)| p));
    return list(&paths, args.format);
  }
  if !args.names.is_empty() || !lines.is_empty() {
    return selected(args, &paths, &lines, style);
  }
  let mut files = match test_runner::discover(&paths, &["repl"]) {
    Ok(f) => f,
    Err(e) => {
      eprintln!("pact: {e}");
      return ExitCode::from(2);
    },
  };
  if let Some(f) = &args.filter {
    files.retain(|p| p.to_string_lossy().contains(f.as_str()));
  }
  let jobs = args
    .jobs
    .or_else(|| std::thread::available_parallelism().ok())
    .unwrap_or(NonZeroUsize::MIN);
  let start = Instant::now();
  let out = Mutex::new(());
  let human = args.format == Format::Human;
  let gas_report = args.gas_report;
  let reports = test_runner::run_files(&files, &args.config(args.coverage), jobs, &|r: &FileReport| {
    if human && let Ok(_guard) = out.lock() {
      crate::out!("{}", describe(r, style));
      if gas_report {
        crate::out!("{}", indent(&GasReport::of(r).describe()));
      }
    }
  });
  let elapsed = start.elapsed();
  if args.coverage {
    let mut total = kda_pact_repl::LcovReport::default();
    for r in &reports {
      if let Some(c) = &r.coverage {
        total.merge(c.clone());
      }
    }
    if let Err(e) = crate::write_coverage(Path::new(crate::COVERAGE_FILE), &total) {
      eprintln!("pact: {e}");
      return ExitCode::from(2);
    }
  }
  let passed = reports.iter().filter(|r| r.passed()).count();
  match args.format {
    Format::Human => {
      let expectations: usize = reports.iter().map(FileReport::passed_count).sum();
      let failed_expectations: usize = reports.iter().map(|r| r.failures().count()).sum();
      let verdict = if passed == reports.len() {
        style.pass("ok")
      } else {
        style.fail("FAILED")
      };
      crate::outln!(
        "\n{verdict}: {passed} of {} files passed; {expectations} expectations passed, {failed_expectations} failed ({:.2}s)",
        reports.len(),
        elapsed.as_secs_f64()
      );
    },
    Format::Json => crate::outln!("{}", to_json(&reports, elapsed.as_secs_f64(), args.gas_report)),
  }
  if passed == reports.len() {
    ExitCode::SUCCESS
  } else {
    ExitCode::FAILURE
  }
}

fn list(paths: &[PathBuf], format: Format) -> ExitCode {
  let files = match test_runner::discover(paths, &["repl"]) {
    Ok(f) => f,
    Err(e) => {
      eprintln!("pact: {e}");
      return ExitCode::from(2);
    },
  };
  let mut listed = Vec::new();
  for file in &files {
    let name = file.to_string_lossy();
    let Ok(text) = std::fs::read_to_string(file) else {
      eprintln!("pact: {name}: cannot be read");
      return ExitCode::from(2);
    };
    for u in select::list_tests(&name, &text) {
      match format {
        Format::Human => crate::outln!(
          "{name}:{:<5} {:<14} {}",
          u.span.start.line + 1,
          u.kind.as_str(),
          u.path.as_deref().unwrap_or("(unnamed)")
        ),
        Format::Json => listed.push(json!({
          "file": &*name,
          "path": u.path,
          "kind": u.kind.as_str(),
          "line": u.span.start.line + 1,
          "end_line": u.span.end.line + 1,
        })),
      }
    }
  }
  if format == Format::Json {
    crate::outln!("{}", serde_json::Value::Array(listed));
  }
  ExitCode::SUCCESS
}

/// Runs the tests `--name` and `FILE:LINE` select, all in one script.
fn selected(args: &TestArgs, paths: &[PathBuf], lines: &[(PathBuf, u32)], style: Style) -> ExitCode {
  let mut files: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
  files.extend(lines.iter().map(|(p, _)| p.as_path()));
  files.sort();
  files.dedup();
  let [file] = files.as_slice() else {
    eprintln!("pact: selecting tests needs exactly one script, not {}", files.len());
    return ExitCode::from(2);
  };
  if !file.is_file() {
    eprintln!("pact: {}: no such script", file.display());
    return ExitCode::from(2);
  }
  let mut selectors: Vec<TestSelector> = args.names.iter().cloned().map(TestSelector::Path).collect();
  selectors.extend(lines.iter().map(|&(_, l)| TestSelector::Line(l)));
  let report = match select::run_file_selected(file, &selectors, args.config(args.coverage)) {
    Ok(r) => r,
    Err(e) => {
      eprintln!("pact: {e}");
      return ExitCode::from(2);
    },
  };
  if let Some(coverage) = &report.file.coverage
    && let Err(e) = crate::write_coverage(Path::new(crate::COVERAGE_FILE), coverage)
  {
    eprintln!("pact: {e}");
    return ExitCode::from(2);
  }
  let units: Vec<TestUnit> = report.units.iter().map(|u| u.unit.clone()).collect();
  let gas = args.gas_report.then(|| select::unit_gas(&units, &report.file.gas));
  match args.format {
    Format::Human => print_selected(&report, file, gas.as_deref(), style),
    Format::Json => crate::outln!("{}", selected_json(&report, file, gas.as_deref())),
  }
  if report.passed() {
    ExitCode::SUCCESS
  } else {
    ExitCode::FAILURE
  }
}

/// The selected tests' outcomes, each with its gas when `gas` is given.
fn print_selected(report: &SelectedReport, file: &Path, gas: Option<&[u64]>, style: Style) {
  let passed = report.units.iter().filter(|u| u.outcome == UnitOutcome::Passed).count();
  for (i, u) in report.units.iter().enumerate() {
    let name = u.unit.path.as_deref().unwrap_or("(unnamed)");
    let line = u.unit.span.start.line + 1;
    let gas = gas.map_or_else(String::new, |g| format!(" gas {}", to_gas(g[i])));
    let name = format!("{name}{gas}");
    match &u.outcome {
      UnitOutcome::Passed => crate::out!("{} {name} (line {line})\n", style.pass("PASS ")),
      UnitOutcome::Failed(f) => {
        crate::out!(
          "{} {name} (line {line})\n{}",
          style.fail("FAIL "),
          indent(&f.join("\n"))
        );
      },
      UnitOutcome::Error(e) => {
        crate::out!("{} {name} (line {line})\n{}", style.fail("ERROR"), indent(e.trim_end()));
      },
    }
  }
  let verdict = if report.passed() {
    style.pass("ok")
  } else {
    style.fail("FAILED")
  };
  crate::outln!(
    "\n{verdict}: {passed} of {} selected tests passed in {} ({:.2}s)",
    report.units.len(),
    file.display(),
    report.file.elapsed.as_secs_f64()
  );
}

fn selected_json(report: &SelectedReport, file: &Path, gas: Option<&[u64]>) -> serde_json::Value {
  let passed = report.units.iter().filter(|u| u.outcome == UnitOutcome::Passed).count();
  let units: Vec<serde_json::Value> = report
    .units
    .iter()
    .enumerate()
    .map(|(i, u)| {
      let (status, failures, error) = match &u.outcome {
        UnitOutcome::Passed => ("passed", Vec::new(), None),
        UnitOutcome::Failed(f) => ("failed", f.clone(), None),
        UnitOutcome::Error(e) => ("error", Vec::new(), Some(e.clone())),
      };
      let mut unit = json!({
        "path": u.unit.path,
        "kind": u.unit.kind.as_str(),
        "line": u.unit.span.start.line + 1,
        "status": status,
        "failures": failures,
        "error": error,
      });
      if let Some(g) = gas {
        unit["gas"] = json!(to_gas(g[i]));
        unit["milligas"] = json!(g[i]);
      }
      unit
    })
    .collect();
  json!({
    "path": file.to_string_lossy(),
    "units": units,
    "summary": {"units": report.units.len(), "passed": passed, "failed": report.units.len() - passed},
  })
}

fn indent(text: &str) -> String {
  let mut out = String::new();
  for l in text.lines() {
    out.push_str("    ");
    out.push_str(l);
    out.push('\n');
  }
  out
}

fn describe(r: &FileReport, style: Style) -> String {
  let path = r.path.display();
  let time = style.dim(&format!("({} ms)", r.elapsed.as_millis()));
  let passed = r.passed_count();
  match &r.status {
    FileStatus::Passed => format!("{} {path} {passed} passed {time}\n", style.pass("PASS ")),
    FileStatus::Failed => {
      let failures: Vec<String> = r.failures().map(ToString::to_string).collect();
      format!(
        "{} {path} {passed} passed, {} failed {time}\n{}",
        style.fail("FAIL "),
        failures.len(),
        indent(&failures.join("\n"))
      )
    },
    FileStatus::Error(e) => format!("{} {path} {time}\n{}", style.fail("ERROR"), indent(e.trim_end())),
    FileStatus::Panicked(e) => format!("{} {path} {time}\n{}", style.warn("PANIC"), indent(e)),
  }
}

fn to_json(reports: &[FileReport], seconds: f64, gas_report: bool) -> serde_json::Value {
  let files: Vec<serde_json::Value> = reports
    .iter()
    .map(|r| {
      let (status, error) = match &r.status {
        FileStatus::Passed => ("passed", None),
        FileStatus::Failed => ("failed", None),
        FileStatus::Error(e) => ("error", Some(e.clone())),
        FileStatus::Panicked(e) => ("panicked", Some(e.clone())),
      };
      let failures: Vec<serde_json::Value> = r
        .failures()
        .map(|t| {
          json!({
            "name": &*t.name,
            "location": t.location.to_string(),
            "message": match &t.outcome {
              kda_pact_repl::TestOutcome::Failed(m) => m.as_str(),
              kda_pact_repl::TestOutcome::Passed => "",
            },
          })
        })
        .collect();
      let mut file = json!({
        "path": r.path.to_string_lossy(),
        "status": status,
        "passed": r.passed_count(),
        "failures": failures,
        "error": error,
        "elapsed_ms": u64::try_from(r.elapsed.as_millis()).unwrap_or(u64::MAX),
      });
      if gas_report {
        file["gas"] = GasReport::of(r).to_json(r);
      }
      file
    })
    .collect();
  let passed = reports.iter().filter(|r| r.passed()).count();
  json!({
    "files": files,
    "summary": {
      "files": reports.len(),
      "passed": passed,
      "failed": reports.len() - passed,
      "seconds": seconds,
    },
  })
}

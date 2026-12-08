//! `pact test`: discovers `.repl` files, runs them in parallel, one session
//! each, and reports every suite and test of each. With `--name`, a path
//! `FILE:LINE` or `--filter` it runs only some tests, and with `--list` it
//! lists the tests instead of running them.

mod human;
mod js;
mod junit;
mod tap;
mod watch;

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use clap::{Args, ValueEnum};
use pactbox_repl::ReplConfig;
use pactbox_repl::report::{self, Event, FileResult, RunResult, Status, SuiteKind};
use pactbox_repl::select::{self, SelectedReport, TestSelector, TestUnit, UnitOutcome};
use pactbox_repl::test_runner::{self, FileReport, FileStatus, RunOptions, Selection};
use pactbox_vm::GasModel;
use pactbox_vm::gas::to_gas;
use serde_json::{Value, json};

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

  /// Run only the files whose path contains PATTERN, and of the other
  /// files only the tests and transactions whose name contains it.
  #[arg(short, long, value_name = "PATTERN")]
  filter: Option<String>,

  /// How many files run at once; defaults to the number of CPUs.
  #[arg(short, long)]
  jobs: Option<NonZeroUsize>,

  /// Report format: a report for people, the final report as JSON, the
  /// events of the run as JSON lines, or TAP.
  #[arg(long, value_enum, default_value_t = Format::Human)]
  format: Format,

  /// How the human format shows the run: every test under its file and
  /// transaction, a character per test, or a line per file.
  #[arg(long, value_enum, default_value_t = Reporter::Tree)]
  reporter: Reporter,

  /// Also write the run as `JUnit` XML to PATH.
  #[arg(long, value_name = "PATH")]
  junit: Option<PathBuf>,

  #[command(flatten)]
  control: Control,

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
  suites: SuiteFilter,

  /// The network of `pact.toml` the JS tests run on, over `[test] network`:
  /// a local network forked per worker, or a remote one each worker
  /// deploys to in a namespace of its own.
  #[arg(long, value_name = "NAME")]
  network: Option<String>,

  /// A running node serving that local network, over `[test] node`: a
  /// `pact devnet` the JS tests deploy to and share, or a node without
  /// `/dev/*` routes, which they use as a remote network.
  #[arg(long, value_name = "URL")]
  node: Option<String>,

  /// Extra arguments passed unchanged to the JS test runner after `--`.
  #[arg(last = true, value_name = "RUNNER_ARGS")]
  runner_args: Vec<String>,

  #[command(flatten)]
  session: SessionArgs,
}

/// Which test suites to run when a project has both `.repl` and JS tests.
#[derive(Args)]
struct SuiteFilter {
  /// Run only `.repl` tests, skipping any configured JS test runner.
  #[arg(long, conflicts_with = "js_only")]
  repl: bool,

  /// Run only the project's JS test runner, skipping `.repl` files.
  #[arg(long = "js", conflicts_with = "repl")]
  js_only: bool,
}

/// When a run stops, and whether it runs again.
#[derive(Args)]
struct Control {
  /// Stop at the first test that does not pass: the scripts running stop
  /// before their next form and no more start.
  #[arg(long)]
  fail_fast: bool,

  /// Run again whenever a script, or a file one loads, changes.
  #[arg(short, long)]
  watch: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
  Human,
  Json,
  Jsonl,
  Tap,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Reporter {
  Tree,
  Dot,
  Summary,
}

impl TestArgs {
  fn config(&self) -> ReplConfig {
    let mut config = self.session.config(self.coverage);
    if self.gas_report {
      if !self.session.has_gas_model() {
        config.gas_model = GasModel::Table;
      }
      config.gas_limit.get_or_insert(u64::MAX);
    }
    config
  }
}

/// A script to run, the tests of it to run, and the units its JSON
/// report lists.
#[derive(Clone)]
struct Script {
  path: PathBuf,
  selection: Selection,
  units: Vec<TestUnit>,
}

/// What a run covers. `selected` names the one script `--name` or
/// `FILE:LINE` selected tests of.
#[derive(Clone)]
struct Plan {
  scripts: Vec<Script>,
  selected: Option<PathBuf>,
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

fn read_units(path: &Path) -> Result<Vec<TestUnit>, String> {
  let name = path.to_string_lossy();
  let text = std::fs::read_to_string(path).map_err(|_| format!("{name}: cannot be read"))?;
  Ok(select::list_tests(&name, &text))
}

/// The scripts and tests the arguments name.
fn plan(args: &TestArgs) -> Result<Plan, String> {
  let mut paths = Vec::new();
  let mut lines: Vec<(PathBuf, u32)> = Vec::new();
  for p in &args.paths {
    match file_and_line(p) {
      Some(at) => lines.push(at),
      None => paths.push(p.clone()),
    }
  }
  if !args.names.is_empty() || !lines.is_empty() {
    let mut files: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
    files.extend(lines.iter().map(|(p, _)| p.as_path()));
    files.sort();
    files.dedup();
    let [file] = files.as_slice() else {
      return Err(format!("selecting tests needs exactly one script, not {}", files.len()));
    };
    if !file.is_file() {
      return Err(format!("{}: no such script", file.display()));
    }
    let mut selectors: Vec<TestSelector> = args.names.iter().cloned().map(TestSelector::Path).collect();
    selectors.extend(lines.iter().map(|&(_, l)| TestSelector::Line(l)));
    let units = select::select(&read_units(file)?, &selectors).map_err(|e| e.to_string())?;
    return Ok(Plan {
      scripts: vec![Script {
        path: file.to_path_buf(),
        selection: Selection::Units(units.clone()),
        units,
      }],
      selected: Some(file.to_path_buf()),
    });
  }
  let files = test_runner::discover(&paths, &["repl"]).map_err(|e| e.to_string())?;
  let mut scripts = Vec::new();
  for path in files {
    let units = read_units(&path)?;
    let Some(pattern) = &args.filter else {
      scripts.push(Script {
        path,
        selection: Selection::All,
        units,
      });
      continue;
    };
    if path.to_string_lossy().contains(pattern.as_str()) {
      scripts.push(Script {
        path,
        selection: Selection::All,
        units,
      });
      continue;
    }
    let matched = select::matching(&units, pattern);
    if !matched.is_empty() {
      scripts.push(Script {
        path,
        selection: Selection::Units(matched.clone()),
        units: matched,
      });
    }
  }
  Ok(Plan {
    scripts,
    selected: None,
  })
}

pub(crate) fn run(args: &TestArgs, style: Style) -> ExitCode {
  if args.list {
    return list(args, style);
  }
  let cwd = match std::env::current_dir() {
    Ok(d) => d,
    Err(e) => {
      eprintln!("pact: {e}");
      return ExitCode::from(2);
    },
  };
  let selecting_single = !args.names.is_empty() || args.paths.iter().any(|p| file_and_line(p).is_some());
  let discovered_js = if args.suites.repl || (selecting_single && !args.suites.js_only) {
    None
  } else {
    match js::discover(&cwd, args.suites.js_only) {
      Ok(d) => d,
      Err(e) => {
        eprintln!("pact: {e}");
        return ExitCode::from(2);
      },
    }
  };

  if args.suites.js_only {
    let Some(d) = discovered_js else {
      return ExitCode::from(2);
    };
    return run_js_only(&d, args);
  }

  let plan = match plan(args) {
    Ok(p) => p,
    Err(e) => {
      eprintln!("pact: {e}");
      return ExitCode::from(2);
    },
  };
  if args.control.watch {
    if let Some(d) = discovered_js {
      return run_js_watch(&d, args);
    }
    return watch::run(args, plan, style);
  }

  let defer_json = discovered_js.is_some() && args.format == Format::Json;
  let (repl_code, repl_run) = execute_inner(args, &plan, style, defer_json);
  let Some(d) = discovered_js else {
    return repl_code;
  };
  if args.control.fail_fast && !repl_run.passed() {
    if defer_json {
      crate::outln!("{}", to_json(&repl_run, &plan, args.gas_report));
    }
    return repl_code;
  }
  finish_with_js(&d, args, &plan, repl_code, &repl_run, defer_json, style)
}

fn run_js_watch(d: &js::Discovered, args: &TestArgs) -> ExitCode {
  match js::run_watch(d, args) {
    Ok(st) if st.success() => ExitCode::SUCCESS,
    Ok(st) if st.code().is_none() => ExitCode::from(2),
    Ok(_) => ExitCode::FAILURE,
    Err(e) => {
      eprintln!("pact: {e}");
      ExitCode::from(2)
    },
  }
}

fn run_js_only(d: &js::Discovered, args: &TestArgs) -> ExitCode {
  if args.control.watch {
    return run_js_watch(d, args);
  }
  match js::run(d, args) {
    Ok(outcome) => {
      if args.format == Format::Json {
        crate::outln!("{}", json!({ "js": outcome.to_json() }));
      }
      if outcome.signal_or_error {
        ExitCode::from(2)
      } else if outcome.ok {
        ExitCode::SUCCESS
      } else {
        ExitCode::FAILURE
      }
    },
    Err(e) => {
      eprintln!("pact: {e}");
      ExitCode::from(2)
    },
  }
}

fn finish_with_js(
  d: &js::Discovered,
  args: &TestArgs,
  plan: &Plan,
  repl_code: ExitCode,
  repl_run: &RunResult,
  defer_json: bool,
  style: Style,
) -> ExitCode {
  let js_outcome = match js::run(d, args) {
    Ok(o) => o,
    Err(e) => {
      eprintln!("pact: {e}");
      return ExitCode::from(2);
    },
  };
  if defer_json {
    let mut report = to_json(repl_run, plan, args.gas_report);
    report["js"] = js_outcome.to_json();
    crate::outln!("{report}");
  } else if args.format == Format::Human {
    print_combined_summary(repl_run, &js_outcome, style);
  }
  if repl_code == ExitCode::from(2) || js_outcome.signal_or_error {
    ExitCode::from(2)
  } else if !repl_run.passed() || !js_outcome.ok {
    ExitCode::FAILURE
  } else {
    ExitCode::SUCCESS
  }
}

fn print_combined_summary(repl: &RunResult, js: &js::JsOutcome, style: Style) {
  let c = repl.counts();
  let repl_passed = u64::try_from(c.passed).unwrap_or(0);
  let repl_failed = u64::try_from(c.failed + c.errors).unwrap_or(0);
  if !style.colors_stdout() {
    if js.counts_known {
      let total_passed = repl_passed + js.passed;
      let total_failed = repl_failed + js.failed;
      // A file that fails before its tests run (a hook, an import) fails the
      // run with no test counted as failed.
      let unfinished = if !js.ok && js.failed == 0 {
        ", the run failed"
      } else {
        ""
      };
      crate::outln!(
        "\nSummary: repl {} passed, {} failed | {} {} passed, {} failed{} | total {} passed, {} failed",
        repl_passed,
        repl_failed,
        js.runner.as_str(),
        js.passed,
        js.failed,
        unfinished,
        total_passed,
        total_failed,
      );
    } else {
      let js_status = if js.ok { "passed" } else { "failed" };
      crate::outln!(
        "\nSummary: repl {} passed, {} failed | {} {}",
        repl_passed,
        repl_failed,
        js.runner.as_str(),
        js_status,
      );
    }
    return;
  }

  let glyph = if repl.passed() && js.ok {
    style.pass("✓")
  } else {
    style.fail("✗")
  };
  let sep = style.dim("|");
  let fmt_failed = |n: u64| {
    if n > 0 {
      style.fail(&format!("{n} failed"))
    } else {
      style.dim("0 failed")
    }
  };
  if js.counts_known {
    let total_passed = repl_passed + js.passed;
    let total_failed = repl_failed + js.failed;
    let unfinished = if !js.ok && js.failed == 0 {
      style.fail(", the run failed")
    } else {
      String::new()
    };
    crate::outln!(
      "\n{glyph} {} repl {}, {} {sep} {} {}, {}{unfinished} {sep} {} {}, {}",
      style.bold("Summary:"),
      style.pass(&format!("{repl_passed} passed")),
      fmt_failed(repl_failed),
      style.bold(js.runner.as_str()),
      style.pass(&format!("{} passed", js.passed)),
      fmt_failed(js.failed),
      style.bold("total"),
      style.pass(&format!("{total_passed} passed")),
      fmt_failed(total_failed),
    );
  } else {
    let js_status = if js.ok {
      style.pass("passed")
    } else {
      style.fail("failed")
    };
    crate::outln!(
      "\n{glyph} {} repl {}, {} {sep} {} {js_status}",
      style.bold("Summary:"),
      style.pass(&format!("{repl_passed} passed")),
      fmt_failed(repl_failed),
      style.bold(js.runner.as_str()),
    );
  }
}

/// Runs `plan` and reports it; the exit code and the run.
fn execute(args: &TestArgs, plan: &Plan, style: Style) -> (ExitCode, RunResult) {
  execute_inner(args, plan, style, false)
}

fn execute_inner(args: &TestArgs, plan: &Plan, style: Style, defer_json: bool) -> (ExitCode, RunResult) {
  let jobs = args
    .jobs
    .or_else(|| std::thread::available_parallelism().ok())
    .unwrap_or(NonZeroUsize::MIN);
  let live = Arc::new(Mutex::new(human::Live::new(args.reporter, style, args.gas_report)));
  let sink: Arc<dyn Fn(&Event<'_>) + Send + Sync> = match args.format {
    Format::Human => {
      let live = live.clone();
      Arc::new(move |e| {
        if let Ok(mut live) = live.lock() {
          live.event(e);
        }
      })
    },
    Format::Jsonl => {
      let lock = Arc::new(Mutex::new(()));
      Arc::new(move |e| {
        if let Ok(_guard) = lock.lock() {
          crate::outln!("{}", report::json::event(e));
        }
      })
    },
    Format::Json | Format::Tap => Arc::new(|_| {}),
  };
  if args.format == Format::Jsonl {
    crate::outln!("{}", json!({ "event": "run-started", "files": plan.scripts.len() }));
  }
  let scripts: Vec<(PathBuf, Selection)> = plan
    .scripts
    .iter()
    .map(|s| (s.path.clone(), s.selection.clone()))
    .collect();
  let options = RunOptions {
    jobs,
    fail_fast: args.control.fail_fast,
  };
  let run = test_runner::run_files(&scripts, &args.config(), options, &sink);
  if let Ok(mut live) = live.lock() {
    live.end();
  }
  let mut code = if run.passed() {
    ExitCode::SUCCESS
  } else {
    ExitCode::FAILURE
  };
  if args.coverage {
    let mut total = pactbox_repl::LcovReport::default();
    for r in &run.files {
      if let Some(c) = &r.coverage {
        total.merge(c.clone());
      }
    }
    if let Err(e) = crate::write_coverage(Path::new(crate::COVERAGE_FILE), &total) {
      eprintln!("pact: {e}");
      code = ExitCode::from(2);
    }
  }
  match args.format {
    Format::Human => crate::out!(
      "{}",
      human::finish(&run, plan.selected.as_deref(), style, &|p| std::fs::read_to_string(p)
        .ok())
    ),
    Format::Json if !defer_json => crate::outln!("{}", to_json(&run, plan, args.gas_report)),
    Format::Json => {},
    Format::Jsonl => crate::outln!(
      "{}",
      json!({
        "event": "run-finished",
        "passed": run.passed(),
        "tests": report::json::counts(&run.counts()),
        "not_run": run.not_run.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
        "duration_us": u64::try_from(run.duration.as_micros()).unwrap_or(u64::MAX),
      })
    ),
    Format::Tap => crate::out!("{}", tap::report(&run)),
  }
  if let Some(path) = &args.junit
    && let Err(e) = std::fs::write(path, junit::report(&run))
  {
    eprintln!("pact: {}: {e}", path.display());
    code = ExitCode::from(2);
  }
  (code, run)
}

fn list(args: &TestArgs, style: Style) -> ExitCode {
  let mut paths: Vec<PathBuf> = Vec::new();
  for p in &args.paths {
    paths.push(file_and_line(p).map_or_else(|| p.clone(), |(f, _)| f));
  }
  let files = match test_runner::discover(&paths, &["repl"]) {
    Ok(f) => f,
    Err(e) => {
      eprintln!("pact: {e}");
      return ExitCode::from(2);
    },
  };
  let mut listed = Vec::new();
  for file in &files {
    let name = file.to_string_lossy();
    let units = match read_units(file) {
      Ok(u) => u,
      Err(e) => {
        eprintln!("pact: {e}");
        return ExitCode::from(2);
      },
    };
    let mut tx: Option<&TestUnit> = None;
    for u in &units {
      let suite = if u.kind == select::UnitKind::Transaction {
        tx = Some(u);
        None
      } else {
        tx.filter(|t| t.span.start.line <= u.span.start.line && u.span.end.line <= t.span.end.line)
      };
      match args.format {
        Format::Human if style.colors_stdout() => {
          let loc = format!("{name}:{:<5}", u.span.start.line + 1);
          let kind = format!("{:<14}", u.kind.as_str());
          let label = u.path.as_deref().unwrap_or("(unnamed)");
          crate::outln!("{} {} {}", style.cyan(&loc), style.dim(&kind), style.bold(label));
        },
        Format::Human | Format::Tap => crate::outln!(
          "{name}:{:<5} {:<14} {}",
          u.span.start.line + 1,
          u.kind.as_str(),
          u.path.as_deref().unwrap_or("(unnamed)")
        ),
        Format::Json | Format::Jsonl => {
          let entry = json!({
            "file": &*name,
            "path": u.path,
            "kind": u.kind.as_str(),
            "line": u.span.start.line + 1,
            "end_line": u.span.end.line + 1,
            "role": if u.kind == select::UnitKind::Transaction { "suite" } else { "test" },
            "suite": suite.map(|t| json!({ "name": t.path, "line": t.span.start.line + 1 })),
            "span": report::json::span(&u.span),
          });
          if args.format == Format::Jsonl {
            crate::outln!("{entry}");
          } else {
            listed.push(entry);
          }
        },
      }
    }
  }
  if args.format == Format::Json {
    crate::outln!("{}", Value::Array(listed));
  }
  ExitCode::SUCCESS
}

/// The gas of each transaction and test of a file, as the report lists
/// them: path or label, kind, line and milligas.
fn gas_units(r: &FileResult) -> Vec<(String, &'static str, u32, u64)> {
  let mut out = Vec::new();
  for s in &r.suites {
    if s.info.kind == SuiteKind::Transaction {
      out.push((
        s.info.name.clone().unwrap_or_else(|| "(unnamed)".to_owned()),
        "transaction",
        s.info.span.start.line + 1,
        s.milligas.unwrap_or(0),
      ));
    }
    for t in &s.tests {
      out.push((
        human::full_name(t),
        t.info.kind.as_str(),
        t.info.span.start.line + 1,
        t.milligas.unwrap_or(0),
      ));
    }
  }
  out
}

fn gas_json(r: &FileResult) -> Value {
  let units: Vec<Value> = gas_units(r)
    .into_iter()
    .map(|(path, kind, line, milligas)| {
      json!({ "path": path, "kind": kind, "line": line, "gas": to_gas(milligas), "milligas": milligas })
    })
    .collect();
  let calls: Vec<Value> = r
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
  let total: u64 = r.gas.iter().map(|g| g.milligas).sum();
  json!({ "total": to_gas(total), "milligas": total, "units": units, "calls": calls })
}

/// The units of `script` with their outcomes, in the shape the selected
/// report has always had, so a whole-file report reads the same way.
fn units_json(script: &Script, r: &FileResult, gas_report: bool) -> Vec<Value> {
  let report = SelectedReport::of(r, script.units.clone());
  let gas = gas_units(r);
  report
    .units
    .iter()
    .map(|u| {
      let (status, failures, error) = match &u.outcome {
        UnitOutcome::Passed => ("passed", Vec::new(), None),
        UnitOutcome::Failed(f) => ("failed", f.clone(), None),
        UnitOutcome::Error(e) => ("error", Vec::new(), Some(e.clone())),
      };
      let line = u.unit.span.start.line + 1;
      let mut unit = json!({
        "file": r.path.to_string_lossy(),
        "path": u.unit.path,
        "kind": u.unit.kind.as_str(),
        "line": line,
        "end_line": u.unit.span.end.line + 1,
        "status": status,
        "failures": failures,
        "error": error,
      });
      if gas_report && let Some((_, _, _, milligas)) = gas.iter().find(|g| g.2 == line && g.1 == u.unit.kind.as_str()) {
        unit["gas"] = json!(to_gas(*milligas));
        unit["milligas"] = json!(milligas);
      }
      unit
    })
    .collect()
}

/// The final JSON report: the model's files, suites and tests, beside the
/// fields earlier versions of this report had.
fn to_json(run: &RunResult, plan: &Plan, gas_report: bool) -> Value {
  let mut units = Vec::new();
  let files: Vec<Value> = run
    .files
    .iter()
    .map(|r| {
      let legacy = FileReport::of(r);
      let (status, error) = match &legacy.status {
        FileStatus::Passed => ("passed", None),
        FileStatus::Failed => ("failed", None),
        FileStatus::Error(e) => ("error", Some(e.clone())),
        FileStatus::Panicked(e) => ("panicked", Some(e.clone())),
      };
      let failures: Vec<Value> = legacy
        .failures()
        .map(|t| {
          json!({
            "name": &*t.name,
            "location": t.location.to_string(),
            "message": match &t.outcome {
              pactbox_repl::TestOutcome::Failed(m) => m.as_str(),
              pactbox_repl::TestOutcome::Passed => "",
            },
          })
        })
        .collect();
      let mut file = report::json::file(r);
      file["status"] = json!(status);
      file["passed"] = json!(legacy.passed_count());
      file["failures"] = json!(failures);
      file["error"] = json!(error);
      file["elapsed_ms"] = json!(u64::try_from(r.duration.as_millis()).unwrap_or(u64::MAX));
      if gas_report {
        file["gas"] = gas_json(r);
      }
      if let Some(script) = plan.scripts.iter().find(|s| s.path == r.path) {
        units.extend(units_json(script, r, gas_report));
      }
      file
    })
    .collect();
  let tests = report::json::counts(&run.counts());
  if let Some(path) = &plan.selected {
    let passed = units.iter().filter(|u| u["status"] == "passed").count();
    return json!({
      "path": path.to_string_lossy(),
      "units": units,
      "summary": { "units": units.len(), "passed": passed, "failed": units.len() - passed, "tests": tests },
      "files": files,
      "not_run": [],
    });
  }
  let passed = run.files.iter().filter(|r| r.status == Status::Passed).count();
  json!({
    "files": files,
    "units": units,
    "not_run": run.not_run.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
    "summary": {
      "files": run.files.len() + run.not_run.len(),
      "passed": passed,
      "failed": run.files.len() + run.not_run.len() - passed,
      "seconds": run.duration.as_secs_f64(),
      "tests": tests,
    },
  })
}

#[cfg(test)]
mod tests {
  use std::path::Path;
  use std::rc::Rc;
  use std::sync::Arc;
  use std::time::Duration;

  use pactbox_repl::ReplConfig;
  use pactbox_repl::files::Memory;
  use pactbox_repl::report::{self, RunResult};
  use pactbox_repl::test_runner::{Observer, Selection, run_script};

  use super::{human, junit, tap};
  use crate::style::Style;

  const SCRIPT: &str = r#"(begin-tx "setup")
(module coin g
  (defcap g () true)
  (defcap TRANSFER (from:string to:string amount:decimal) @event true)
  (defun pay (from:string to:string amount:decimal)
    (with-capability (TRANSFER from to amount) { "from": from, "amounts": [1 2 amount] })))
(commit-tx)
(begin-tx "transfers")
(expect "alice pays" { "from": "alice", "amounts": [1 2 1.0] } (coin.pay "alice" "bob" 1.0))
(expect "bob pays" { "from": "bob", "amounts": [1 3 2.0] } (coin.pay "bob" "carol" 2.0))
(expect-emitted "emitted" "coin.TRANSFER" ["bob" "carol" 2.0])
(commit-tx)
(expect-failure "refuses" "nope" (enforce false "nope"))
(begin-tx "broken")
(enforce false "setup failed")
(expect "never" 1 1)
(commit-tx)
"#;

  /// The run of `SCRIPT` with a clock that never moves.
  fn run() -> (RunResult, Memory, Vec<String>) {
    let memory = Memory::default();
    memory.insert("t.repl", SCRIPT);
    let config = ReplConfig {
      files: Arc::new(memory.clone()),
      ..ReplConfig::default()
    };
    let events = Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = events.clone();
    let observer = Observer {
      on_event: Box::new(move |e| {
        let mut v = report::json::event(e);
        strip_durations(&mut v);
        log.borrow_mut().push(v.to_string());
      }),
      ..Observer::quiet(Rc::new(|| Duration::ZERO))
    };
    let file = run_script(Path::new("t.repl"), config, &Selection::All, observer);
    let lines = events.borrow().clone();
    (
      RunResult {
        files: vec![file],
        duration: Duration::ZERO,
        not_run: Vec::new(),
      },
      memory,
      lines,
    )
  }

  /// Compares `actual` with the file `snapshots/{name}`, or writes it there
  /// when `UPDATE_SNAPSHOTS` is set.
  fn snapshot(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("src/test/snapshots")
      .join(name);
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
      std::fs::write(&path, actual).unwrap();
      return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(expected == actual, "{name} differs; actual:\n{actual}");
  }

  fn strip_durations(v: &mut serde_json::Value) {
    if let Some(o) = v.as_object_mut() {
      o.retain(|k, _| k != "span" && k != "milligas");
      for (_, x) in o.iter_mut() {
        strip_durations(x);
      }
    } else if let Some(a) = v.as_array_mut() {
      a.iter_mut().for_each(strip_durations);
    }
  }

  #[test]
  fn the_tree_shows_every_test_then_each_failure_in_full() {
    let (run, memory, _) = run();
    let style = Style::plain();
    let read = |p: &str| pactbox_repl::files::Files::read(&memory, p).ok();
    let out = format!(
      "{}{}",
      human::tree(&run.files[0], style, false),
      human::finish(&run, None, style, &read)
    );
    snapshot("tree.txt", &out);
  }

  #[test]
  fn the_summary_line_counts_tests_and_files() {
    let (run, _, _) = run();
    assert_eq!(
      human::file_line(&run.files[0], Style::plain()),
      "ERROR t.repl  3 passed, 1 failed, 1 skipped (0 ms)\n"
    );
    assert_eq!(
      human::summary(&run, Some(Path::new("t.repl")), Style::plain()),
      "\nFAILED: 3 of 5 selected tests passed, 1 failed, 1 skipped in t.repl (0.00s)\n"
    );
  }

  #[test]
  fn junit_has_a_case_per_test_and_one_per_suite_error() {
    let (run, _, _) = run();
    snapshot("junit.xml", &junit::report(&run));
  }

  #[test]
  fn tap_has_a_point_per_test() {
    let (run, _, _) = run();
    snapshot("tap.txt", &tap::report(&run));
  }

  #[test]
  fn json_lines_stream_each_event() {
    let (_, _, events) = run();
    snapshot("events.jsonl", &(events.join("\n") + "\n"));
  }

  #[test]
  fn the_json_report_nests_tests_in_suites() {
    let (run, _, _) = run();
    let mut v = report::json::run(&run);
    strip_durations(&mut v);
    let file = &v["files"][0];
    assert_eq!(
      file["tests"],
      serde_json::json!({"total": 5, "passed": 3, "failed": 1, "errors": 0, "skipped": 1})
    );
    let suites: Vec<(&str, &str)> = file["suites"]
      .as_array()
      .unwrap()
      .iter()
      .map(|s| (s["kind"].as_str().unwrap(), s["status"].as_str().unwrap()))
      .collect();
    assert_eq!(
      suites,
      [
        ("transaction", "passed"),
        ("transaction", "failed"),
        ("script", "passed"),
        ("transaction", "error")
      ]
    );
    let failure = &file["suites"][1]["tests"][1]["failure"];
    assert_eq!(failure["expected"], "{\"amounts\": [1 3 2.0],\"from\": \"bob\"}");
    assert_eq!(
      failure["differences"],
      serde_json::json!([{"path": ".amounts[1]", "expected": "3", "actual": "2"}])
    );
  }
}

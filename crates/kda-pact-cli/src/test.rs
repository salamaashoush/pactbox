//! `pact test`: discovers `.repl` files, runs them in parallel, one session
//! each, and reports per file and in total.

use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::Instant;

use clap::{Args, ValueEnum};
use kda_pact_repl::test_runner::{self, FileReport, FileStatus};
use serde_json::json;

use crate::SessionArgs;
use crate::style::Style;

#[derive(Args)]
pub(crate) struct TestArgs {
  /// Files or directories to search for `.repl` files.
  #[arg(default_value = ".")]
  paths: Vec<PathBuf>,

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

  #[command(flatten)]
  session: SessionArgs,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
  Human,
  Json,
}

pub(crate) fn run(args: &TestArgs, style: Style) -> ExitCode {
  let mut files = match test_runner::discover(&args.paths, &["repl"]) {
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
  let reports = test_runner::run_files(&files, args.session.config(args.coverage), jobs, &|r: &FileReport| {
    if human && let Ok(_guard) = out.lock() {
      crate::out!("{}", describe(r, style));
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
    if let Err(e) = crate::write_coverage(std::path::Path::new(crate::COVERAGE_FILE), &total) {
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
    Format::Json => crate::outln!("{}", to_json(&reports, elapsed.as_secs_f64())),
  }
  if passed == reports.len() {
    ExitCode::SUCCESS
  } else {
    ExitCode::FAILURE
  }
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

fn to_json(reports: &[FileReport], seconds: f64) -> serde_json::Value {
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
      json!({
        "path": r.path.to_string_lossy(),
        "status": status,
        "passed": r.passed_count(),
        "failures": failures,
        "error": error,
        "elapsed_ms": u64::try_from(r.elapsed.as_millis()).unwrap_or(u64::MAX),
      })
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

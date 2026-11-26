//! Runs script files as tests: each in its own session, several at once.
//!
//! A file passes when it runs without an uncaught error and every result it
//! recorded passed, which is the reference's own criterion for its test
//! suite (`pact-tests/Pact/Core/Test/ReplTests.hs`).

use std::num::NonZeroUsize;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use kda_pact_ir::Span;

use crate::coverage::LcovReport;
use crate::host::ReplConfig;
use crate::output::Discard;
use crate::repl::{FormGas, Repl, ReplError, TestResult};

#[derive(Clone, Debug)]
pub enum FileStatus {
  Passed,
  /// The script ran to the end, but some results failed.
  Failed,
  /// The script stopped at an uncaught error, rendered as the reference
  /// renders it.
  Error(String),
  /// The evaluator panicked: a bug here, not in the script.
  Panicked(String),
}

#[derive(Clone, Debug)]
pub struct FileReport {
  pub path: PathBuf,
  pub status: FileStatus,
  pub results: Vec<TestResult>,
  /// Where the uncaught error that stopped the script was raised.
  pub error_span: Option<Span>,
  /// When the session counted coverage and the script did not abort.
  pub coverage: Option<LcovReport>,
  /// The gas each top-level form used.
  pub gas: Vec<FormGas>,
  pub elapsed: Duration,
}

impl FileReport {
  #[must_use]
  pub fn passed(&self) -> bool {
    matches!(self.status, FileStatus::Passed)
  }

  #[must_use]
  pub fn passed_count(&self) -> usize {
    self.results.iter().filter(|r| r.passed()).count()
  }

  pub fn failures(&self) -> impl Iterator<Item = &TestResult> {
    self.results.iter().filter(|r| !r.passed())
  }
}

/// Runs one script in a fresh session, discarding its output.
#[must_use]
pub fn run_file(path: &Path, config: ReplConfig) -> FileReport {
  let start = Instant::now();
  let outcome = catch_unwind(AssertUnwindSafe(|| {
    let mut repl = Repl::new(config, Discard);
    let result = repl.run_file(&path.to_string_lossy());
    let coverage = match &result {
      Ok(()) | Err(ReplError::Pact { .. }) => repl.coverage(),
      Err(ReplError::Io { .. } | ReplError::Abort(_)) => None,
    };
    let span = match &result {
      Err(ReplError::Pact { error, .. }) => Some(error.repl_span().clone()),
      _ => None,
    };
    (
      result.map_err(|e| (e.to_string(), span)),
      repl.results(),
      coverage,
      repl.gas(),
    )
  }));
  let (status, results, coverage, error_span, gas) = match outcome {
    Ok((Ok(()), results, coverage, gas)) => {
      let status = if results.iter().all(TestResult::passed) {
        FileStatus::Passed
      } else {
        FileStatus::Failed
      };
      (status, results, coverage, None, gas)
    },
    Ok((Err((rendered, span)), results, coverage, gas)) => (FileStatus::Error(rendered), results, coverage, span, gas),
    Err(panic) => (
      FileStatus::Panicked(panic_text(panic.as_ref())),
      Vec::new(),
      None,
      None,
      Vec::new(),
    ),
  };
  FileReport {
    path: path.to_owned(),
    status,
    results,
    error_span,
    coverage,
    gas,
    elapsed: start.elapsed(),
  }
}

/// Runs every file on up to `jobs` threads and returns the reports in the
/// order of `paths`. `on_done` sees each report as soon as it is ready.
pub fn run_files(
  paths: &[PathBuf],
  config: &ReplConfig,
  jobs: NonZeroUsize,
  on_done: &(dyn Fn(&FileReport) + Sync),
) -> Vec<FileReport> {
  let next = AtomicUsize::new(0);
  let slots: Mutex<Vec<Option<FileReport>>> = Mutex::new(vec![None; paths.len()]);
  let workers = jobs.get().min(paths.len().max(1));
  std::thread::scope(|scope| {
    for _ in 0..workers {
      scope.spawn(|| {
        loop {
          let i = next.fetch_add(1, Ordering::Relaxed);
          let Some(path) = paths.get(i) else { break };
          let report = run_file(path, config.clone());
          on_done(&report);
          if let Ok(mut slots) = slots.lock() {
            slots[i] = Some(report);
          }
        }
      });
    }
  });
  slots.into_inner().unwrap_or_default().into_iter().flatten().collect()
}

/// Each file named, and every file with one of `extensions` under each
/// directory named, sorted, without duplicates.
///
/// # Errors
///
/// A path that does not exist or a directory that cannot be read.
pub fn discover(paths: &[PathBuf], extensions: &[&str]) -> std::io::Result<Vec<PathBuf>> {
  let mut out = Vec::new();
  for p in paths {
    if p.is_dir() {
      walk(p, extensions, &mut out)?;
    } else if p.exists() {
      out.push(p.clone());
    } else {
      return Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        format!("{}: no such file or directory", p.display()),
      ));
    }
  }
  out.sort();
  out.dedup();
  Ok(out)
}

fn walk(dir: &Path, extensions: &[&str], out: &mut Vec<PathBuf>) -> std::io::Result<()> {
  for entry in std::fs::read_dir(dir)? {
    let path = entry?.path();
    if path.is_dir() {
      walk(&path, extensions, out)?;
    } else if path.extension().is_some_and(|e| extensions.iter().any(|x| e == *x)) {
      // A script found under `.` runs as `pact FILE` would run it from
      // here, which decides the names its loads are covered under.
      out.push(path.strip_prefix(".").map_or_else(|_| path.clone(), Path::to_path_buf));
    }
  }
  Ok(())
}

pub(crate) fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
  if let Some(s) = panic.downcast_ref::<&str>() {
    (*s).to_owned()
  } else if let Some(s) = panic.downcast_ref::<String>() {
    s.clone()
  } else {
    "panic".to_owned()
  }
}

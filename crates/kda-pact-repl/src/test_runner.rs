//! Runs script files as tests: each in its own session, several at once,
//! building the [`report`](crate::report) model as the script runs.
//!
//! A file passes when it runs without an uncaught error and every result it
//! recorded passed, which is the reference's own criterion for its test
//! suite (`pact-tests/Pact/Core/Test/ReplTests.hs`).
//!
//! The suites and tests are those [`list_tests`] finds, so a test is known
//! before it runs and one an error kept from running is reported skipped.
//! A result recorded outside them (by a loaded script, say) becomes a test
//! of its own in the suite of the form that ran it.

use std::cell::RefCell;
use std::num::NonZeroUsize;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kda_pact_ir::Span;

use crate::coverage::LcovReport;
use crate::host::{ReplConfig, SessionEvent};
use crate::output::Discard;
use crate::repl::{FormGas, Repl, ReplError, TestResult};
use crate::report::{
  Detail, Event, Failure, FileResult, RunResult, Status, Suite, SuiteInfo, SuiteKind, TestCase, TestInfo,
};
use crate::select::{TestUnit, UnitKind, list_tests_with};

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

/// A file's outcome in the shape callers that predate the
/// [`report`](crate::report) model read.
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
  pub fn of(r: &FileResult) -> Self {
    let status = match (&r.error, r.panicked) {
      (Some(e), true) => FileStatus::Panicked(e.message.clone()),
      (Some(e), false) => FileStatus::Error(e.message.clone()),
      (None, _) if r.status == Status::Failed => FileStatus::Failed,
      (None, _) => FileStatus::Passed,
    };
    Self {
      path: r.path.clone(),
      status,
      results: r.results.clone(),
      error_span: r.error.as_ref().and_then(|e| e.location.clone()),
      coverage: r.coverage.clone(),
      gas: r.gas.clone(),
      elapsed: r.duration,
    }
  }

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

/// Which tests of a script to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
  All,
  /// These units of the script, with every form before the last of them
  /// run as setup; a transaction brings every test in it.
  Units(Vec<TestUnit>),
}

/// A monotonic clock: the time since some fixed instant.
pub type Clock = Rc<dyn Fn() -> Duration>;

/// The clock of the host system. A browser has none `Instant` can read,
/// so the playground passes its own; on wasm32 we fall back to zero.
#[must_use]
pub fn system_clock() -> Clock {
  #[cfg(target_arch = "wasm32")]
  {
    Rc::new(|| Duration::ZERO)
  }
  #[cfg(not(target_arch = "wasm32"))]
  {
    let start = Instant::now();
    Rc::new(move || start.elapsed())
  }
}

/// Who watches a script run.
pub struct Observer {
  pub clock: Clock,
  pub on_event: Box<dyn FnMut(&Event<'_>)>,
  /// Once set, the script stops before its next top-level form.
  pub stop: Arc<AtomicBool>,
  /// Set `stop` at the first test that does not pass.
  pub fail_fast: bool,
}

impl Observer {
  /// Sees nothing and never stops.
  #[must_use]
  pub fn quiet(clock: Clock) -> Self {
    Self {
      clock,
      on_event: Box::new(|_| {}),
      stop: Arc::default(),
      fail_fast: false,
    }
  }
}

fn within(inner: &Span, outer: &Span) -> bool {
  let at = |p: kda_pact_ir::LineCol| (p.line, p.col);
  inner.source == outer.source && at(outer.start) <= at(inner.start) && at(inner.end) <= at(outer.end)
}

struct TestSlot {
  case: TestCase,
  /// Found by [`list_tests`], not by running.
  planned: bool,
  started: bool,
  done: bool,
}

struct SuiteSlot {
  info: SuiteInfo,
  /// Every test of a transaction is selected, or every test is.
  complete: bool,
  milligas: u64,
  error: Option<Failure>,
  tests: Vec<TestSlot>,
  started_at: Option<Duration>,
  done: Option<Suite>,
}

impl SuiteSlot {
  fn new(info: SuiteInfo, complete: bool) -> Self {
    Self {
      info,
      complete,
      milligas: 0,
      error: None,
      tests: Vec::new(),
      started_at: None,
      done: None,
    }
  }
}

fn planned(unit: &TestUnit, tx: Option<&TestUnit>) -> TestSlot {
  let prefix = tx.and_then(|t| t.path.as_ref()).map(|p| format!("{p} -> "));
  let name = unit.path.as_deref().map(|p| {
    prefix
      .as_deref()
      .and_then(|x| p.strip_prefix(x))
      .unwrap_or(p)
      .to_owned()
  });
  TestSlot {
    case: TestCase {
      info: TestInfo {
        name,
        path: unit.path.clone(),
        kind: unit.kind,
        span: unit.span.clone(),
      },
      status: Status::Skipped,
      duration: Duration::ZERO,
      milligas: None,
      failure: None,
      results: Vec::new(),
    },
    planned: true,
    started: false,
    done: false,
  }
}

/// The suites of a script: each transaction, and each run of tests
/// outside one; with `chosen`, only those holding a chosen unit.
fn plan(all: &[TestUnit], chosen: Option<&[TestUnit]>) -> Vec<SuiteSlot> {
  let mut suites: Vec<SuiteSlot> = Vec::new();
  let mut tx: Option<(&TestUnit, Option<usize>)> = None;
  let mut script: Option<usize> = None;
  for u in all {
    if u.kind == UnitKind::Transaction {
      script = None;
      let picked = chosen.is_none_or(|c| c.iter().any(|t| t == u || u.contains(&t.span)));
      let slot = picked.then(|| {
        suites.push(SuiteSlot::new(
          SuiteInfo {
            name: u.path.clone(),
            kind: SuiteKind::Transaction,
            span: u.span.clone(),
          },
          chosen.is_none_or(|c| c.contains(u)),
        ));
        suites.len() - 1
      });
      tx = Some((u, slot));
      continue;
    }
    let in_tx = tx.filter(|(t, _)| t.contains(&u.span));
    let wanted = chosen.is_none_or(|c| c.contains(u) || in_tx.is_some_and(|(t, _)| c.contains(t)));
    if !wanted {
      continue;
    }
    if let Some((t, slot)) = in_tx {
      if let Some(i) = slot {
        suites[i].tests.push(planned(u, Some(t)));
      }
      continue;
    }
    tx = None;
    let i = if let Some(i) = script {
      suites[i].info.span.end = u.span.end;
      i
    } else {
      suites.push(SuiteSlot::new(
        SuiteInfo {
          name: None,
          kind: SuiteKind::Script,
          span: u.span.clone(),
        },
        chosen.is_none(),
      ));
      suites.len() - 1
    };
    script = Some(i);
    suites[i].tests.push(planned(u, None));
  }
  suites
}

struct Form {
  span: Span,
  at: Duration,
  suite: Option<usize>,
  test: Option<usize>,
}

/// Turns what a session reports into the model, announcing each step.
struct Engine {
  file: String,
  whole: bool,
  metered: bool,
  observer: Observer,
  suites: Vec<SuiteSlot>,
  form: Option<Form>,
  /// The form that raised the uncaught error.
  failed_form: Option<Form>,
  open: Option<usize>,
  last: Duration,
  results: Vec<TestResult>,
}

impl Engine {
  fn now(&self) -> Duration {
    (self.observer.clock)()
  }

  fn emit(&mut self, e: &Event<'_>) {
    (self.observer.on_event)(e);
  }

  fn on(&mut self, e: &SessionEvent<'_>) -> bool {
    match e {
      SessionEvent::FormStarted(span) => self.form_started(span),
      SessionEvent::Recorded(r) => {
        self.recorded(r);
        true
      },
      SessionEvent::FormFinished { milligas, failed } => {
        self.form_finished(*milligas, *failed);
        true
      },
    }
  }

  fn start_suite(&mut self, i: usize, now: Duration) {
    if self.suites[i].started_at.is_none() {
      self.suites[i].started_at = Some(now);
      let info = self.suites[i].info.clone();
      let file = self.file.clone();
      self.emit(&Event::SuiteStarted {
        file: &file,
        suite: &info,
      });
    }
  }

  fn form_started(&mut self, span: &Span) -> bool {
    if self.observer.stop.load(Ordering::Relaxed) {
      return false;
    }
    let now = self.now();
    let suite = self
      .suites
      .iter()
      .position(|s| s.done.is_none() && within(span, &s.info.span));
    if self.open.is_some() && self.open != suite {
      self.finish_open(now);
    }
    let mut test = None;
    if let Some(i) = suite {
      self.start_suite(i, now);
      self.open = Some(i);
      test = self.suites[i]
        .tests
        .iter()
        .position(|t| within(&t.case.info.span, span));
      if let Some(t) = test
        && !self.suites[i].tests[t].started
      {
        self.suites[i].tests[t].started = true;
        let info = self.suites[i].tests[t].case.info.clone();
        let file = self.file.clone();
        self.emit(&Event::TestStarted {
          file: &file,
          test: &info,
        });
      }
    }
    self.form = Some(Form {
      span: span.clone(),
      at: now,
      suite,
      test,
    });
    self.last = now;
    true
  }

  /// The test whose span holds `at`, the innermost when several do.
  fn test_at(&self, at: &Span) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for (si, s) in self.suites.iter().enumerate() {
      for (ti, t) in s.tests.iter().enumerate() {
        if !t.planned || !within(at, &t.case.info.span) {
          continue;
        }
        let narrower = best.is_none_or(|(bs, bt)| within(&t.case.info.span, &self.suites[bs].tests[bt].case.info.span));
        if narrower {
          best = Some((si, ti));
        }
      }
    }
    best
  }

  fn recorded(&mut self, r: &TestResult) {
    let now = self.now();
    if let Some((si, ti)) = self.test_at(&r.location) {
      self.suites[si].tests[ti].case.results.push(r.clone());
      self.results.push(r.clone());
      self.last = now;
      return;
    }
    let Some(form) = &self.form else { return };
    let in_selection = match (form.suite, form.test) {
      (Some(s), _) if self.suites[s].complete => true,
      (Some(_), Some(_)) => true,
      _ => self.whole,
    };
    if !in_selection {
      return;
    }
    let si = if let Some(s) = form.suite {
      s
    } else {
      self.suites.push(SuiteSlot::new(
        SuiteInfo {
          name: None,
          kind: SuiteKind::Script,
          span: form.span.clone(),
        },
        true,
      ));
      let i = self.suites.len() - 1;
      self.start_suite(i, form.at);
      self.open = Some(i);
      if let Some(f) = self.form.as_mut() {
        f.suite = Some(i);
      }
      i
    };
    self.results.push(r.clone());
    let failure = Failure::of_result(r);
    let case = TestCase {
      info: TestInfo {
        name: Some(r.name.to_string()),
        path: None,
        kind: UnitKind::of_native(r.native).unwrap_or(UnitKind::Expect),
        span: r.location.clone(),
      },
      status: if failure.is_some() {
        Status::Failed
      } else {
        Status::Passed
      },
      duration: now.saturating_sub(self.last),
      milligas: None,
      failure,
      results: vec![r.clone()],
    };
    self.last = now;
    let file = self.file.clone();
    self.emit(&Event::TestStarted {
      file: &file,
      test: &case.info,
    });
    self.emit(&Event::TestFinished {
      file: &file,
      test: &case,
    });
    self.note(case.status);
    self.suites[si].tests.push(TestSlot {
      case,
      planned: false,
      started: true,
      done: true,
    });
  }

  fn note(&self, status: Status) {
    if self.observer.fail_fast && matches!(status, Status::Failed | Status::Error) {
      self.observer.stop.store(true, Ordering::Relaxed);
    }
  }

  fn form_finished(&mut self, milligas: u64, failed: bool) {
    let now = self.now();
    let Some(form) = self.form.take() else { return };
    if let Some(s) = form.suite {
      self.suites[s].milligas += milligas;
      if let Some(t) = form.test {
        let slot = &mut self.suites[s].tests[t];
        slot.case.duration += now.saturating_sub(form.at);
        if self.metered {
          slot.case.milligas = Some(slot.case.milligas.unwrap_or(0) + milligas);
        }
        if !failed {
          self.finish_test(s, t, None);
        }
      }
    }
    self.last = now;
    if failed {
      self.failed_form = Some(form);
    }
  }

  fn finish_test(&mut self, s: usize, t: usize, error: Option<Failure>) {
    let slot = &mut self.suites[s].tests[t];
    if slot.done {
      return;
    }
    slot.done = true;
    let case = &mut slot.case;
    if let Some(e) = error {
      case.status = Status::Error;
      case.failure = Some(e);
    } else if let Some(f) = case.results.iter().find_map(Failure::of_result) {
      case.status = Status::Failed;
      case.failure = Some(f);
    } else {
      case.status = Status::Passed;
    }
    let case = case.clone();
    let file = self.file.clone();
    self.emit(&Event::TestFinished {
      file: &file,
      test: &case,
    });
    self.note(case.status);
  }

  fn finish_open(&mut self, now: Duration) {
    if let Some(i) = self.open.take() {
      self.finish_suite(i, now);
    }
  }

  fn finish_suite(&mut self, i: usize, now: Duration) {
    if self.suites[i].done.is_some() {
      return;
    }
    let file = self.file.clone();
    let tests: Vec<TestCase> = self.suites[i]
      .tests
      .iter_mut()
      .map(|t| {
        if !t.done {
          t.done = true;
          (self.observer.on_event)(&Event::TestFinished {
            file: &file,
            test: &t.case,
          });
        }
        t.case.clone()
      })
      .collect();
    let slot = &self.suites[i];
    let started = slot.started_at.is_some();
    let status = if slot.error.is_some() || tests.iter().any(|t| t.status == Status::Error) {
      Status::Error
    } else if tests.iter().any(|t| t.status == Status::Failed) {
      Status::Failed
    } else if !started || (!tests.is_empty() && tests.iter().all(|t| t.status == Status::Skipped)) {
      Status::Skipped
    } else {
      Status::Passed
    };
    let suite = Suite {
      info: slot.info.clone(),
      status,
      duration: slot.started_at.map_or(Duration::ZERO, |s| now.saturating_sub(s)),
      milligas: self.metered.then_some(slot.milligas),
      error: slot.error.clone(),
      tests,
    };
    self.emit(&Event::SuiteFinished {
      file: &file,
      suite: &suite,
    });
    self.suites[i].done = Some(suite);
  }

  /// Settles the run: the uncaught error goes to the test or suite of the
  /// form that raised it, and whatever did not run is skipped.
  fn finish(&mut self, error: Option<&Failure>) -> Vec<Suite> {
    let now = self.now();
    if let Some(err) = error {
      let form = self.failed_form.take().or_else(|| self.form.take());
      if let Some(Form {
        suite: Some(s), test, ..
      }) = form
      {
        match test {
          Some(t) if !self.suites[s].tests[t].done => self.finish_test(s, t, Some(err.clone())),
          _ => self.suites[s].error = Some(err.clone()),
        }
      }
    }
    self.finish_open(now);
    for i in 0..self.suites.len() {
      if self.suites[i].done.is_none() {
        let info = self.suites[i].info.clone();
        let file = self.file.clone();
        self.emit(&Event::SuiteStarted {
          file: &file,
          suite: &info,
        });
        self.finish_suite(i, now);
      }
    }
    let mut suites: Vec<Suite> = self.suites.drain(..).filter_map(|s| s.done).collect();
    suites.sort_by_key(|s| (s.info.span.start.line, s.info.span.start.col));
    suites
  }
}

fn failure_of(e: &ReplError) -> Failure {
  match e {
    ReplError::Pact { error, .. } => Failure {
      message: e.to_string(),
      location: Some(error.repl_span().clone()),
      detail: Detail::caught(error),
    },
    ReplError::Io { .. } | ReplError::Abort(_) => Failure {
      message: e.to_string(),
      location: None,
      detail: Detail::default(),
    },
  }
}

/// Runs the tests `selection` names of the script at `path` in a fresh
/// session, discarding its output, and reports each step to `observer`.
#[must_use]
pub fn run_script(path: &Path, config: ReplConfig, selection: &Selection, observer: Observer) -> FileResult {
  let name = path.to_string_lossy().into_owned();
  let all = config
    .files
    .read(&name)
    .map(|text| list_tests_with(&name, &text, config.parse_options))
    .unwrap_or_default();
  let (chosen, until) = match selection {
    Selection::All => (None, None),
    Selection::Units(units) => (
      Some(units.as_slice()),
      Some(units.iter().map(|u| u.bytes.end).max().unwrap_or(0)),
    ),
  };
  let suites = plan(&all, chosen);
  let start = (observer.clock)();
  let engine = Rc::new(RefCell::new(Engine {
    file: name.clone(),
    whole: chosen.is_none(),
    metered: config.gas_limit.is_some(),
    observer,
    suites,
    form: None,
    failed_form: None,
    open: None,
    last: start,
    results: Vec::new(),
  }));
  engine.borrow_mut().emit(&Event::FileStarted { file: &name });
  let run = catch_unwind(AssertUnwindSafe(|| {
    let mut repl = Repl::new(config, Discard);
    let listener = engine.clone();
    repl.set_listener(Some(Box::new(move |e| listener.borrow_mut().on(e))));
    let result = match until {
      None => repl.run_file(&name),
      Some(until) => repl.run_file_until(&name, until),
    };
    repl.set_listener(None);
    let coverage = match &result {
      Ok(()) | Err(ReplError::Pact { .. }) => repl.coverage(),
      Err(ReplError::Io { .. } | ReplError::Abort(_)) => None,
    };
    (
      result.as_ref().err().map(failure_of),
      coverage,
      repl.gas(),
      repl.loaded_files(),
    )
  }));
  let (error, panicked, coverage, gas, loaded) = match run {
    Ok((error, coverage, gas, loaded)) => (error, false, coverage, gas, loaded),
    Err(panic) => (
      Some(Failure {
        message: panic_text(panic.as_ref()),
        location: None,
        detail: Detail::default(),
      }),
      true,
      None,
      Vec::new(),
      Vec::new(),
    ),
  };
  let mut engine = engine.borrow_mut();
  let suites = engine.finish(error.as_ref());
  let status = if error.is_some() {
    Status::Error
  } else if suites.iter().any(|s| s.status == Status::Failed) {
    Status::Failed
  } else {
    Status::Passed
  };
  let result = FileResult {
    path: path.to_owned(),
    status,
    duration: engine.now().saturating_sub(start),
    suites,
    error,
    panicked,
    results: std::mem::take(&mut engine.results),
    coverage,
    gas,
    loaded,
  };
  engine.emit(&Event::FileFinished { file: &result });
  result
}

/// Runs one script in a fresh session, discarding its output.
#[must_use]
pub fn run_file(path: &Path, config: ReplConfig) -> FileReport {
  FileReport::of(&run_script(
    path,
    config,
    &Selection::All,
    Observer::quiet(system_clock()),
  ))
}

#[derive(Clone, Copy, Debug)]
pub struct RunOptions {
  pub jobs: NonZeroUsize,
  /// Stop every script at the first test that does not pass, and start
  /// no more.
  pub fail_fast: bool,
}

/// Runs each script on up to `options.jobs` threads, and returns their
/// results in the order of `scripts`. `on_event` sees every step as it
/// happens.
pub fn run_files(
  scripts: &[(PathBuf, Selection)],
  config: &ReplConfig,
  options: RunOptions,
  on_event: &Arc<dyn Fn(&Event<'_>) + Send + Sync>,
) -> RunResult {
  let started = Instant::now();
  let next = AtomicUsize::new(0);
  let stop = Arc::new(AtomicBool::new(false));
  let slots: Mutex<Vec<Option<FileResult>>> = Mutex::new(vec![None; scripts.len()]);
  let workers = options.jobs.get().min(scripts.len().max(1));
  std::thread::scope(|scope| {
    for _ in 0..workers {
      scope.spawn(|| {
        loop {
          let i = next.fetch_add(1, Ordering::Relaxed);
          let Some((path, selection)) = scripts.get(i) else { break };
          if stop.load(Ordering::Relaxed) {
            continue;
          }
          let sink = on_event.clone();
          let observer = Observer {
            clock: system_clock(),
            on_event: Box::new(move |e| sink(e)),
            stop: stop.clone(),
            fail_fast: options.fail_fast,
          };
          let result = run_script(path, config.clone(), selection, observer);
          if options.fail_fast && result.status != Status::Passed {
            stop.store(true, Ordering::Relaxed);
          }
          if let Ok(mut slots) = slots.lock() {
            slots[i] = Some(result);
          }
        }
      });
    }
  });
  let slots = slots.into_inner().unwrap_or_default();
  let not_run = scripts
    .iter()
    .zip(&slots)
    .filter(|(_, r)| r.is_none())
    .map(|((p, _), _)| p.clone())
    .collect();
  RunResult {
    files: slots.into_iter().flatten().collect(),
    duration: started.elapsed(),
    not_run,
  }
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

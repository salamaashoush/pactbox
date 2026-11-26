//! The structured result of running scripts as tests, which every
//! reporter reads: a run holds files, a file holds suites (a transaction,
//! or consecutive expectations outside one), a suite holds tests (one per
//! expectation). [`Event`]s announce each as it starts and finishes.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Duration;

use kda_pact_ir::Span;
use kda_pact_value::PactValue;
use kda_pact_vm::PactError;
use serde_json::{Value, json};

use crate::coverage::LcovReport;
use crate::repl::{FormGas, TestOutcome, TestResult};
use crate::select::UnitKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
  Passed,
  /// Not run: an error, a fail-fast stop or the end of a selection came
  /// first.
  Skipped,
  Failed,
  /// An uncaught error stopped the script here.
  Error,
}

impl Status {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Passed => "passed",
      Self::Skipped => "skipped",
      Self::Failed => "failed",
      Self::Error => "error",
    }
  }
}

/// One place where a value differs from the one expected: an object
/// field or list element missing on one side, or two leaves that are not
/// equal. `path` is in accessor form, `.field[2]`; empty for the values
/// themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
  pub path: String,
  pub expected: Option<String>,
  pub actual: Option<String>,
}

/// A stack frame of an error, innermost first, as the REPL renders it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
  pub text: String,
  pub span: Span,
}

/// What a failed expectation compared or caught, beyond its failure text.
/// Values are rendered as the REPL renders them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detail {
  pub expected: Option<String>,
  pub actual: Option<String>,
  pub differences: Vec<Difference>,
  /// The message of an error the expectation caught or raised.
  pub error: Option<String>,
  pub frames: Vec<Frame>,
}

impl Detail {
  #[must_use]
  pub fn compared(expected: &PactValue, actual: &PactValue) -> Self {
    Self {
      expected: Some(expected.to_string()),
      actual: Some(actual.to_string()),
      differences: differences(expected, actual),
      ..Self::default()
    }
  }

  #[must_use]
  pub fn caught(e: &PactError) -> Self {
    Self {
      error: Some(crate::render::message(e)),
      frames: frames(e),
      ..Self::default()
    }
  }
}

pub(crate) fn frames(e: &PactError) -> Vec<Frame> {
  e.stack
    .iter()
    .rev()
    .map(|f| Frame {
      text: crate::render::frame(f),
      span: f.span.clone(),
    })
    .collect()
}

/// Enough differences to locate a mismatch without flooding a report.
const MAX_DIFFERENCES: usize = 20;

/// Where `actual` differs from `expected`: objects field by field and
/// lists element by element, down to the first unequal leaves.
#[must_use]
pub fn differences(expected: &PactValue, actual: &PactValue) -> Vec<Difference> {
  let mut out = Vec::new();
  diff(&mut String::new(), Some(expected), Some(actual), &mut out);
  out
}

fn diff(path: &mut String, expected: Option<&PactValue>, actual: Option<&PactValue>, out: &mut Vec<Difference>) {
  if out.len() >= MAX_DIFFERENCES {
    return;
  }
  let len = path.len();
  match (expected, actual) {
    (Some(PactValue::Object(e)), Some(PactValue::Object(a))) => {
      let mut fields: Vec<&str> = e.iter().chain(a.iter()).map(|(f, _)| &*f.0).collect();
      fields.sort_unstable();
      fields.dedup();
      for f in fields {
        push_field(path, f);
        diff(path, e.get(f), a.get(f), out);
        path.truncate(len);
      }
    },
    (Some(PactValue::List(e)), Some(PactValue::List(a))) => {
      for i in 0..e.len().max(a.len()) {
        let _ = write!(path, "[{i}]");
        diff(path, e.get(i), a.get(i), out);
        path.truncate(len);
      }
    },
    (Some(e), Some(a)) if e.pact_eq(a) => {},
    _ => out.push(Difference {
      path: path.clone(),
      expected: expected.map(ToString::to_string),
      actual: actual.map(ToString::to_string),
    }),
  }
}

fn push_field(path: &mut String, field: &str) {
  let plain = !field.is_empty()
    && field.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    && !field.starts_with(|c: char| c.is_ascii_digit());
  if plain {
    let _ = write!(path, ".{field}");
  } else {
    let _ = write!(path, "[{field:?}]");
  }
}

/// Why a test, suite or file did not pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
  /// An expectation's failure text, as the native returns it, or an
  /// uncaught error's located block, as the REPL prints it.
  pub message: String,
  pub location: Option<Span>,
  pub detail: Detail,
}

impl Failure {
  pub(crate) fn of_result(r: &TestResult) -> Option<Self> {
    match &r.outcome {
      TestOutcome::Passed => None,
      TestOutcome::Failed(message) => Some(Self {
        message: message.clone(),
        location: Some(r.location.clone()),
        detail: r.detail.clone().unwrap_or_default(),
      }),
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuiteKind {
  /// From `begin-tx` to the `commit-tx` or `rollback-tx` that ends it.
  Transaction,
  /// Expectations outside any transaction, with nothing but other forms
  /// between them.
  Script,
}

impl SuiteKind {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Transaction => "transaction",
      Self::Script => "script",
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuiteInfo {
  /// A transaction's name; `None` for an unnamed one or a script suite.
  pub name: Option<String>,
  pub kind: SuiteKind,
  pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestInfo {
  /// The label, when it is a string literal or the result recorded one.
  pub name: Option<String>,
  /// The name `--name` selects it by; `None` for a test only a line
  /// selects or one found running (in a loaded file, say).
  pub path: Option<String>,
  pub kind: UnitKind,
  pub span: Span,
}

#[derive(Clone, Debug)]
pub struct TestCase {
  pub info: TestInfo,
  pub status: Status,
  pub duration: Duration,
  /// `None` unless the session meters gas.
  pub milligas: Option<u64>,
  pub failure: Option<Failure>,
  /// What the test recorded, in order; a test that loops records several.
  pub results: Vec<TestResult>,
}

#[derive(Clone, Debug)]
pub struct Suite {
  pub info: SuiteInfo,
  pub status: Status,
  pub duration: Duration,
  pub milligas: Option<u64>,
  /// An uncaught error in a form of the suite that is no test.
  pub error: Option<Failure>,
  pub tests: Vec<TestCase>,
}

#[derive(Clone, Debug)]
pub struct FileResult {
  pub path: PathBuf,
  pub status: Status,
  pub duration: Duration,
  pub suites: Vec<Suite>,
  /// The uncaught error that stopped the script, a file it could not
  /// read, or a panic of the evaluator.
  pub error: Option<Failure>,
  /// The evaluator panicked: a bug here, not in the script.
  pub panicked: bool,
  /// Every result the reported tests recorded, in execution order.
  pub results: Vec<TestResult>,
  /// When the session counted coverage and the script did not abort.
  pub coverage: Option<LcovReport>,
  /// The gas each top-level form used.
  pub gas: Vec<FormGas>,
  /// Every file the script loaded, itself included.
  pub loaded: Vec<String>,
}

impl FileResult {
  pub fn tests(&self) -> impl Iterator<Item = &TestCase> {
    self.suites.iter().flat_map(|s| s.tests.iter())
  }

  #[must_use]
  pub fn counts(&self) -> Counts {
    let mut c = Counts::default();
    for t in self.tests() {
      c.add(t.status);
    }
    c
  }
}

/// Tests by status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
  pub passed: usize,
  pub failed: usize,
  pub errors: usize,
  pub skipped: usize,
}

impl Counts {
  fn add(&mut self, s: Status) {
    match s {
      Status::Passed => self.passed += 1,
      Status::Failed => self.failed += 1,
      Status::Error => self.errors += 1,
      Status::Skipped => self.skipped += 1,
    }
  }

  #[must_use]
  pub fn total(&self) -> usize {
    self.passed + self.failed + self.errors + self.skipped
  }

  fn merge(&mut self, o: Self) {
    self.passed += o.passed;
    self.failed += o.failed;
    self.errors += o.errors;
    self.skipped += o.skipped;
  }
}

#[derive(Clone, Debug, Default)]
pub struct RunResult {
  pub files: Vec<FileResult>,
  pub duration: Duration,
  /// Files a fail-fast stop kept from starting.
  pub not_run: Vec<PathBuf>,
}

impl RunResult {
  #[must_use]
  pub fn counts(&self) -> Counts {
    let mut c = Counts::default();
    for f in &self.files {
      c.merge(f.counts());
    }
    c
  }

  #[must_use]
  pub fn passed(&self) -> bool {
    self.not_run.is_empty() && self.files.iter().all(|f| f.status == Status::Passed)
  }
}

/// A step of a run, as it happens. Files run in parallel, so events of
/// different files interleave; those of one file arrive in order.
#[derive(Clone, Copy, Debug)]
pub enum Event<'a> {
  FileStarted { file: &'a str },
  SuiteStarted { file: &'a str, suite: &'a SuiteInfo },
  TestStarted { file: &'a str, test: &'a TestInfo },
  TestFinished { file: &'a str, test: &'a TestCase },
  SuiteFinished { file: &'a str, suite: &'a Suite },
  FileFinished { file: &'a FileResult },
}

/// The JSON form of the model, which `pact test --format json|jsonl` and
/// the playground share. Lines are one-based and columns zero-based.
pub mod json {
  use super::{
    Counts, Difference, Event, Failure, FileResult, Frame, RunResult, Span, Suite, SuiteInfo, TestCase, TestInfo,
    Value, json,
  };

  #[must_use]
  pub fn span(s: &Span) -> Value {
    json!({
      "source": s.source.as_str(),
      "start": { "line": s.start.line + 1, "col": s.start.col },
      "end": { "line": s.end.line + 1, "col": s.end.col },
    })
  }

  fn micros(d: std::time::Duration) -> Value {
    json!(u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
  }

  fn difference(d: &Difference) -> Value {
    json!({ "path": d.path, "expected": d.expected, "actual": d.actual })
  }

  fn frame(f: &Frame) -> Value {
    json!({ "text": f.text, "span": span(&f.span) })
  }

  #[must_use]
  pub fn failure(f: &Failure) -> Value {
    json!({
      "message": f.message,
      "span": f.location.as_ref().map(span),
      "expected": f.detail.expected,
      "actual": f.detail.actual,
      "differences": f.detail.differences.iter().map(difference).collect::<Vec<_>>(),
      "error": f.detail.error,
      "frames": f.detail.frames.iter().map(frame).collect::<Vec<_>>(),
    })
  }

  #[must_use]
  pub fn test_info(t: &TestInfo) -> Value {
    json!({
      "name": t.name,
      "path": t.path,
      "kind": t.kind.as_str(),
      "line": t.span.start.line + 1,
      "end_line": t.span.end.line + 1,
      "span": span(&t.span),
    })
  }

  #[must_use]
  pub fn test(t: &TestCase) -> Value {
    let mut v = test_info(&t.info);
    v["status"] = json!(t.status.as_str());
    v["duration_us"] = micros(t.duration);
    v["milligas"] = json!(t.milligas);
    v["failure"] = t.failure.as_ref().map_or(Value::Null, failure);
    v
  }

  #[must_use]
  pub fn suite_info(s: &SuiteInfo) -> Value {
    json!({
      "name": s.name,
      "kind": s.kind.as_str(),
      "line": s.span.start.line + 1,
      "end_line": s.span.end.line + 1,
      "span": span(&s.span),
    })
  }

  #[must_use]
  pub fn suite(s: &Suite) -> Value {
    let mut v = suite_info(&s.info);
    v["status"] = json!(s.status.as_str());
    v["duration_us"] = micros(s.duration);
    v["milligas"] = json!(s.milligas);
    v["error"] = s.error.as_ref().map_or(Value::Null, failure);
    v["tests"] = s.tests.iter().map(test).collect();
    v
  }

  #[must_use]
  pub fn counts(c: &Counts) -> Value {
    json!({
      "total": c.total(),
      "passed": c.passed,
      "failed": c.failed,
      "errors": c.errors,
      "skipped": c.skipped,
    })
  }

  /// A file's result: its suites and tests, without coverage or gas.
  #[must_use]
  pub fn file(f: &FileResult) -> Value {
    json!({
      "path": f.path.to_string_lossy(),
      "status": f.status.as_str(),
      "duration_us": micros(f.duration),
      "error": f.error.as_ref().map(failure),
      "panicked": f.panicked,
      "tests": counts(&f.counts()),
      "suites": f.suites.iter().map(suite).collect::<Vec<_>>(),
    })
  }

  #[must_use]
  pub fn run(r: &RunResult) -> Value {
    json!({
      "files": r.files.iter().map(file).collect::<Vec<_>>(),
      "not_run": r.not_run.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
      "tests": counts(&r.counts()),
      "duration_us": micros(r.duration),
      "passed": r.passed(),
    })
  }

  /// One line of the event stream; `file-finished` carries the file's
  /// summary, its tests having been sent already.
  #[must_use]
  pub fn event(e: &Event<'_>) -> Value {
    match e {
      Event::FileStarted { file } => json!({ "event": "file-started", "file": file }),
      Event::SuiteStarted { file, suite } => {
        json!({ "event": "suite-started", "file": file, "suite": suite_info(suite) })
      },
      Event::TestStarted { file, test } => json!({ "event": "test-started", "file": file, "test": test_info(test) }),
      Event::TestFinished { file, test: t } => json!({ "event": "test-finished", "file": file, "test": test(t) }),
      Event::SuiteFinished { file, suite: s } => {
        let mut v = suite(s);
        if let Some(o) = v.as_object_mut() {
          o.remove("tests");
        }
        json!({ "event": "suite-finished", "file": file, "suite": v })
      },
      Event::FileFinished { file: f } => {
        let mut v = file(f);
        if let Some(o) = v.as_object_mut() {
          o.remove("suites");
        }
        json!({ "event": "file-finished", "file": f.path.to_string_lossy(), "result": v })
      },
    }
  }
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use kda_pact_num::Integer;
  use kda_pact_value::{Field, Object, PactValue};

  use super::{Difference, differences};

  fn int(i: i64) -> PactValue {
    PactValue::Integer(Integer::from(i))
  }

  fn obj(fields: &[(&str, PactValue)]) -> PactValue {
    PactValue::Object(Arc::new(Object::from_fields(
      fields.iter().map(|(k, v)| (Field((*k).into()), v.clone())),
    )))
  }

  fn list(items: &[PactValue]) -> PactValue {
    PactValue::List(items.to_vec().into())
  }

  fn d(path: &str, expected: Option<&str>, actual: Option<&str>) -> Difference {
    Difference {
      path: path.to_owned(),
      expected: expected.map(str::to_owned),
      actual: actual.map(str::to_owned),
    }
  }

  #[test]
  fn differences_name_the_paths_that_differ() {
    let expected = obj(&[("a", int(1)), ("b", list(&[int(1), int(2)])), ("gone", int(0))]);
    let actual = obj(&[
      ("a", int(1)),
      ("b", list(&[int(1), int(3), int(4)])),
      ("new key", int(5)),
    ]);
    assert_eq!(
      differences(&expected, &actual),
      [
        d(".b[1]", Some("2"), Some("3")),
        d(".b[2]", None, Some("4")),
        d(".gone", Some("0"), None),
        d("[\"new key\"]", None, Some("5")),
      ]
    );
    assert_eq!(differences(&int(1), &int(2)), [d("", Some("1"), Some("2"))]);
    assert_eq!(differences(&expected, &expected), []);
  }
}

//! The tests of a script, and running some of them.
//!
//! A script's units are its transactions (`(begin-tx "name")` through the
//! `commit-tx` or `rollback-tx` that ends it) and its top-level
//! assertions (`expect`, `expect-failure`, `expect-that`, `typecheck`,
//! `verify`).
//! A unit is named by a path: a transaction by its name, an assertion by
//! its label, or `tx -> label` inside a named transaction.
//!
//! Tests are stateful, so running a unit runs every form before it as
//! setup, then the unit, then stops: assertions outside the selection
//! still evaluate, but only the selected units' results are reported.

use std::fmt;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::time::Instant;

use kda_pact_ir::{LineCol, Span};
use kda_pact_syntax::ast::{App, Expr, Item, NameParts, SourceFile, SyntaxToken};
use kda_pact_syntax::{Entry, parse};

use crate::host::ReplConfig;
use crate::output::Discard;
use crate::repl::{FormGas, Repl, ReplError, TestResult};
use crate::source::Source;
use crate::test_runner::{FileReport, FileStatus, panic_text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitKind {
  Transaction,
  Expect,
  ExpectFailure,
  ExpectThat,
  Typecheck,
  Verify,
}

impl UnitKind {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Transaction => "transaction",
      Self::Expect => "expect",
      Self::ExpectFailure => "expect-failure",
      Self::ExpectThat => "expect-that",
      Self::Typecheck => "typecheck",
      Self::Verify => "verify",
    }
  }

  fn of_native(name: &str) -> Option<Self> {
    Some(match name {
      "expect" => Self::Expect,
      "expect-failure" => Self::ExpectFailure,
      "expect-that" => Self::ExpectThat,
      "typecheck" => Self::Typecheck,
      "verify" => Self::Verify,
      _ => return None,
    })
  }
}

/// A transaction or an assertion of a script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestUnit {
  /// `name`, `label`, or `tx -> label`; `None` for an unnamed transaction
  /// or an assertion whose label is not a string literal, which only a
  /// line selects.
  pub path: Option<String>,
  pub kind: UnitKind,
  /// From the first form to the end of the last.
  pub span: Span,
  pub bytes: Range<u32>,
}

impl TestUnit {
  /// Whether the one-based `line` is within the unit.
  #[must_use]
  pub fn covers_line(&self, line: u32) -> bool {
    self.span.start.line < line && line <= self.span.end.line + 1
  }

  fn contains(&self, span: &Span) -> bool {
    let at = |p: LineCol| (p.line, p.col);
    span.source == self.span.source && at(self.span.start) <= at(span.start) && at(span.end) <= at(self.span.end)
  }
}

impl fmt::Display for TestUnit {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let name = self.path.as_deref().unwrap_or("(unnamed)");
    write!(
      f,
      "{}:{} {} {name}",
      self.span.source,
      self.span.start.line + 1,
      self.kind.as_str()
    )
  }
}

fn head(app: App<'_>) -> Option<SyntaxToken<'_>> {
  match app.head()? {
    Expr::Var(v) => match v.parts()? {
      NameParts::Bare(t) => Some(t),
      _ => None,
    },
    _ => None,
  }
}

fn label(app: App<'_>) -> Option<String> {
  match app.args().next()? {
    Expr::String(s) => s.token()?.string_value(),
    _ => None,
  }
}

/// Every unit of the script `name` with text `text`, in source order, a
/// transaction before the assertions in it.
#[must_use]
pub fn list_tests(name: &str, text: &str) -> Vec<TestUnit> {
  let src = Source::new(name, text);
  let parsed = parse(&src.text, Entry::Repl);
  let span = |r: &Range<u32>| src.source_text().span(r.start, r.end);
  let mut out: Vec<TestUnit> = Vec::new();
  // The open transaction: its index in `out` and its name.
  let mut open: Option<(usize, Option<String>)> = None;
  let mut last_end = 0;
  for item in SourceFile::new(&src.text, &parsed).items() {
    let Item::Expr(Expr::App(app)) = item else {
      last_end = match item {
        Item::Expr(e) => e.syntax().byte_range().end,
        _ => last_end,
      };
      continue;
    };
    let bytes = app.0.byte_range();
    let Some(h) = head(app) else {
      last_end = bytes.end;
      continue;
    };
    let close = |out: &mut Vec<TestUnit>, open: &mut Option<(usize, Option<String>)>, end: u32| {
      if let Some((i, _)) = open.take() {
        out[i].bytes.end = end;
        out[i].span = span(&out[i].bytes);
      }
    };
    match h.text() {
      "begin-tx" | "begin-named-tx" => {
        close(&mut out, &mut open, last_end);
        let name = label(app);
        open = Some((out.len(), name.clone()));
        out.push(TestUnit {
          path: name,
          kind: UnitKind::Transaction,
          span: span(&bytes),
          bytes: bytes.clone(),
        });
      },
      "commit-tx" | "rollback-tx" => close(&mut out, &mut open, bytes.end),
      native => {
        if let Some(kind) = UnitKind::of_native(native) {
          let path = label(app).map(|l| match &open {
            Some((_, Some(tx))) => format!("{tx} -> {l}"),
            _ => l,
          });
          out.push(TestUnit {
            path,
            kind,
            span: span(&bytes),
            bytes: bytes.clone(),
          });
        }
      },
    }
    last_end = bytes.end;
  }
  let end = last_end;
  if let Some((i, _)) = open {
    out[i].bytes.end = end;
    out[i].span = span(&out[i].bytes);
  }
  out
}

/// Which units to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestSelector {
  /// A unit's path, or the label of an assertion anywhere.
  Path(String),
  /// The innermost unit around a one-based line.
  Line(u32),
}

impl fmt::Display for TestSelector {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Path(p) => write!(f, "`{p}`"),
      Self::Line(l) => write!(f, "line {l}"),
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectError {
  NoMatch(TestSelector),
  /// The selector names several units; each is listed.
  Ambiguous(TestSelector, Vec<TestUnit>),
  /// The script could not be read.
  Io(String),
}

impl fmt::Display for SelectError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::NoMatch(s) => write!(f, "no test matches {s}"),
      Self::Ambiguous(s, units) => {
        write!(f, "{s} matches {} tests; select one by line:", units.len())?;
        for u in units {
          write!(f, "\n  {u}")?;
        }
        Ok(())
      },
      Self::Io(e) => f.write_str(e),
    }
  }
}

impl std::error::Error for SelectError {}

fn select_one(units: &[TestUnit], selector: &TestSelector) -> Result<usize, SelectError> {
  let found: Vec<usize> = match selector {
    TestSelector::Path(p) => {
      let exact: Vec<usize> = (0..units.len())
        .filter(|&i| units[i].path.as_deref() == Some(p))
        .collect();
      if exact.is_empty() {
        let suffix = format!(" -> {p}");
        (0..units.len())
          .filter(|&i| units[i].path.as_deref().is_some_and(|q| q.ends_with(&suffix)))
          .collect()
      } else {
        exact
      }
    },
    TestSelector::Line(l) => (0..units.len())
      .filter(|&i| units[i].covers_line(*l))
      .min_by_key(|&i| units[i].bytes.len())
      .into_iter()
      .collect(),
  };
  match found.as_slice() {
    [] => Err(SelectError::NoMatch(selector.clone())),
    [one] => Ok(*one),
    many => Err(SelectError::Ambiguous(
      selector.clone(),
      many.iter().map(|&i| units[i].clone()).collect(),
    )),
  }
}

/// The units `selectors` name, in source order, each once.
///
/// # Errors
///
/// A selector that names no unit, or several.
pub fn select(units: &[TestUnit], selectors: &[TestSelector]) -> Result<Vec<TestUnit>, SelectError> {
  let mut chosen = Vec::new();
  for s in selectors {
    let i = select_one(units, s)?;
    if !chosen.contains(&i) {
      chosen.push(i);
    }
  }
  chosen.sort_unstable();
  Ok(chosen.into_iter().map(|i| units[i].clone()).collect())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnitOutcome {
  Passed,
  /// The failure texts of its assertions.
  Failed(Vec<String>),
  /// An uncaught error stopped the script in the unit, or in the setup
  /// before it.
  Error(String),
}

#[derive(Clone, Debug)]
pub struct UnitReport {
  pub unit: TestUnit,
  pub outcome: UnitOutcome,
}

/// A run of selected units: the file's report, with only their results,
/// and each unit's outcome.
#[derive(Clone, Debug)]
pub struct SelectedReport {
  pub file: FileReport,
  pub units: Vec<UnitReport>,
}

impl SelectedReport {
  #[must_use]
  pub fn passed(&self) -> bool {
    self.units.iter().all(|u| u.outcome == UnitOutcome::Passed)
  }
}

fn outcome(unit: &TestUnit, results: &[TestResult], error: Option<&(String, Option<Span>)>) -> UnitOutcome {
  if let Some((message, at)) = error {
    let before_end = at.as_ref().is_none_or(|s| {
      s.source != unit.span.source || (s.start.line, s.start.col) <= (unit.span.end.line, unit.span.end.col)
    });
    if before_end {
      return UnitOutcome::Error(message.clone());
    }
  }
  let failures: Vec<String> = results
    .iter()
    .filter(|r| unit.contains(&r.location) && !r.passed())
    .map(ToString::to_string)
    .collect();
  if failures.is_empty() {
    UnitOutcome::Passed
  } else {
    UnitOutcome::Failed(failures)
  }
}

/// The gas each unit used: that of the top-level forms within it.
#[must_use]
pub fn unit_gas(units: &[TestUnit], gas: &[FormGas]) -> Vec<u64> {
  units
    .iter()
    .map(|u| gas.iter().filter(|g| u.contains(&g.span)).map(|g| g.milligas).sum())
    .collect()
}

/// Runs the units of the script at `path` that `selectors` name: every
/// form before the last of them as setup, then the units, then stops.
///
/// # Errors
///
/// The script cannot be read, or a selector names no unit or several.
pub fn run_file_selected(
  path: &Path,
  selectors: &[TestSelector],
  config: ReplConfig,
) -> Result<SelectedReport, SelectError> {
  let name = path.to_string_lossy();
  let text = config
    .files
    .read(&name)
    .map_err(|e| SelectError::Io(format!("{name}: {e}")))?;
  let units = select(&list_tests(&name, &text), selectors)?;
  let until = units.iter().map(|u| u.bytes.end).max().unwrap_or(0);
  let start = Instant::now();
  let run = catch_unwind(AssertUnwindSafe(|| {
    let mut repl = Repl::new(config, Discard);
    let result = repl.run_file_until(&name, until);
    let coverage = match &result {
      Ok(()) | Err(ReplError::Pact { .. }) => repl.coverage(),
      Err(ReplError::Io { .. } | ReplError::Abort(_)) => None,
    };
    let error = match result {
      Ok(()) => None,
      Err(e) => {
        let span = match &e {
          ReplError::Pact { error, .. } => Some(error.repl_span().clone()),
          ReplError::Io { .. } | ReplError::Abort(_) => None,
        };
        Some((e.to_string(), span))
      },
    };
    (repl.results(), error, coverage, repl.gas())
  }));
  let (results, error, coverage, gas, panicked) = match run {
    Ok((results, error, coverage, gas)) => (results, error, coverage, gas, None),
    Err(panic) => (Vec::new(), None, None, Vec::new(), Some(panic_text(panic.as_ref()))),
  };
  let reports: Vec<UnitReport> = units
    .into_iter()
    .map(|unit| UnitReport {
      outcome: match &panicked {
        Some(p) => UnitOutcome::Error(p.clone()),
        None => outcome(&unit, &results, error.as_ref()),
      },
      unit,
    })
    .collect();
  let selected: Vec<TestResult> = results
    .into_iter()
    .filter(|r| reports.iter().any(|u| u.unit.contains(&r.location)))
    .collect();
  let status = match (&panicked, &error) {
    (Some(p), _) => FileStatus::Panicked(p.clone()),
    (None, Some((e, _))) => FileStatus::Error(e.clone()),
    (None, None) if selected.iter().all(TestResult::passed) => FileStatus::Passed,
    (None, None) => FileStatus::Failed,
  };
  Ok(SelectedReport {
    file: FileReport {
      path: path.to_owned(),
      status,
      results: selected,
      error_span: error.and_then(|(_, s)| s),
      coverage,
      gas,
      elapsed: start.elapsed(),
    },
    units: reports,
  })
}

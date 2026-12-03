//! The tests of a script, and running some of them.
//!
//! A script's units are its transactions (`(begin-tx "name")` through the
//! `commit-tx` or `rollback-tx` that ends it) and its top-level
//! assertions (`expect`, `expect-failure`, `expect-that`,
//! `expect-emitted`, `typecheck`, `verify`).
//! A unit is named by a path: a transaction by its name, an assertion by
//! its label, or `tx -> label` inside a named transaction.
//!
//! Tests are stateful, so running a unit runs every form before it as
//! setup, then the unit, then stops: assertions outside the selection
//! still evaluate, but only the selected units' results are reported.

use std::fmt;
use std::ops::Range;
use std::path::Path;

use kda_pact_ir::{LineCol, Span};
use kda_pact_syntax::ast::{App, Expr, Item, NameParts, SourceFile, SyntaxToken};
use kda_pact_syntax::{Entry, ParseOptions, parse_with};

use crate::host::ReplConfig;
use crate::report::{FileResult, Status, TestCase};
use crate::source::Source;
use crate::test_runner::{FileReport, Observer, Selection, run_script, system_clock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitKind {
  Transaction,
  Expect,
  ExpectFailure,
  ExpectThat,
  ExpectEmitted,
  ExpectPrivacyClean,
  ExpectTaintError,
  ExpectZkConstraints,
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
      Self::ExpectEmitted => "expect-emitted",
      Self::ExpectPrivacyClean => "expect-privacy-clean",
      Self::ExpectTaintError => "expect-taint-error",
      Self::ExpectZkConstraints => "expect-zk-constraints",
      Self::Typecheck => "typecheck",
      Self::Verify => "verify",
    }
  }

  /// The kind of a test the native `name` records or is.
  #[must_use]
  pub fn of_native(name: &str) -> Option<Self> {
    Some(match name {
      "expect" => Self::Expect,
      "expect-failure" => Self::ExpectFailure,
      "expect-that" => Self::ExpectThat,
      "expect-emitted" => Self::ExpectEmitted,
      "expect-privacy-clean" => Self::ExpectPrivacyClean,
      "expect-taint-error" => Self::ExpectTaintError,
      "expect-zk-constraints" => Self::ExpectZkConstraints,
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

  pub(crate) fn contains(&self, span: &Span) -> bool {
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
  list_tests_with(name, text, ParseOptions::default())
}

/// Every unit of the script `name` with text `text` parsed under explicit
/// [`ParseOptions`], in source order.
#[must_use]
pub fn list_tests_with(name: &str, text: &str, options: ParseOptions) -> Vec<TestUnit> {
  let src = Source::new(name, text);
  let parsed = parse_with(&src.text, Entry::Repl, options);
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

impl SelectedReport {
  /// The outcome of each of `units` in `r`, the run that selected them.
  #[must_use]
  pub fn of(r: &FileResult, units: Vec<TestUnit>) -> Self {
    let file_error = || r.error.as_ref().map(|e| e.message.clone());
    let failures = |tests: &[&TestCase]| -> Vec<String> {
      tests
        .iter()
        .flat_map(|t| t.results.iter().filter(|x| !x.passed()).map(ToString::to_string))
        .collect()
    };
    let reports = units
      .into_iter()
      .map(|unit| {
        let tests: Vec<&TestCase> = r
          .suites
          .iter()
          .flat_map(|s| &s.tests)
          .filter(|t| unit.contains(&t.info.span))
          .collect();
        let suite_error = r
          .suites
          .iter()
          .find(|s| s.info.span == unit.span && s.status == Status::Error);
        let stopped = tests
          .iter()
          .any(|t| matches!(t.status, Status::Error | Status::Skipped));
        let outcome = if suite_error.is_some() || stopped {
          UnitOutcome::Error(file_error().unwrap_or_else(|| "not run".to_owned()))
        } else {
          let failed = failures(&tests);
          if failed.is_empty() {
            UnitOutcome::Passed
          } else {
            UnitOutcome::Failed(failed)
          }
        };
        UnitReport { unit, outcome }
      })
      .collect();
    Self {
      file: FileReport::of(r),
      units: reports,
    }
  }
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
  let units = select(&list_tests_with(&name, &text, config.parse_options), selectors)?;
  let result = run_script(
    path,
    config,
    &Selection::Units(units.clone()),
    Observer::quiet(system_clock()),
  );
  Ok(SelectedReport::of(&result, units))
}

/// The units of `units` whose path holds `pattern`. A transaction that
/// matches brings every test in it.
#[must_use]
pub fn matching(units: &[TestUnit], pattern: &str) -> Vec<TestUnit> {
  units
    .iter()
    .filter(|u| u.path.as_deref().is_some_and(|p| p.contains(pattern)))
    .cloned()
    .collect()
}

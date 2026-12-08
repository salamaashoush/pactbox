//! The reports for people: a tree of every file, suite and test, a
//! character per test, or a line per file; then each failure in full, the
//! slowest tests and a summary.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::time::Duration;

use pactbox_ir::Span;
use pactbox_repl::report::{Counts, Event, Failure, FileResult, RunResult, Status, SuiteKind, TestCase};
use pactbox_vm::gas::to_gas;

use super::Reporter;
use crate::style::Style;

/// Prints the run as its events arrive.
pub(super) struct Live {
  reporter: Reporter,
  style: Style,
  gas: bool,
  dots: usize,
}

impl Live {
  pub(super) fn new(reporter: Reporter, style: Style, gas: bool) -> Self {
    Self {
      reporter,
      style,
      gas,
      dots: 0,
    }
  }

  pub(super) fn event(&mut self, e: &Event<'_>) {
    match (self.reporter, e) {
      (Reporter::Tree, Event::FileFinished { file }) => crate::out!("{}", tree(file, self.style, self.gas)),
      (Reporter::Summary, Event::FileFinished { file }) => crate::out!("{}", file_line(file, self.style)),
      (Reporter::Dot, Event::TestFinished { test, .. }) => {
        let s = self.style;
        let c = match test.status {
          Status::Passed => s.pass("."),
          Status::Failed => s.fail("F"),
          Status::Error => s.fail("E"),
          Status::Skipped => s.dim("s"),
        };
        self.dots += 1;
        let mut out = std::io::stdout().lock();
        let _ = write!(out, "{c}");
        if self.dots.is_multiple_of(80) {
          let _ = writeln!(out);
        }
        let _ = out.flush();
      },
      _ => {},
    }
  }

  pub(super) fn end(&mut self) {
    if self.reporter == Reporter::Dot && !self.dots.is_multiple_of(80) {
      crate::outln!();
    }
  }
}

fn tag(status: Status, style: Style) -> String {
  match status {
    Status::Passed => style.pass("PASS "),
    Status::Failed => style.fail("FAIL "),
    Status::Error => style.fail("ERROR"),
    Status::Skipped => style.dim("SKIP "),
  }
}

fn millis(d: Duration) -> u128 {
  d.as_millis()
}

/// The label of a test inside its suite.
fn label(t: &TestCase) -> String {
  t.info
    .name
    .clone()
    .unwrap_or_else(|| format!("(unnamed {})", t.info.kind.as_str()))
}

/// The name of a test across its file: its path, or its label.
pub(super) fn full_name(t: &TestCase) -> String {
  t.info.path.clone().unwrap_or_else(|| label(t))
}

fn counts_text(c: &Counts) -> String {
  let mut parts = vec![format!("{} passed", c.passed)];
  if c.failed > 0 {
    parts.push(format!("{} failed", c.failed));
  }
  if c.errors > 0 {
    parts.push(format!(
      "{} {}",
      c.errors,
      if c.errors == 1 { "error" } else { "errors" }
    ));
  }
  if c.skipped > 0 {
    parts.push(format!("{} skipped", c.skipped));
  }
  parts.join(", ")
}

fn file_tag(f: &FileResult, style: Style) -> String {
  if f.panicked {
    style.warn("PANIC")
  } else {
    tag(f.status, style)
  }
}

/// `PASS  path  6 passed (7 ms)`.
pub(super) fn file_line(f: &FileResult, style: Style) -> String {
  format!(
    "{} {}  {} {}\n",
    file_tag(f, style),
    f.path.display(),
    counts_text(&f.counts()),
    style.dim(&format!("({} ms)", millis(f.duration)))
  )
}

fn first_line(text: &str) -> &str {
  text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim_end()
}

/// Whether the file's uncaught error shows at a test or suite already.
fn error_placed(f: &FileResult) -> bool {
  f.suites
    .iter()
    .any(|s| s.error.is_some() || s.tests.iter().any(|t| t.status == Status::Error))
}

/// The file's line, then each suite and test under it.
pub(super) fn tree(f: &FileResult, style: Style, gas: bool) -> String {
  let mut out = file_line(f, style);
  let file = f.path.to_string_lossy();
  for s in &f.suites {
    let indent = match s.info.kind {
      SuiteKind::Transaction => {
        let name = s.info.name.as_deref().unwrap_or("(unnamed transaction)");
        let gas = match (gas, s.milligas) {
          (true, Some(m)) => format!(" gas {}", to_gas(m)),
          _ => String::new(),
        };
        let _ = writeln!(
          out,
          "  {name}{gas} {}",
          style.dim(&format!("(line {})", s.info.span.start.line + 1))
        );
        "    "
      },
      SuiteKind::Script => "  ",
    };
    if let Some(e) = &s.error {
      let _ = writeln!(out, "{indent}{} {}", tag(Status::Error, style), first_line(&e.message));
    }
    for t in &s.tests {
      let mut line = format!("{indent}{} {}", tag(t.status, style), label(t));
      if t.info.span.source.as_str() != file {
        let _ = write!(
          line,
          " {}",
          style.dim(&format!("({}:{})", t.info.span.source, t.info.span.start.line + 1))
        );
      }
      if gas && let Some(m) = t.milligas {
        let _ = write!(line, " gas {}", to_gas(m));
      }
      if millis(t.duration) > 0 {
        let _ = write!(line, " {}", style.dim(&format!("({} ms)", millis(t.duration))));
      }
      let _ = writeln!(out, "{line}");
    }
  }
  if let Some(e) = &f.error
    && !error_placed(f)
  {
    let _ = writeln!(out, "  {} {}", file_tag(f, style), first_line(&e.message));
  }
  if gas {
    let total: u64 = f.gas.iter().map(|g| g.milligas).sum();
    let _ = writeln!(out, "  gas {:>10}  total", to_gas(total));
  }
  out
}

fn indent(text: &str, by: &str) -> String {
  let mut out = String::new();
  for l in text.lines() {
    let _ = writeln!(out, "{by}{l}");
  }
  out
}

/// The lines of `span` in `text`, at most three, numbered, the first
/// underlined from the span's start.
fn excerpt(text: &str, span: &Span, style: Style) -> String {
  let lines: Vec<&str> = text.lines().collect();
  let first = span.start.line as usize;
  let last = (span.end.line as usize).min(first + 2);
  let width = (last + 1).to_string().len();
  let mut out = String::new();
  for (i, l) in lines.iter().enumerate().take(last + 1).skip(first) {
    if style.colors_stdout() {
      let gutter = style.dim(&format!("{:>width$} │", i + 1));
      let _ = writeln!(out, "{gutter} {l}");
    } else {
      let _ = writeln!(out, "{:>width$} | {l}", i + 1);
    }
    if i == first {
      let start = span.start.col as usize;
      let end = if span.end.line == span.start.line {
        span.end.col as usize
      } else {
        l.chars().count()
      };
      let carets = "^".repeat(end.saturating_sub(start).max(1));
      if style.colors_stdout() {
        let gutter = style.dim(&format!("{} │", " ".repeat(width)));
        let _ = writeln!(out, "{gutter} {}{}", " ".repeat(start), style.fail(&carets));
      } else {
        let _ = writeln!(out, "{} | {}{carets}", " ".repeat(width), " ".repeat(start));
      }
    }
  }
  out
}

/// A failure in full: what was expected and received, where they
/// differ, and the source; an error is its located block.
fn failure_text(failure: &Failure, error: bool, style: Style, read: &dyn Fn(&str) -> Option<String>) -> String {
  if error {
    return indent(failure.message.trim_end(), "    ");
  }
  let d = &failure.detail;
  let mut out = indent(failure.message.trim_end(), "    ");
  if let Some(e) = &d.expected {
    let _ = writeln!(out, "    {} {e}", style.pass("expected:"));
  }
  if let Some(a) = &d.actual {
    let _ = writeln!(out, "    {} {a}", style.fail("received:"));
  }
  let nested: Vec<_> = d.differences.iter().filter(|x| !x.path.is_empty()).collect();
  if !nested.is_empty() {
    let _ = writeln!(out, "    {}", style.dim("differences:"));
    for x in nested {
      let side = |v: &Option<String>| v.clone().unwrap_or_else(|| "nothing".to_owned());
      let _ = writeln!(
        out,
        "      {}: {} {}, {} {}",
        style.cyan(&x.path),
        style.pass("expected"),
        side(&x.expected),
        style.fail("received"),
        side(&x.actual)
      );
    }
  }
  if d.error.is_some() {
    for f in &d.frames {
      let _ = writeln!(out, "    {}", f.text);
    }
  }
  if let Some(span) = &failure.location
    && let Some(text) = read(span.source.as_str())
  {
    out.push_str(&indent(&excerpt(&text, span, style), "    "));
  }
  out
}

/// Each test that did not pass, and each error no test holds, in full.
pub(super) fn failures(run: &RunResult, style: Style, read: &dyn Fn(&str) -> Option<String>) -> String {
  let mut out = String::new();
  for f in &run.files {
    let file = f.path.to_string_lossy();
    for s in &f.suites {
      if let Some(e) = &s.error {
        let name = s.info.name.as_deref().unwrap_or("(unnamed transaction)");
        let _ = writeln!(out, "\n{} {file}  {name}", tag(Status::Error, style));
        out.push_str(&failure_text(e, true, style, read));
      }
      for t in &s.tests {
        let Some(failure) = &t.failure else { continue };
        let _ = writeln!(
          out,
          "\n{} {}:{}  {}",
          tag(t.status, style),
          t.info.span.source,
          t.info.span.start.line + 1,
          full_name(t)
        );
        out.push_str(&failure_text(failure, t.status == Status::Error, style, read));
      }
    }
    if let Some(e) = &f.error
      && !error_placed(f)
    {
      let _ = writeln!(out, "\n{} {file}", file_tag(f, style));
      out.push_str(&failure_text(e, true, style, read));
    }
  }
  if out.is_empty() {
    out
  } else if style.colors_stdout() {
    format!("\n{} {}\n{out}", style.cyan("▸"), style.bold("Failures"))
  } else {
    format!("\nFailures:\n{out}")
  }
}

const SLOWEST: usize = 5;

/// The slowest tests that took a millisecond or more.
pub(super) fn slowest(run: &RunResult, style: Style) -> String {
  let mut tests: Vec<(&FileResult, &TestCase)> = run
    .files
    .iter()
    .flat_map(|f| f.tests().map(move |t| (f, t)))
    .filter(|(_, t)| millis(t.duration) > 0)
    .collect();
  if tests.is_empty() {
    return String::new();
  }
  tests.sort_by_key(|(_, t)| std::cmp::Reverse(t.duration));
  let mut out = if style.colors_stdout() {
    format!("\n{} {}\n", style.cyan("▸"), style.bold("Slowest tests"))
  } else {
    String::from("\nSlowest tests:\n")
  };
  for (f, t) in tests.into_iter().take(SLOWEST) {
    let _ = writeln!(
      out,
      "  {}  {}:{}  {}",
      style.dim(&format!("{:>6} ms", millis(t.duration))),
      f.path.display(),
      t.info.span.start.line + 1,
      full_name(t)
    );
  }
  out
}

/// The verdict and the counts of tests and files.
pub(super) fn summary(run: &RunResult, selected: Option<&Path>, style: Style) -> String {
  let c = run.counts();
  let verdict = if run.passed() {
    style.pass("ok")
  } else {
    style.fail("FAILED")
  };
  let mut rest = String::new();
  for (n, what) in [(c.failed, "failed"), (c.errors, "errors"), (c.skipped, "skipped")] {
    if n > 0 {
      let _ = write!(rest, ", {n} {what}");
    }
  }
  let secs = style.dim(&format!("({:.2}s)", run.duration.as_secs_f64()));
  if let Some(file) = selected {
    return format!(
      "\n{verdict}: {} of {} selected tests passed{rest} in {} {secs}\n",
      c.passed,
      c.total(),
      file.display()
    );
  }
  let files = run.files.len() + run.not_run.len();
  let passed = run.files.iter().filter(|f| f.status == Status::Passed).count();
  let not_run = if run.not_run.is_empty() {
    String::new()
  } else {
    format!(", {} not run", run.not_run.len())
  };
  format!(
    "\n{verdict}: {} of {} tests passed{rest}; {passed} of {files} files passed{not_run} {secs}\n",
    c.passed,
    c.total()
  )
}

/// What follows the live report: failures, slowest tests, summary.
pub(super) fn finish(
  run: &RunResult,
  selected: Option<&Path>,
  style: Style,
  read: &dyn Fn(&str) -> Option<String>,
) -> String {
  format!(
    "{}{}{}",
    failures(run, style, read),
    slowest(run, style),
    summary(run, selected, style)
  )
}

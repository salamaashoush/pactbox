//! The run as `JUnit` XML, for CI: a `testsuite` per file, a `testcase`
//! per test named by its path, and one for each error no test holds.

use std::fmt::Write as _;
use std::time::Duration;

use kda_pact_repl::report::{Failure, FileResult, RunResult, Status, TestCase};

use super::human::full_name;

fn escape(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  for c in text.chars() {
    match c {
      '&' => out.push_str("&amp;"),
      '<' => out.push_str("&lt;"),
      '>' => out.push_str("&gt;"),
      '"' => out.push_str("&quot;"),
      '\'' => out.push_str("&apos;"),
      '\t' | '\n' | '\r' => out.push(c),
      c if c < ' ' => {},
      c => out.push(c),
    }
  }
  out
}

fn seconds(d: Duration) -> String {
  let us = d.as_micros();
  format!("{}.{:06}", us / 1_000_000, us % 1_000_000)
}

fn first_line(text: &str) -> &str {
  text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim()
}

/// The body of a `failure` or `error`: the message, then what was
/// expected and received and where they differ.
fn body(f: &Failure) -> String {
  let mut out = f.message.trim_end().to_owned();
  let d = &f.detail;
  if let Some(e) = &d.expected {
    let _ = write!(out, "\nexpected: {e}");
  }
  if let Some(a) = &d.actual {
    let _ = write!(out, "\nreceived: {a}");
  }
  for x in d.differences.iter().filter(|x| !x.path.is_empty()) {
    let side = |v: &Option<String>| v.clone().unwrap_or_else(|| "nothing".to_owned());
    let _ = write!(
      out,
      "\n{}: expected {}, received {}",
      x.path,
      side(&x.expected),
      side(&x.actual)
    );
  }
  out
}

struct Case {
  name: String,
  line: u32,
  time: Duration,
  outcome: Option<(&'static str, String, String)>,
  skipped: bool,
}

fn case_of(t: &TestCase) -> Case {
  let outcome = t.failure.as_ref().map(|f| {
    let element = if t.status == Status::Error { "error" } else { "failure" };
    (element, first_line(&f.message).to_owned(), body(f))
  });
  Case {
    name: full_name(t),
    line: t.info.span.start.line + 1,
    time: t.duration,
    outcome,
    skipped: t.status == Status::Skipped,
  }
}

fn cases(f: &FileResult) -> Vec<Case> {
  let mut out = Vec::new();
  let mut placed = false;
  for s in &f.suites {
    if let Some(e) = &s.error {
      placed = true;
      out.push(Case {
        name: format!("{} (transaction)", s.info.name.as_deref().unwrap_or("(unnamed)")),
        line: s.info.span.start.line + 1,
        time: s.duration,
        outcome: Some(("error", first_line(&e.message).to_owned(), body(e))),
        skipped: false,
      });
    }
    for t in &s.tests {
      placed |= t.status == Status::Error;
      out.push(case_of(t));
    }
  }
  if let Some(e) = &f.error
    && !placed
  {
    out.push(Case {
      name: "(script)".to_owned(),
      line: e.location.as_ref().map_or(1, |s| s.start.line + 1),
      time: f.duration,
      outcome: Some(("error", first_line(&e.message).to_owned(), body(e))),
      skipped: false,
    });
  }
  out
}

pub(super) fn report(run: &RunResult) -> String {
  let mut suites = String::new();
  let (mut tests, mut failures, mut errors, mut skipped) = (0, 0, 0, 0);
  for f in &run.files {
    let path = escape(&f.path.to_string_lossy());
    let cases = cases(f);
    let count = |kind: &str| {
      cases
        .iter()
        .filter(|c| c.outcome.as_ref().is_some_and(|o| o.0 == kind))
        .count()
    };
    let (fails, errs, skips) = (
      count("failure"),
      count("error"),
      cases.iter().filter(|c| c.skipped).count(),
    );
    tests += cases.len();
    failures += fails;
    errors += errs;
    skipped += skips;
    let _ = writeln!(
      suites,
      "  <testsuite name=\"{path}\" tests=\"{}\" failures=\"{fails}\" errors=\"{errs}\" skipped=\"{skips}\" time=\"{}\">",
      cases.len(),
      seconds(f.duration)
    );
    for c in &cases {
      let _ = write!(
        suites,
        "    <testcase name=\"{}\" classname=\"{path}\" file=\"{path}\" line=\"{}\" time=\"{}\"",
        escape(&c.name),
        c.line,
        seconds(c.time)
      );
      match (&c.outcome, c.skipped) {
        (Some((element, message, body)), _) => {
          let _ = writeln!(
            suites,
            ">\n      <{element} message=\"{}\">{}</{element}>\n    </testcase>",
            escape(message),
            escape(body)
          );
        },
        (None, true) => {
          let _ = writeln!(suites, ">\n      <skipped message=\"not run\"/>\n    </testcase>");
        },
        (None, false) => {
          let _ = writeln!(suites, "/>");
        },
      }
    }
    let _ = writeln!(suites, "  </testsuite>");
  }
  format!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"pact test\" tests=\"{tests}\" failures=\"{failures}\" errors=\"{errors}\" skipped=\"{skipped}\" time=\"{}\">\n{suites}</testsuites>\n",
    seconds(run.duration)
  )
}

//! The run as TAP version 14: a test point per test, failures with a
//! YAML block whose strings are JSON, which is YAML too.

use std::fmt::Write as _;

use kda_pact_repl::report::{Failure, RunResult, Status};
use serde_json::Value;

use super::human::full_name;

fn yaml_block(f: &Failure, severity: &str) -> String {
  let mut out = String::from("  ---\n");
  let s = |t: &str| Value::String(t.to_owned()).to_string();
  let _ = writeln!(out, "  message: {}", s(f.message.trim_end()));
  let _ = writeln!(out, "  severity: {severity}");
  if let Some(e) = &f.detail.expected {
    let _ = writeln!(out, "  expected: {}", s(e));
  }
  if let Some(a) = &f.detail.actual {
    let _ = writeln!(out, "  actual: {}", s(a));
  }
  if let Some(at) = &f.location {
    let _ = writeln!(
      out,
      "  at:\n    file: {}\n    line: {}",
      s(at.source.as_str()),
      at.start.line + 1
    );
  }
  out.push_str("  ...\n");
  out
}

pub(super) fn report(run: &RunResult) -> String {
  let mut points = String::new();
  let mut n = 0;
  for f in &run.files {
    let file = f.path.to_string_lossy();
    let mut placed = false;
    for s in &f.suites {
      if let Some(e) = &s.error {
        placed = true;
        n += 1;
        let name = s.info.name.as_deref().unwrap_or("(unnamed)");
        let _ = write!(
          points,
          "not ok {n} - {file} > {name} (transaction)\n{}",
          yaml_block(e, "error")
        );
      }
      for t in &s.tests {
        n += 1;
        let name = format!("{file} > {}", full_name(t)).replace('#', "\\#");
        match (t.status, &t.failure) {
          (Status::Passed, _) => {
            let _ = writeln!(points, "ok {n} - {name}");
          },
          (Status::Skipped, _) => {
            let _ = writeln!(points, "ok {n} - {name} # SKIP not run");
          },
          (status, failure) => {
            placed |= status == Status::Error;
            let _ = writeln!(points, "not ok {n} - {name}");
            if let Some(failure) = failure {
              points.push_str(&yaml_block(failure, status.as_str()));
            }
          },
        }
      }
    }
    if let Some(e) = &f.error
      && !placed
    {
      n += 1;
      let _ = write!(points, "not ok {n} - {file} (script)\n{}", yaml_block(e, "error"));
    }
  }
  for p in &run.not_run {
    n += 1;
    let _ = writeln!(points, "ok {n} - {} # SKIP not run", p.display());
  }
  format!("TAP version 14\n1..{n}\n{points}")
}

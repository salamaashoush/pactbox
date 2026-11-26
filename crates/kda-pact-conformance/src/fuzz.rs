use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;

use kda_pact_syntax::{Entry, LineIndex, Parse, SyntaxError, SyntaxKind, parse};

use crate::oracle::Oracle;

pub(crate) struct Report {
  pub(crate) cases: usize,
  pub(crate) errors: usize,
  pub(crate) mismatches: Vec<Mismatch>,
}

pub(crate) struct Mismatch {
  pub(crate) source: String,
  pub(crate) expected: Option<String>,
  pub(crate) oracle: String,
}

/// Runs sources `0..cases` through both front ends in parallel.
pub(crate) fn run(
  oracle: &Oracle,
  cases: usize,
  jobs: usize,
  source: &(dyn Fn(usize) -> String + Sync),
) -> std::io::Result<Report> {
  let next = AtomicUsize::new(0);
  let errors = AtomicUsize::new(0);
  let mismatches = Mutex::new(Vec::new());
  let failure = Mutex::new(None);
  thread::scope(|scope| {
    for worker in 0..jobs {
      let (next, errors, mismatches, failure) = (&next, &errors, &mismatches, &failure);
      scope.spawn(move || {
        loop {
          let i = next.fetch_add(1, Ordering::Relaxed);
          if i >= cases {
            break;
          }
          let source = source(i);
          match check(oracle, worker, &source) {
            Ok((had_error, mismatch)) => {
              if had_error {
                errors.fetch_add(1, Ordering::Relaxed);
              }
              if let Some(m) = mismatch {
                mismatches.lock().unwrap_or_else(PoisonError::into_inner).push(m);
              }
            },
            Err(e) => {
              failure.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(e);
              break;
            },
          }
        }
      });
    }
  });
  if let Some(e) = failure.into_inner().unwrap_or_else(PoisonError::into_inner) {
    return Err(e);
  }
  Ok(Report {
    cases,
    errors: errors.into_inner(),
    mismatches: mismatches.into_inner().unwrap_or_else(PoisonError::into_inner),
  })
}

const DIGIT_CRASH: &str = "Char.digitToInt: not a digit";

/// Prefixes the reference REPL uses for lexer and parser errors.
const FRONT_END_ERRORS: &[&str] = &[
  "Lexical Error: ",
  "Expected: ",
  "Too many closing parens",
  "Unexpected input after expr",
  "Precision overflow",
  "No such type: ",
];

fn oracle_front_end_error(out: &str) -> bool {
  out.contains(DIGIT_CRASH)
    || out.lines().any(|l| {
      l.strip_prefix("case.repl:")
        .and_then(|rest| rest.splitn(3, ':').nth(2))
        .is_some_and(|msg| FRONT_END_ERRORS.iter().any(|p| msg.trim_start().starts_with(p)))
    })
}

fn check(oracle: &Oracle, worker: usize, source: &str) -> std::io::Result<(bool, Option<Mismatch>)> {
  let parsed = parse(source, Entry::Repl);
  let ours = parsed.consensus_error().map(|e| render_repl(source, &parsed, e));
  let out = oracle.run_repl(worker, source)?;
  let agrees = match &ours {
    Some(e) => out.starts_with(e.as_str()),
    // A bad digit parses and crashes the reference only if evaluation
    // forces it, so either outcome agrees.
    None => !oracle_front_end_error(&out) || (may_crash_on_digit(source, &parsed) && out.contains(DIGIT_CRASH)),
  };
  let mismatch = (!agrees).then(|| Mismatch {
    source: source.to_owned(),
    expected: ours.clone(),
    oracle: out,
  });
  Ok((ours.is_some(), mismatch))
}

/// A number token the reference would crash on when forced: a character
/// that only truncates to a digit, or a negative fraction (`1.-5`).
fn may_crash_on_digit(source: &str, parsed: &Parse) -> bool {
  let t = &parsed.tokens;
  (0..t.len()).any(|i| {
    t.kinds[i] == SyntaxKind::Number && {
      let text = t.text(source, i);
      let after_dot = i > 0 && t.kinds[..i].iter().rev().find(|k| !k.is_trivia()) == Some(&SyntaxKind::Dot);
      let digits = if after_dot {
        text
      } else {
        text.strip_prefix('-').unwrap_or(text)
      };
      !digits.chars().all(|c| c.is_ascii_digit())
    }
  })
}

/// The reference REPL's rendering, which differs from the on-chain text:
/// one-based line, zero-based column, and different wording.
fn render_repl(source: &str, parsed: &Parse, e: &SyntaxError) -> String {
  let pos = e.position(source, &parsed.tokens, &LineIndex::new(source));
  format!(
    "case.repl:{}:{}: {}",
    pos.line + 1,
    pos.col,
    e.repl_message(source, &parsed.tokens)
  )
}

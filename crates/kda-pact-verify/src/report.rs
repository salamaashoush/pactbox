//! What verification found, and its rendering in Pact 4's format:
//! `<file>:<line>:<column>:OutputFailure: <text>`, lines one-based and
//! columns zero-based, successes silent.

use std::fmt::Write as _;

use kda_pact_ir::Span;
use kda_pact_value::{ModuleName, Text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
  Failure,
  Warning,
}

impl LineKind {
  fn label(self) -> &'static str {
    match self {
      Self::Failure => "OutputFailure",
      Self::Warning => "OutputWarning",
    }
  }
}

/// One rendered result.
#[derive(Clone, Debug)]
pub struct Line {
  pub kind: LineKind,
  /// Where it is about; `None` for module-level failures.
  pub span: Option<Span>,
  pub text: String,
}

/// How a counterexample fared when run in the VM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Replay {
  /// The VM reproduced the failure.
  Confirmed,
  /// The VM did not: an encoding bug, or a counterexample that depends on
  /// something the replay could not reconstruct; the reason says which.
  Diverged(String),
  /// Replay was not requested.
  Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
  Verified,
  Falsified {
    replay: Replay,
  },
  /// `success` is unsatisfiable, so the property says nothing.
  Vacuous,
  /// The property itself can fail (a division by zero, an index out of
  /// range).
  InvalidProperty,
  /// The solver gave up: a timeout or another reason.
  Unknown(String),
  /// The code or the property uses something the encoding does not
  /// support; nothing was concluded.
  Unsupported(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckKind {
  Property,
  SucceedsWhen,
  FailsWhen,
  Invariant,
}

/// One check of one function.
#[derive(Clone, Debug)]
pub struct CheckOutcome {
  /// The function or defpact.
  pub function: Text,
  pub kind: CheckKind,
  /// The property or invariant body.
  pub span: Span,
  pub verdict: Verdict,
}

#[derive(Clone, Debug)]
pub struct VerifyReport {
  pub module: ModuleName,
  /// Failures and warnings, ordered by source position.
  pub lines: Vec<Line>,
  pub checks: Vec<CheckOutcome>,
}

impl VerifyReport {
  /// Whether any failure was reported.
  #[must_use]
  pub fn failed(&self) -> bool {
    self.lines.iter().any(|l| l.kind == LineKind::Failure)
  }

  /// `Verification of <module> succeeded` or `... failed`.
  #[must_use]
  pub fn summary(&self) -> String {
    format!(
      "Verification of {} {}",
      self.module,
      if self.failed() { "failed" } else { "succeeded" }
    )
  }

  /// Every line as the REPL prints it, then the summary.
  #[must_use]
  pub fn render(&self) -> String {
    let mut out = String::new();
    for l in &self.lines {
      match &l.span {
        Some(s) => {
          let _ = writeln!(
            out,
            "{}:{}:{}:{}: {}",
            s.source,
            s.start.line + 1,
            s.start.col,
            l.kind.label(),
            l.text
          );
        },
        None => {
          let _ = writeln!(out, ":{}: {}", l.kind.label(), l.text);
        },
      }
    }
    out.push_str(&self.summary());
    out.push('\n');
    out
  }

  /// Each check as tools report it (`pact verify --format json`, the
  /// editor's `pact.verify`), in the order they ran.
  #[must_use]
  pub fn check_summaries(&self) -> Vec<CheckSummary<'_>> {
    self
      .checks
      .iter()
      .map(|check| {
        let message = self
          .lines
          .iter()
          .find(|l| l.span.as_ref() == Some(&check.span))
          .map(|l| l.text.as_str());
        let counterexample = match check.verdict {
          Verdict::Falsified { .. } => message
            .and_then(|m| m.split_once('\n'))
            .map(|(_, model)| model.trim_end())
            .filter(|m| !m.is_empty()),
          _ => None,
        };
        CheckSummary {
          function: &check.function,
          kind: check.kind.name(),
          verdict: check.verdict.name(),
          detail: check.verdict.detail(),
          message,
          counterexample,
          span: &check.span,
        }
      })
      .collect()
  }
}

/// One check as tools report it.
#[derive(Clone, Debug)]
pub struct CheckSummary<'a> {
  pub function: &'a str,
  pub kind: &'static str,
  pub verdict: &'static str,
  /// The reason behind the verdict, or how a counterexample replayed.
  pub detail: Option<String>,
  /// The failure or warning the check reported.
  pub message: Option<&'a str>,
  /// The model the solver found, for a falsified check.
  pub counterexample: Option<&'a str>,
  /// The property or invariant body.
  pub span: &'a Span,
}

impl CheckKind {
  #[must_use]
  pub fn name(self) -> &'static str {
    match self {
      Self::Property => "property",
      Self::SucceedsWhen => "succeeds-when",
      Self::FailsWhen => "fails-when",
      Self::Invariant => "invariant",
    }
  }
}

impl Verdict {
  #[must_use]
  pub fn name(&self) -> &'static str {
    match self {
      Self::Verified => "verified",
      Self::Falsified { .. } => "falsified",
      Self::Vacuous => "vacuous",
      Self::InvalidProperty => "invalid-property",
      Self::Unknown(_) => "unknown",
      Self::Unsupported(_) => "unsupported",
    }
  }

  /// The reason behind the verdict, or how a counterexample replayed.
  #[must_use]
  pub fn detail(&self) -> Option<String> {
    match self {
      Self::Falsified {
        replay: Replay::Confirmed,
      } => Some("counterexample confirmed by the evaluator".to_owned()),
      Self::Falsified {
        replay: Replay::Diverged(reason),
      } => Some(format!("counterexample not reproduced by the evaluator: {reason}")),
      Self::Unknown(reason) | Self::Unsupported(reason) => Some(reason.clone()),
      Self::Falsified {
        replay: Replay::Skipped,
      }
      | Self::Verified
      | Self::Vacuous
      | Self::InvalidProperty => None,
    }
  }
}

pub(crate) const VACUOUS: &str = "Vacuous property encountered! There is no way for a transaction to succeed if this function is called from the top-level. Because all `property` expressions in Pact assume transaction success, in this case it would be possible to validate *any* `property`, even e.g. `false`.";

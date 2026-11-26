//! The source-level cases of Pact 4's `AnalyzeSpec.hs`, with the verdicts
//! the Pact 4.13.1 binary gives them (`tests/analyze_spec.txt`).

mod common;

use std::fmt::Write as _;

use kda_pact_verify::{Replay, Verdict, VerifyReport};

struct Case {
  name: String,
  line: u32,
  expect: String,
  oracle: String,
  pending: bool,
  model: String,
  code: String,
}

fn cases() -> Vec<Case> {
  let text = include_str!("analyze_spec.txt");
  let mut out = Vec::new();
  for block in text.split("\n=== ").skip(1) {
    let (header, rest) = block.split_once("\n--- model\n").unwrap_or((block, ""));
    let (model, code) = rest.split_once("\n--- code\n").unwrap_or(("", rest));
    let (model, code) = match rest.strip_prefix("--- code\n") {
      Some(code) => ("", code),
      None => (model, code),
    };
    let mut lines = header.lines();
    let name = lines.next().unwrap_or_default().to_owned();
    let mut case = Case {
      name,
      line: 0,
      expect: String::new(),
      oracle: String::new(),
      pending: false,
      model: model.to_owned(),
      code: code.to_owned(),
    };
    for l in lines {
      match l.split_once(": ") {
        Some(("line", v)) => case.line = v.parse().unwrap_or(0),
        Some(("expect", v)) => v.clone_into(&mut case.expect),
        Some(("oracle", v)) => v.clone_into(&mut case.oracle),
        Some(("pending", v)) => case.pending = v == "true",
        _ => {},
      }
    }
    out.push(case);
  }
  out
}

/// `AnalyzeSpec`'s `wrap`: a module `test` with an `accounts` table and the
/// suite's module-level properties.
fn wrap(code: &str, model: &str) -> String {
  format!(
    "(module test 'ks
  @model
    [ (defproperty my-column-delta (d:integer) (= (column-delta accounts 'balance) d))
      (defproperty conserves-balance (= (column-delta accounts 'balance) 0))
      (defproperty conserves-balance2 (my-column-delta 0))
      (defproperty balance (> 0 1))
      (defproperty bad-recursive-prop bad-recursive-prop)
      (defproperty bad-recursive-prop2 (d:integer) (bad-recursive-prop2 d))
      {model}
    ]
  (defschema account
    \"Row type for accounts table.\"
    balance:integer)
  (deftable accounts:{{account}}
    \"Main table for test module.\")
  {code}
  )"
  )
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
  Ok,
  /// A counterexample the VM reproduced.
  Falsified,
  /// A counterexample the VM did not reproduce.
  Unreplayed(String),
  /// Any other failure: a property that does not parse, a vacuous
  /// property, unsupported code.
  Failure(String),
  LoadError(String),
}

fn outcome(report: &VerifyReport) -> Outcome {
  for c in &report.checks {
    if let Verdict::Falsified {
      replay: Replay::Diverged(why),
    } = &c.verdict
    {
      return Outcome::Unreplayed(why.clone());
    }
  }
  if report
    .checks
    .iter()
    .any(|c| matches!(c.verdict, Verdict::Falsified { .. }))
  {
    return Outcome::Falsified;
  }
  match report
    .lines
    .iter()
    .find(|l| l.kind == kda_pact_verify::LineKind::Failure)
  {
    Some(l) => Outcome::Failure(l.text.lines().next().unwrap_or_default().to_owned()),
    None => Outcome::Ok,
  }
}

fn run(case: &Case) -> Outcome {
  let (source, module) = if case.expect == "interface" {
    (case.code.clone(), "coin-sig")
  } else {
    (wrap(&case.code, &case.model), "test")
  };
  match common::load(&[("test.pact", &source)]) {
    Ok(loaded) => outcome(&common::verify(&loaded, module)),
    Err(e) => Outcome::LoadError(e.lines().next().unwrap_or_default().to_owned()),
  }
}

/// Cases where this verifier's verdict differs from Pact 4's on purpose,
/// each with the outcome it gives instead.
const DIVERGENCES: &[(&str, Outcome, &str)] = &[
  (
    "describe-namespace-1",
    Outcome::Ok,
    "Pact 4 rejects the whole module when any function, with properties or not, uses a native it cannot translate; only functions with checks are analysed here",
  ),
  (
    "property-language-can-describe-whether-1",
    Outcome::Falsified,
    "Pact 5 passes a module guard whenever the module is on the call stack; Pact 4 enforced the governance keyset",
  ),
  (
    "keyset-based-governance-is-connected-to-1",
    Outcome::Falsified,
    "as above: the module guard passes without the governance keyset",
  ),
  (
    "authorized-by-inlines-definitions-1",
    Outcome::Falsified,
    "as above: the module guard passes without the governance keyset",
  ),
  (
    "hash-symbolic-integer-shim-1",
    Outcome::Falsified,
    "Pact 4 substitutes a constant for `hash` of an unknown value; here it is an uninterpreted function",
  ),
  ("hash-symbolic-bool-shim-1", Outcome::Falsified, "as above"),
  ("hash-symbolic-string-shim-1", Outcome::Falsified, "as above"),
  (
    "nontrivial-many-step-pact-1",
    Outcome::Falsified,
    "Pact 4 rolls back every earlier step on cancellation and never lets a defpact stop between steps; Pact runs only the latest step's rollback, and a defpact may never be continued",
  ),
];

#[test]
fn analyze_spec() {
  let mut table = String::new();
  let mut failures = Vec::new();
  for case in cases() {
    let got = run(&case);
    let _ = writeln!(
      table,
      "{:<45} {:>5} {:<22} {:<10} {:?}",
      case.name, case.line, case.expect, case.oracle, got
    );
    let divergence = DIVERGENCES.iter().find(|(n, ..)| *n == case.name);
    let agrees = match (divergence, case.oracle.as_str(), &got) {
      (Some((_, expected, _)), ..) => *expected == got,
      (None, "load-error", _)
      | (None, "ok", Outcome::Ok)
      | (None, "failure", Outcome::Falsified | Outcome::Failure(_)) => true,
      // Pact 5's grammar takes a step's model after its expression, so
      // these do not load in Pact 5 either.
      (None, _, Outcome::LoadError(_)) => case.code.contains("(step") && case.code.contains("@model"),
      _ => case.pending,
    };
    if !agrees || matches!(got, Outcome::Unreplayed(_)) {
      failures.push(format!(
        "{} (line {}): oracle {}, got {got:?}",
        case.name, case.line, case.oracle
      ));
    }
  }
  println!("{table}");
  assert!(
    failures.is_empty(),
    "{} disagreements:\n{}",
    failures.len(),
    failures.join("\n")
  );
}

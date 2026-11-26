//! Arithmetic against the reference REPL.
//!
//! Generates expressions over integer and decimal literals, evaluates them
//! with `kda-pact-num`, and compares with what the interactive REPL prints.
//! The operator dispatch here (integer and decimal promotion, which builtin
//! rounds how) stands in for the VM's builtins until they exist.

use kda_pact_num::{Decimal, Integer, Rounding};

use crate::oracle::Oracle;

#[derive(Clone)]
enum Num {
  Int(Integer),
  Dec(Decimal),
}

impl Num {
  fn render(&self) -> String {
    match self {
      Self::Int(i) => i.to_string(),
      Self::Dec(d) => d.to_pact_string(),
    }
  }

  fn dec(&self) -> Decimal {
    match self {
      Self::Int(i) => Decimal::from_integer(i.clone()),
      Self::Dec(d) => d.clone(),
    }
  }

  fn is_zero(&self) -> bool {
    match self {
      Self::Int(i) => i.is_zero(),
      Self::Dec(d) => d.is_zero(),
    }
  }
}

fn literal(rng: &mut fastrand::Rng) -> (String, Num) {
  let digits = |rng: &mut fastrand::Rng, max: usize| -> String {
    let n = rng.usize(1..=max);
    (0..n).map(|_| char::from(b'0' + rng.u8(0..10))).collect()
  };
  let sign = if rng.u8(0..3) == 0 { "-" } else { "" };
  let max = if rng.u8(0..8) == 0 { 40 } else { 6 };
  let whole = digits(rng, max);
  if rng.bool() {
    let text = format!("{sign}{whole}");
    let value = Integer::parse(&text).map_or(Num::Int(Integer::ZERO), Num::Int);
    (text, value)
  } else {
    let frac_max = if rng.u8(0..8) == 0 { 30 } else { 4 };
    let frac = digits(rng, frac_max);
    let text = format!("{sign}{whole}.{frac}");
    let value = Decimal::parse(&text).map_or(Num::Dec(Decimal::default()), Num::Dec);
    (text, value)
  }
}

/// One expression and the value we compute for it.
fn case(rng: &mut fastrand::Rng) -> (String, String) {
  let (a_text, a) = literal(rng);
  let (b_text, b) = literal(rng);
  match rng.u8(0..8) {
    0 => (
      format!("(+ {a_text} {b_text})"),
      arith(&a, &b, Decimal::add, |x, y| x + y),
    ),
    1 => (
      format!("(- {a_text} {b_text})"),
      arith(&a, &b, Decimal::sub, |x, y| x - y),
    ),
    2 => (
      format!("(* {a_text} {b_text})"),
      arith(&a, &b, Decimal::mul, |x, y| x * y),
    ),
    3 if !b.is_zero() => {
      let value = match (&a, &b) {
        (Num::Int(x), Num::Int(y)) => x.div_floor(y).map(Num::Int),
        _ => a.dec().div(&b.dec()).map(Num::Dec),
      };
      (
        format!("(/ {a_text} {b_text})"),
        value.map_or_else(String::new, |v| v.render()),
      )
    },
    4 | 5 => {
      let (name, mode) = [
        ("round", Rounding::HalfEven),
        ("floor", Rounding::Floor),
        ("ceiling", Rounding::Ceiling),
      ][rng.usize(..3)];
      let d = a.dec();
      let a_text = if matches!(a, Num::Int(_)) {
        format!("{a_text}.0")
      } else {
        a_text
      };
      if rng.bool() {
        let whole = d.round_with(mode, 0);
        (format!("({name} {a_text})"), whole.mantissa().to_string())
      } else {
        let places = rng.u8(0..20);
        (
          format!("({name} {a_text} {places})"),
          d.round_with(mode, places).to_pact_string(),
        )
      }
    },
    6 => {
      let ord = match (&a, &b) {
        (Num::Int(x), Num::Int(y)) => x.cmp(y),
        _ => a.dec().cmp(&b.dec()),
      };
      let (a_text, b_text) = match (&a, &b) {
        (Num::Int(_), Num::Dec(_)) => (format!("{a_text}.0"), b_text),
        (Num::Dec(_), Num::Int(_)) => (a_text, format!("{b_text}.0")),
        _ => (a_text, b_text),
      };
      (
        format!("(< {a_text} {b_text})"),
        (ord == std::cmp::Ordering::Less).to_string(),
      )
    },
    _ => (
      format!("(- {a_text})"),
      match &a {
        Num::Int(i) => (-i).to_string(),
        Num::Dec(d) => d.neg().to_pact_string(),
      },
    ),
  }
}

fn arith(a: &Num, b: &Num, dec: fn(&Decimal, &Decimal) -> Decimal, int: fn(&Integer, &Integer) -> Integer) -> String {
  match (a, b) {
    (Num::Int(x), Num::Int(y)) => int(x, y).to_string(),
    _ => dec(&a.dec(), &b.dec()).to_pact_string(),
  }
}

pub(crate) struct Report {
  pub(crate) cases: usize,
  pub(crate) mismatches: Vec<(String, String, String)>,
}

pub(crate) fn run(oracle: &Oracle, cases: usize, seed: u64) -> std::io::Result<Report> {
  let mut rng = fastrand::Rng::with_seed(seed);
  let mut generated: Vec<(String, String)> = Vec::with_capacity(cases);
  while generated.len() < cases {
    let (expr, value) = case(&mut rng);
    if !value.is_empty() {
      generated.push((expr, value));
    }
  }
  let mut mismatches = Vec::new();
  for batch in generated.chunks(2000) {
    let mut input = String::new();
    for (expr, _) in batch {
      input.push_str(expr);
      input.push('\n');
    }
    let out = oracle.run_stdin(&input)?;
    let answers: Vec<&str> = out.split("pact> ").skip(1).map(str::trim_end).collect();
    for (i, (expr, ours)) in batch.iter().enumerate() {
      let theirs = answers.get(i).copied().unwrap_or("<missing>");
      if theirs != ours {
        mismatches.push((expr.clone(), ours.clone(), theirs.to_owned()));
      }
    }
  }
  Ok(Report {
    cases: generated.len(),
    mismatches,
  })
}

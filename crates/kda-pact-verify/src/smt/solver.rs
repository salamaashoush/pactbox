//! A solver process spoken to in SMT-LIB2 over pipes, incrementally: the
//! encoding is sent once, each check is a `push`, assertions, `check-sat`
//! and `pop`. A process can be killed on a wall-clock timeout, swapped for
//! another solver, and its input kept as a replayable script.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use super::print::Emitter;
use super::sexp::{Sexp, parse_sexp};
use super::term::{TermId, Terms};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolverKind {
  Z3,
  Cvc5,
}

/// SMT-LIB logic configured for a solver session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Logic {
  /// Default Pact verification session: `(set-logic ALL)` with Pact's opaque
  /// `Guard` sort and `--strings-exp` on `cvc5`.
  #[default]
  Default,
  /// Quantifier-free finite-field arithmetic (`QF_FF`): omits Pact's `Guard`
  /// preamble and `--strings-exp`, and passes `--ff-solver=split` on `cvc5`.
  QfFf,
  /// Quantifier-free finite-field arithmetic with uninterpreted functions
  /// (`QF_UFFF`), used for compositional circuit auditing with abstract
  /// sub-gadgets.
  QfUfff,
  /// Quantifier-free nonlinear integer arithmetic (`QF_NIA`), used for modular
  /// arithmetic fallback on `z3`.
  QfNia,
  /// Quantifier-free nonlinear integer arithmetic with uninterpreted functions
  /// (`QF_UFNIA`), used for compositional modular fallback on `z3`.
  QfUfnia,
}

impl Logic {
  /// SMT-LIB2 logic name emitted in `(set-logic ...)`.
  #[must_use]
  pub const fn smtlib_name(self) -> &'static str {
    match self {
      Self::Default => "ALL",
      Self::QfFf => "QF_FF",
      Self::QfUfff => "QF_UFFF",
      Self::QfNia => "QF_NIA",
      Self::QfUfnia => "QF_UFNIA",
    }
  }

  /// Whether this logic uses native finite-field theory (`QF_FF` / `QF_UFFF`).
  #[must_use]
  pub const fn is_ff(self) -> bool {
    matches!(self, Self::QfFf | Self::QfUfff)
  }
}

/// Which solver to run and how long a check may take.
#[derive(Clone, Debug)]
pub struct SolverConfig {
  pub kind: SolverKind,
  /// The executable; looked up on `PATH` when relative.
  pub program: PathBuf,
  /// Per check, in milliseconds. The solver enforces it; the process is
  /// killed if it has not answered a second after.
  pub timeout_ms: u64,
}

impl SolverConfig {
  #[must_use]
  pub fn z3() -> Self {
    Self {
      kind: SolverKind::Z3,
      program: PathBuf::from("z3"),
      timeout_ms: 20_000,
    }
  }

  #[must_use]
  pub fn cvc5() -> Self {
    Self {
      kind: SolverKind::Cvc5,
      program: PathBuf::from("cvc5"),
      timeout_ms: 20_000,
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
  Sat,
  Unsat,
  /// The solver's reason, `timeout` when it ran out of time.
  Unknown(String),
  /// The solver rejected the input or died.
  Error(String),
}

pub(crate) struct Session {
  child: Child,
  stdin: ChildStdin,
  lines: Receiver<String>,
  emitter: Emitter,
  transcript: String,
  timeout: Duration,
  dead: Option<String>,
  /// The solver discards its model on any declaration or definition, so
  /// values are asked for with expressions written out in full.
  inline_values: bool,
}

impl Session {
  pub(crate) fn start(config: &SolverConfig) -> Result<Self, String> {
    Self::start_with_logic(config, Logic::Default)
  }

  pub(crate) fn start_with_logic(config: &SolverConfig, logic: Logic) -> Result<Self, String> {
    let mut cmd = Command::new(&config.program);
    match config.kind {
      SolverKind::Z3 => {
        cmd.args(["-in", "-smt2"]);
      },
      SolverKind::Cvc5 => {
        cmd.args(["--incremental", "--lang=smt2", "--produce-models"]);
        match logic {
          Logic::Default => {
            cmd.arg("--strings-exp");
          },
          Logic::QfFf | Logic::QfUfff => {
            cmd.arg("--ff-solver=split");
          },
          Logic::QfNia | Logic::QfUfnia => {},
        }
        cmd.arg(format!("--tlimit-per={}", config.timeout_ms));
      },
    }
    let mut child = cmd
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .stderr(Stdio::null())
      .spawn()
      .map_err(|e| format!("cannot start {}: {e}", config.program.display()))?;
    let stdin = child.stdin.take().ok_or("no solver stdin")?;
    let stdout = child.stdout.take().ok_or("no solver stdout")?;
    let (tx, lines) = channel();
    std::thread::spawn(move || {
      for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        if tx.send(line).is_err() {
          break;
        }
      }
    });
    let mut s = Self {
      child,
      stdin,
      lines,
      emitter: Emitter::default(),
      transcript: String::new(),
      timeout: Duration::from_millis(config.timeout_ms.saturating_add(1000)),
      dead: None,
      inline_values: config.kind == SolverKind::Cvc5,
    };
    s.send("(set-option :produce-models true)\n");
    if config.kind == SolverKind::Z3 {
      s.send(&format!("(set-option :timeout {})\n", config.timeout_ms));
    }
    match logic {
      Logic::Default => {
        s.send("(set-logic ALL)\n(declare-sort Guard 0)\n");
      },
      other => {
        s.send(&format!("(set-logic {})\n", other.smtlib_name()));
      },
    }
    Ok(s)
  }

  /// The script so far.
  pub(crate) fn transcript(&self) -> &str {
    &self.transcript
  }

  fn send(&mut self, text: &str) {
    self.transcript.push_str(text);
    if self.dead.is_none()
      && let Err(e) = self.stdin.write_all(text.as_bytes()).and_then(|()| self.stdin.flush())
    {
      self.dead = Some(format!("solver input closed: {e}"));
    }
  }

  /// Declares and defines what `t` needs, at the current scope level.
  pub(crate) fn ensure(&mut self, terms: &Terms, t: TermId) {
    let mut out = String::new();
    self.emitter.ensure(terms, t, &mut out);
    if !out.is_empty() {
      self.send(&out);
    }
  }

  pub(crate) fn assert(&mut self, terms: &Terms, t: TermId) {
    self.ensure(terms, t);
    let e = self.emitter.expr(terms, t);
    self.send(&format!("(assert {e})\n"));
  }

  pub(crate) fn push(&mut self) {
    self.emitter.push();
    self.send("(push 1)\n");
  }

  pub(crate) fn pop(&mut self) {
    self.emitter.pop();
    self.send("(pop 1)\n");
  }

  fn read_line(&mut self) -> Result<String, String> {
    if let Some(d) = &self.dead {
      return Err(d.clone());
    }
    match self.lines.recv_timeout(self.timeout) {
      Ok(l) => Ok(l),
      Err(RecvTimeoutError::Timeout) => {
        let _ = self.child.kill();
        self.dead = Some("timeout".to_owned());
        Err("timeout".to_owned())
      },
      Err(RecvTimeoutError::Disconnected) => {
        self.dead = Some("the solver exited".to_owned());
        Err("the solver exited".to_owned())
      },
    }
  }

  /// One complete S-expression or atom from the solver.
  fn read_response(&mut self) -> Result<String, String> {
    let mut text = String::new();
    loop {
      let line = self.read_line()?;
      if !text.is_empty() {
        text.push('\n');
      }
      text.push_str(&line);
      if balanced(&text) && !text.trim().is_empty() {
        return Ok(text);
      }
    }
  }

  pub(crate) fn check(&mut self) -> Answer {
    self.send("(check-sat)\n");
    let answer = match self.read_response() {
      Ok(a) => a,
      Err(e) if e == "timeout" => return Answer::Unknown(e),
      Err(e) => return Answer::Error(e),
    };
    match answer.trim() {
      "sat" => Answer::Sat,
      "unsat" => Answer::Unsat,
      "unknown" => {
        self.send("(get-info :reason-unknown)\n");
        let reason = self.read_response().unwrap_or_default();
        Answer::Unknown(reason_text(&reason))
      },
      other => Answer::Error(other.to_owned()),
    }
  }

  /// The model's values of `ts`, after a `sat` check.
  pub(crate) fn values(&mut self, terms: &Terms, ts: &[TermId]) -> Result<Vec<Sexp>, String> {
    if ts.is_empty() {
      return Ok(Vec::new());
    }
    let mut exprs = Vec::new();
    let mut fixed: Vec<Option<Sexp>> = Vec::with_capacity(ts.len());
    for &t in ts {
      if self.inline_values {
        // A term over a function no assertion mentions is unconstrained:
        // any value of its sort is the model's.
        match self.emitter.inline(terms, t) {
          Some(e) => {
            exprs.push(e);
            fixed.push(None);
          },
          None => fixed.push(Some(unconstrained(terms.sort(t)))),
        }
      } else {
        self.ensure(terms, t);
        exprs.push(self.emitter.expr(terms, t));
        fixed.push(None);
      }
    }
    if exprs.is_empty() {
      return Ok(fixed.into_iter().flatten().collect());
    }
    self.send(&format!("(get-value ({}))\n", exprs.join(" ")));
    let answer = self.read_response()?;
    let parsed = parse_sexp(&answer).ok_or_else(|| format!("unreadable model: {answer}"))?;
    let got: Vec<Sexp> = match parsed {
      Sexp::List(pairs) if pairs.len() == exprs.len() => pairs
        .into_iter()
        .map(|p| match p {
          Sexp::List(mut kv) if kv.len() == 2 => kv.pop().unwrap_or(Sexp::List(Vec::new())),
          other => other,
        })
        .collect(),
      other => return Err(format!("unexpected model: {other:?}")),
    };
    let mut got = got.into_iter();
    Ok(
      fixed
        .into_iter()
        .map(|f| f.or_else(|| got.next()).unwrap_or(Sexp::List(Vec::new())))
        .collect(),
    )
  }
}

/// Probes whether `cvc5` is available and compiled with `CoCoALib` finite-field
/// solver support (`QF_FF`).
///
/// Uses a non-trivial multiplicative finite-field query (`x * y = 1 mod 17`)
/// because `cvc5` built without `--cocoa` simplifies trivial linear equalities
/// before invoking the finite-field theory solver and only fails once the
/// polynomial solver runs.
#[must_use]
pub fn probe_cvc5_cocoa(config: &SolverConfig) -> bool {
  #[cfg(target_arch = "wasm32")]
  {
    let _ = config;
    false
  }
  #[cfg(not(target_arch = "wasm32"))]
  {
    if config.kind != SolverKind::Cvc5 {
      return false;
    }
    let mut probe_cfg = config.clone();
    probe_cfg.timeout_ms = probe_cfg.timeout_ms.min(5_000);
    let Ok(mut session) = Session::start_with_logic(&probe_cfg, Logic::QfFf) else {
      return false;
    };
    let mut terms = Terms::default();
    let p = kda_pact_num::Integer::from(17);
    let x = terms.fresh("probe_x", super::term::Sort::Field(p.clone()));
    let y = terms.fresh("probe_y", super::term::Sort::Field(p.clone()));
    let one = terms.ff(kda_pact_num::Integer::ONE, p);
    let prod = terms.ff_mul(x, y);
    let eq = terms.eq(prod, one);
    session.assert(&terms, eq);
    matches!(session.check(), Answer::Sat)
  }
}

/// A value of a sort, for a term no assertion constrains.
fn unconstrained(sort: &super::term::Sort) -> Sexp {
  use super::term::Sort;
  match sort {
    Sort::Bool => Sexp::Atom("false".to_owned()),
    Sort::Int => Sexp::Atom("0".to_owned()),
    Sort::Field(p) => Sexp::Atom(format!("#f0m{p}")),
    Sort::Str => Sexp::Str(String::new()),
    Sort::Seq(e) => Sexp::List(vec![
      Sexp::Atom("as".to_owned()),
      Sexp::Atom("seq.empty".to_owned()),
      Sexp::List(vec![Sexp::Atom("Seq".to_owned()), Sexp::Atom(super::print::sort(e))]),
    ]),
    Sort::Rec(fields) => {
      let mut items = vec![Sexp::Atom(format!("mk_{}", super::print::record_name(fields)))];
      items.extend(fields.iter().map(|(_, f)| unconstrained(f)));
      if items.len() == 1 {
        items.pop().unwrap_or(Sexp::List(Vec::new()))
      } else {
        Sexp::List(items)
      }
    },
    Sort::Guard | Sort::Array(..) | Sort::Fun(..) => Sexp::Atom("verify-unconstrained".to_owned()),
  }
}

impl Drop for Session {
  fn drop(&mut self) {
    let _ = self.stdin.write_all(b"(exit)\n");
    let _ = self.child.kill();
    let _ = self.child.wait();
  }
}

fn reason_text(answer: &str) -> String {
  match parse_sexp(answer) {
    Some(Sexp::List(items)) if items.len() == 2 => match &items[1] {
      Sexp::Atom(a) => a.clone(),
      Sexp::Str(s) => s.clone(),
      other @ Sexp::List(_) => format!("{other:?}"),
    },
    _ => answer.trim().to_owned(),
  }
}

/// Whether every parenthesis outside string literals is closed.
fn balanced(text: &str) -> bool {
  let mut depth = 0i64;
  let mut in_string = false;
  let mut chars = text.chars().peekable();
  while let Some(c) = chars.next() {
    if in_string {
      if c == '"' {
        if chars.peek() == Some(&'"') {
          chars.next();
        } else {
          in_string = false;
        }
      }
      continue;
    }
    match c {
      '"' => in_string = true,
      '(' => depth += 1,
      ')' => depth -= 1,
      _ => {},
    }
  }
  depth <= 0 && !in_string
}

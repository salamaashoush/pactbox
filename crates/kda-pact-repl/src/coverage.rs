//! Line, branch and function coverage of the files a session loads, in the
//! reference's `lcov` report.
//!
//! A file is reported once it is loaded, under the path `load` was given;
//! evaluation counts only in files reported under the name their code
//! carries, which is the resolved path. A file loaded from another
//! directory by a relative path is therefore reported empty, as the
//! reference reports it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fmt;

use kda_pact_ir::{Def, Expr, Form, Module, SourceName, Span, Step};
use kda_pact_value::FullyQualifiedName;
use kda_pact_vm::Coverage;

/// Hits per file, by the path each was loaded by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LcovReport {
  files: BTreeMap<SourceName, FileReport>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct FileReport {
  /// Hits by zero-based start line.
  lines: BTreeMap<u32, u64>,
  /// The definition's start line and its entries.
  functions: BTreeMap<FullyQualifiedName, (u32, u64)>,
  /// Then and else hits by the `if`'s start line.
  branches: BTreeMap<u32, (u64, u64)>,
}

impl FileReport {
  fn merge(&mut self, other: Self) {
    for (line, hits) in other.lines {
      *self.lines.entry(line).or_default() += hits;
    }
    for (fqn, (line, hits)) in other.functions {
      self.functions.entry(fqn).or_insert((line, 0)).1 += hits;
    }
    for (line, (then, otherwise)) in other.branches {
      let b = self.branches.entry(line).or_default();
      b.0 += then;
      b.1 += otherwise;
    }
  }
}

impl LcovReport {
  /// Adds `other`'s hits to this report's, file by file.
  pub fn merge(&mut self, other: Self) {
    for (name, file) in other.files {
      match self.files.entry(name) {
        Entry::Vacant(v) => {
          v.insert(file);
        },
        Entry::Occupied(mut o) => o.get_mut().merge(file),
      }
    }
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.files.is_empty()
  }

  /// Each file's counts, by the path it was loaded by.
  pub fn files(&self) -> impl Iterator<Item = FileCoverage<'_>> {
    self.files.iter().map(|(name, file)| FileCoverage {
      source: name.as_str(),
      file,
    })
  }

  fn file(&mut self, span: &Span) -> Option<&mut FileReport> {
    self.files.get_mut(&span.source)
  }

  fn add_module(&mut self, module: &Module) {
    let Some(file) = self.file(&module.span) else {
      return;
    };
    let mut terms = Vec::new();
    for def in &module.defs {
      let span = match def {
        Def::Defun(d) => {
          terms.push(&d.body);
          &d.span
        },
        Def::Cap(d) => {
          terms.push(&d.body);
          &d.span
        },
        Def::Pact(d) => {
          for step in &d.steps {
            match step {
              Step::Plain(b) => terms.push(b),
              Step::WithRollback(b, r) => terms.extend([b, r]),
              Step::LegacyEntity { entity, body } => terms.extend([entity, body]),
              Step::LegacyEntityWithRollback { entity, body, rollback } => terms.extend([entity, body, rollback]),
            }
          }
          &d.span
        },
        Def::Const(_) | Def::Schema(_) | Def::Table(_) => continue,
      };
      let fqn = FullyQualifiedName {
        module: module.name.clone(),
        name: def.name().into(),
        hash: module.hash.clone(),
      };
      // A module loaded again restarts its functions' counts, as the
      // reference replaces them.
      file.functions.insert(fqn, (span.start.line, 0));
    }
    for body in terms {
      let mut work = vec![body.root()];
      while let Some(id) = work.pop() {
        let line = body.span(id).start.line;
        file.lines.entry(line).or_default();
        match body.expr(id) {
          Expr::Lam { body: b, .. } | Expr::Nullary(b) => work.push(*b),
          Expr::Let { value, body: b, .. } => work.extend([*value, *b]),
          Expr::App { func, args } => {
            work.push(*func);
            work.extend(args);
          },
          Expr::Sequence(a, b) => work.extend([*a, *b]),
          Expr::Form(f) => match f {
            Form::If(c, t, e) => {
              file.branches.entry(line).or_default();
              work.extend([*c, *t, *e]);
            },
            Form::And(a, b)
            | Form::Or(a, b)
            | Form::EnforceOne(a, b)
            | Form::Enforce(a, b)
            | Form::WithCapability(a, b)
            | Form::Try(a, b) => work.extend([*a, *b]),
            Form::CreateUserGuard(a) | Form::Error(a) | Form::Pure(a) => work.push(*a),
          },
          Expr::List(items) => work.extend(items),
          Expr::Object(fields) => work.extend(fields.iter().map(|(_, e)| *e)),
          Expr::Var(_) | Expr::Builtin(_) | Expr::HostNative(_) | Expr::Const(_) | Expr::Value(_) => {},
        }
      }
    }
  }
}

/// How a line fared: reached, not reached, or reached with one arm of
/// its `if` never taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineCoverage {
  Covered,
  Uncovered,
  Partial,
}

/// What hit of what there is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Measure {
  pub hit: usize,
  pub total: usize,
}

/// One file of a [`LcovReport`].
#[derive(Clone, Copy, Debug)]
pub struct FileCoverage<'r> {
  pub source: &'r str,
  file: &'r FileReport,
}

impl FileCoverage<'_> {
  /// Each line with evaluated code, zero-based, and how it fared.
  pub fn lines(&self) -> impl Iterator<Item = (u32, LineCoverage)> + '_ {
    self.file.lines.iter().map(|(line, hits)| {
      let state = match self.file.branches.get(line) {
        _ if *hits == 0 => LineCoverage::Uncovered,
        Some((then, otherwise)) if *then == 0 || *otherwise == 0 => LineCoverage::Partial,
        _ => LineCoverage::Covered,
      };
      (*line, state)
    })
  }

  /// Lines with evaluated code that ran.
  #[must_use]
  pub fn line_measure(&self) -> Measure {
    Measure {
      hit: self.file.lines.values().filter(|h| **h > 0).count(),
      total: self.file.lines.len(),
    }
  }

  /// Definitions entered.
  #[must_use]
  pub fn function_measure(&self) -> Measure {
    Measure {
      hit: self.file.functions.values().filter(|(_, h)| *h > 0).count(),
      total: self.file.functions.len(),
    }
  }

  /// Arms of each `if` taken, two to an `if`.
  #[must_use]
  pub fn branch_measure(&self) -> Measure {
    Measure {
      hit: self
        .file
        .branches
        .values()
        .map(|(then, otherwise)| usize::from(*then > 0) + usize::from(*otherwise > 0))
        .sum(),
      total: self.file.branches.len() * 2,
    }
  }
}

/// The reference's `lcov` text: per file its functions, branches and
/// lines, each with its totals.
impl fmt::Display for LcovReport {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    for (name, file) in &self.files {
      writeln!(f, "TN:")?;
      writeln!(f, "SF:{name}")?;
      for (fqn, (line, _)) in &file.functions {
        writeln!(f, "FN:{line},{fqn}.{{{}}}", fqn.hash)?;
      }
      for (fqn, (_, hits)) in &file.functions {
        writeln!(f, "FNDA:{hits},{fqn}.{{{}}}", fqn.hash)?;
      }
      writeln!(f, "FNF:{}", file.functions.len())?;
      writeln!(f, "FNH:{}", file.functions.values().filter(|(_, h)| *h > 0).count())?;
      for (line, (then, otherwise)) in &file.branches {
        writeln!(f, "BRDA:{line},{line},0,{then}")?;
        writeln!(f, "BRDA:{line},{line},1,{otherwise}")?;
      }
      writeln!(f, "BRF:{}", file.branches.len() * 2)?;
      writeln!(f, "BRH:{}", file.branches.values().filter(|(t, e)| t + e > 0).count())?;
      for (line, hits) in &file.lines {
        writeln!(f, "DA:{line},{hits}")?;
      }
      writeln!(f, "LF:{}", file.lines.len())?;
      writeln!(f, "LH:{}", file.lines.values().filter(|h| **h > 0).count())?;
      writeln!(f, "end_of_record")?;
    }
    Ok(())
  }
}

/// The session's report, which the machine ticks as it evaluates.
#[derive(Default)]
pub(crate) struct Collector(RefCell<LcovReport>);

impl Collector {
  /// `checkOrCreateFileReport`: starts an empty report for `path` unless
  /// it has one.
  pub(crate) fn loading(&self, path: &str) {
    self.0.borrow_mut().files.entry(SourceName::new(path)).or_default();
  }

  pub(crate) fn report(&self) -> LcovReport {
    self.0.borrow().clone()
  }

  /// The report so far, which starts over from here.
  pub(crate) fn take(&self) -> LcovReport {
    std::mem::take(&mut *self.0.borrow_mut())
  }
}

impl Coverage for Collector {
  fn expr(&self, span: &Span) {
    if let Some(file) = self.0.borrow_mut().file(span) {
      *file.lines.entry(span.start.line).or_default() += 1;
    }
  }

  fn branch(&self, span: &Span, taken: bool) {
    if let Some(file) = self.0.borrow_mut().file(span) {
      let b = file.branches.entry(span.start.line).or_default();
      if taken {
        b.0 += 1;
      } else {
        b.1 += 1;
      }
    }
  }

  fn function(&self, fqn: &FullyQualifiedName, def: &Span) {
    if let Some(file) = self.0.borrow_mut().file(def)
      && let Some((_, hits)) = file.functions.get_mut(fqn)
    {
      *hits += 1;
    }
  }

  fn module(&self, module: &Module) {
    self.0.borrow_mut().add_module(module);
  }
}

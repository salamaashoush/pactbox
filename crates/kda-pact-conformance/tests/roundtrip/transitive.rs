//! The reference's `TransitiveDependencyTests`: modules generated with a
//! known dependency closure, where each definition refers to definitions
//! generated before it and so depends on them and on all they depend on.
//! A deployed module stores the definitions of other modules its own reach,
//! which must be exactly that closure, pinned at each module's hash.
//!
//! The reference builds its modules as terms and calls the dependency walk
//! directly; ours is reached by deploying them, so they are generated as
//! source: zero-argument defuns, defcaps and defpacts whose bodies refer to
//! earlier ones (Pact rejects recursive definitions) under every form the
//! walk descends into.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use kda_pact_db::{MemoryDb, WriteSemantics};
use kda_pact_ir::Locations;
use kda_pact_value::{Hash, ModuleName};
use kda_pact_vm::{Machine, TxEnv};

use crate::generate::Gen;
use crate::run;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
  Defun,
  Cap,
  Pact,
}

/// A definition that can be referred to: its module, its name and kind,
/// and every definition it depends on, transitively.
struct Known {
  module: String,
  name: String,
  kind: Kind,
  deps: BTreeSet<(String, String)>,
}

struct DepGen<'a> {
  g: &'a mut Gen,
  known: &'a [Known],
  /// The module being generated, whose members are referred to unqualified.
  module: &'a str,
  /// Whether the definition is a defcap, where a capability is composed
  /// rather than acquired.
  in_cap: bool,
  /// What the definition being generated refers to, with their
  /// dependencies.
  deps: BTreeSet<(String, String)>,
}

impl DepGen<'_> {
  /// A reference to a known definition, recording it and its closure.
  fn reference(&mut self) -> String {
    let k = &self.known[self.g.below(self.known.len())];
    self.deps.insert((k.module.clone(), k.name.clone()));
    self.deps.extend(k.deps.iter().cloned());
    let name = if k.module == self.module {
      k.name.clone()
    } else {
      format!("{}.{}", k.module, k.name)
    };
    match k.kind {
      Kind::Defun | Kind::Pact => format!("({name})"),
      Kind::Cap if self.in_cap => format!("(compose-capability ({name}))"),
      Kind::Cap => format!("(with-capability ({name}) 1)"),
    }
  }

  fn term(&mut self, depth: u32) -> String {
    let leaves = if self.known.is_empty() { 2 } else { 3 };
    let pick = if depth == 0 {
      self.g.below(leaves)
    } else {
      self.g.below(leaves + 11)
    };
    match pick {
      0 => "1".into(),
      1 => "true".into(),
      2 if !self.known.is_empty() => self.reference(),
      _ => {
        let d = depth - 1;
        match self.g.below(11) {
          0 => format!("(lambda (x) {})", self.term(d)),
          1 => format!("(let ((x {})) {})", self.term(d), self.term(d)),
          2 => format!("(if {} {} {})", self.term(d), self.term(d), self.term(d)),
          3 => format!("(and {} {})", self.term(d), self.term(d)),
          4 => format!("(or {} {})", self.term(d), self.term(d)),
          5 => format!("(enforce {} \"m\")", self.term(d)),
          6 => {
            let items: Vec<String> = (0..self.g.constant(0, 4)).map(|_| self.term(d)).collect();
            format!("(enforce-one \"m\" [{}])", items.join(" "))
          },
          7 => format!("(try {} {})", self.term(d), self.term(d)),
          8 => {
            let items: Vec<String> = (0..self.g.constant(0, 4)).map(|_| self.term(d)).collect();
            format!("[{}]", items.join(" "))
          },
          9 => format!("{{ \"a\": {}, \"b\": {} }}", self.term(d), self.term(d)),
          _ => format!("(do {} {})", self.term(d), self.term(d)),
        }
      },
    }
  }
}

/// A module of one to fifteen definitions, each referring to definitions
/// of earlier modules and earlier ones of its own. Returns its source and
/// the closure the reference expects: every dependency of its definitions
/// in another module.
fn module(g: &mut Gen, index: usize, known: &mut Vec<Known>) -> (String, BTreeSet<(String, String)>) {
  let module = format!("m{index}");
  let mut source = format!("(module {module} GOV (defcap GOV () true)\n");
  let first_own = known.len();
  for i in 0..g.constant(1, 15) {
    let kind = [Kind::Defun, Kind::Cap, Kind::Pact][g.below(3)];
    let name = format!("d{i}");
    let mut dg = DepGen {
      g: &mut *g,
      known,
      module: &module,
      in_cap: kind == Kind::Cap,
      deps: BTreeSet::new(),
    };
    let def = match kind {
      Kind::Defun => format!("(defun {name} () {})", dg.term(3)),
      Kind::Cap => {
        let meta = if dg.g.bool() { "@event " } else { "" };
        format!("(defcap {name} () {meta}{})", dg.term(3))
      },
      Kind::Pact => {
        let steps = dg.g.constant(1, 5);
        let mut text = format!("(defpact {name} ()");
        for s in 0..steps {
          if s + 1 < steps && dg.g.bool() {
            let _ = write!(text, " (step-with-rollback {} {})", dg.term(2), dg.term(2));
          } else {
            let _ = write!(text, " (step {})", dg.term(2));
          }
        }
        text.push(')');
        text
      },
    };
    let deps = dg.deps;
    source.push_str(&def);
    source.push('\n');
    known.push(Known {
      module: module.clone(),
      name,
      kind,
      deps,
    });
  }
  source.push(')');
  let expected = known[first_own..]
    .iter()
    .flat_map(|k| k.deps.iter().cloned())
    .filter(|(m, _)| *m != module)
    .collect();
  (source, expected)
}

#[test]
fn transitive_dependencies_of_generated_modules() {
  run("TransitiveDependencies", |g| {
    let mut machine = Machine::new(
      Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Line)),
      TxEnv::new(Hash(Vec::new().into())),
    );
    let mut known = Vec::new();
    let mut hashes = BTreeMap::new();
    for index in 0..g.constant(1, 10) {
      let (source, expected) = module(g, index, &mut known);
      let result = machine.exec(&source);
      assert!(result.result.is_ok(), "{source}\n{:?}", result.result.map(|_| ()));
      let name = ModuleName::new(format!("m{index}"), None);
      let (stored, _) = machine.db_mut().read_module(&name).unwrap().unwrap();
      hashes.insert(format!("m{index}"), stored.hash().clone());
      let found: BTreeSet<(String, String)> = stored
        .deps
        .keys()
        .map(|f| (f.module.to_string(), f.name.to_string()))
        .collect();
      assert_eq!(found, expected, "{source}");
      for f in stored.deps.keys() {
        assert_eq!(Some(&f.hash), hashes.get(&f.module.to_string()), "{f}");
      }
    }
  });
}

//! `pact test --watch`: runs the tests, then again whenever a script or a
//! file one loaded changes, running only the scripts that change touches.
//! Polls modification times, so it needs no file-system events.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

use super::{Plan, TestArgs};
use crate::style::Style;

const POLL: Duration = Duration::from_millis(300);

fn canonical(p: &Path) -> PathBuf {
  p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

fn stamp(p: &Path) -> Option<SystemTime> {
  std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// The scripts a change to `changed` touches: those changed, those that
/// loaded a changed file, and those never run.
pub(super) fn affected(
  scripts: &[PathBuf],
  loads: &BTreeMap<PathBuf, BTreeSet<PathBuf>>,
  changed: &BTreeSet<PathBuf>,
) -> Vec<PathBuf> {
  scripts
    .iter()
    .filter(|s| {
      let c = canonical(s);
      changed.contains(&c) || loads.get(&c).is_none_or(|l| !l.is_disjoint(changed))
    })
    .cloned()
    .collect()
}

pub(super) fn run(args: &TestArgs, first: Plan, style: Style) -> ExitCode {
  let mut plan = first;
  let mut loads: BTreeMap<PathBuf, BTreeSet<PathBuf>> = BTreeMap::new();
  loop {
    let (_, run) = super::execute(args, &plan, style);
    for r in &run.files {
      let mut files: BTreeSet<PathBuf> = r.loaded.iter().map(|l| canonical(Path::new(l))).collect();
      files.insert(canonical(&r.path));
      loads.insert(canonical(&r.path), files);
    }
    crate::outln!("{}", style.dim("\nWatching for changes; Ctrl-C stops."));
    let watched = |scripts: &[PathBuf]| -> BTreeMap<PathBuf, Option<SystemTime>> {
      scripts
        .iter()
        .map(|s| canonical(s))
        .chain(loads.values().flatten().cloned())
        .map(|p| {
          let t = stamp(&p);
          (p, t)
        })
        .collect()
    };
    let paths = |p: &Plan| -> Vec<PathBuf> { p.scripts.iter().map(|s| s.path.clone()).collect() };
    let before = watched(&paths(&plan));
    plan = loop {
      std::thread::sleep(POLL);
      let full = match super::plan(args) {
        Ok(p) => p,
        Err(e) => {
          eprintln!("pact: {e}");
          continue;
        },
      };
      let now = watched(&paths(&full));
      let changed: BTreeSet<PathBuf> = now
        .iter()
        .filter(|(p, t)| before.get(*p) != Some(t))
        .map(|(p, _)| p.clone())
        .collect();
      if changed.is_empty() {
        continue;
      }
      let rerun = affected(&paths(&full), &loads, &changed);
      if rerun.is_empty() {
        continue;
      }
      break Plan {
        scripts: full.scripts.into_iter().filter(|s| rerun.contains(&s.path)).collect(),
        selected: full.selected,
      };
    };
    crate::outln!();
  }
}

#[cfg(test)]
mod tests {
  use std::collections::{BTreeMap, BTreeSet};
  use std::path::PathBuf;

  use super::affected;

  #[test]
  fn a_change_reruns_the_scripts_that_loaded_it() {
    let p = |s: &str| PathBuf::from(format!("/nonexistent-watch/{s}"));
    let loads = BTreeMap::from([
      (p("a.repl"), BTreeSet::from([p("a.repl"), p("lib.pact")])),
      (p("b.repl"), BTreeSet::from([p("b.repl")])),
    ]);
    let scripts = [p("a.repl"), p("b.repl"), p("new.repl")];
    assert_eq!(
      affected(&scripts, &loads, &BTreeSet::from([p("lib.pact")])),
      [p("a.repl"), p("new.repl")]
    );
    assert_eq!(
      affected(&scripts, &loads, &BTreeSet::from([p("b.repl")])),
      [p("b.repl"), p("new.repl")]
    );
  }
}

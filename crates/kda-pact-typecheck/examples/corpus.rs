//! Checks a corpus of Pact modules and reports what the checker rejects.
//!
//! ```text
//! cargo run -p kda-pact-typecheck --example corpus -- [-v] SPEC...
//! ```
//!
//! A SPEC is a `.pact` file or a directory of them; `NS=SPEC` selects the
//! namespace a non-literal `(namespace ...)` in those files means. Files
//! named `NS.module-N.pact`, as in the mainnet corpus, are loaded in
//! namespace `NS`; where a directory holds several versions `-N` of a
//! module, only the newest non-empty one is loaded. Files are lowered in
//! dependency order, retrying those whose dependencies are not loaded yet.

#[path = "../tests/support/mod.rs"]
mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kda_pact_typecheck::{Checker, Report};
use support::{Loaded, Loader};

struct File {
  path: PathBuf,
  namespace: Option<String>,
  text: String,
  /// Whether this is the newest version of its module, the one checked.
  newest: bool,
}

/// Directory entries named `module-N.pact` are versions deployed at block
/// height `N`; they are loaded oldest first so each version is lowered and
/// checked against the dependencies deployed before it, as on chain.
fn collect(spec: &str, out: &mut Vec<File>) {
  let (namespace, path) = match spec.split_once('=') {
    Some((ns, p)) => (Some(ns.to_owned()), p),
    None => (None, spec),
  };
  let path = Path::new(path);
  let mut paths = Vec::new();
  if path.is_dir() {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(path)
      .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
      .unwrap_or_default();
    entries.sort();
    paths.extend(
      entries
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "pact")),
    );
  } else {
    paths.push(path.to_path_buf());
  }
  let mut versions = Vec::new();
  let mut newest: BTreeMap<String, u64> = BTreeMap::new();
  for p in paths {
    let Ok(text) = std::fs::read_to_string(&p) else {
      continue;
    };
    if text.trim().is_empty() {
      continue;
    }
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
    let (module, version) = match stem.rsplit_once('-') {
      Some((m, n)) if n.parse::<u64>().is_ok() => (m.to_owned(), n.parse().unwrap_or(0)),
      _ => (stem.clone(), 0),
    };
    let top = newest.entry(module.clone()).or_insert(version);
    *top = (*top).max(version);
    let from_name = stem.split_once('.').map(|(ns, _)| ns.to_owned());
    versions.push((version, module, p, text, from_name));
  }
  versions.sort_by_key(|v| v.0);
  for (version, module, path, text, from_name) in versions {
    out.push(File {
      namespace: namespace.clone().or(from_name),
      newest: newest.get(&module) == Some(&version),
      path,
      text,
    });
  }
}

#[derive(Default)]
struct Tally {
  modules: usize,
  rejected: usize,
  diagnostics: usize,
  kinds: BTreeMap<String, usize>,
}

impl Tally {
  fn record(&mut self, report: &Report, file: &str, verbose: bool) {
    self.modules += 1;
    if report.is_ok() {
      if verbose {
        println!("ok {}", report.module);
      }
      return;
    }
    self.rejected += 1;
    self.diagnostics += report.diagnostics.len();
    println!("{} ({file}): {} diagnostics", report.module, report.diagnostics.len());
    for d in &report.diagnostics {
      let kind: String = d.message.split(['\'', '{', '[']).next().unwrap_or_default().to_owned();
      *self.kinds.entry(kind).or_default() += 1;
      if verbose {
        println!("  {}:{}: {}", d.span.start.line + 1, d.span.start.col, d.message);
      }
    }
  }
}

fn main() {
  let mut verbose = false;
  let mut files = Vec::new();
  for arg in std::env::args().skip(1) {
    if arg == "-v" {
      verbose = true;
    } else {
      collect(&arg, &mut files);
    }
  }
  let mut loader = Loader::default();
  let mut tally = Tally::default();
  let mut waiting: Vec<&File> = files.iter().collect();
  let mut failures = BTreeMap::new();
  loop {
    let before = waiting.len();
    let mut still = Vec::new();
    for f in waiting {
      let name = f.path.display().to_string();
      match loader.load(&name, &f.text, f.namespace.as_deref()) {
        Ok(items) => {
          failures.remove(&name);
          if f.newest {
            for item in items {
              // Lowering leaves module hashes as placeholders, so versions
              // share them: a fresh checker keeps their types apart.
              let mut checker = Checker::new(&loader);
              let report = match item {
                Loaded::Module(m) => checker.check_module(&m),
                Loaded::Interface(i) => checker.check_interface(&i),
              };
              tally.record(&report, &name, verbose);
            }
          }
        },
        Err(e) => {
          failures.insert(name, e);
          still.push(f);
        },
      }
    }
    waiting = still;
    if waiting.is_empty() || waiting.len() == before {
      break;
    }
  }
  let Tally {
    modules,
    rejected,
    diagnostics,
    kinds,
  } = tally;
  println!();
  for (name, e) in &failures {
    println!("not loaded: {name}: {e}");
  }
  println!();
  for (kind, n) in &kinds {
    println!("{n:6} {kind}");
  }
  println!(
    "\n{modules} modules and interfaces checked, {rejected} rejected ({diagnostics} diagnostics); {} files not loaded",
    failures.len()
  );
}

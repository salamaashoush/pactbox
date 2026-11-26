//! Verifies every module with `@model` annotations in a `pact-corpus`
//! checkout and tallies the verdicts.
//!
//! `cargo run --release -p kda-pact-verify --example corpus -- <pact-corpus> [prelude.pact ...] [--timeout ms] [--show file] [--reports dir] [--smt-dir dir] [--solver z3|cvc5]`
//!
//! Each chain's `latest` modules are loaded into one in-memory database,
//! in whatever order their dependencies allow; the prelude files (the coin
//! contract and the interfaces it implements, whose sources the corpus
//! lacks) are loaded first. Keysets and namespaces the modules name are
//! defined as they are needed. Prints one line per module, then totals.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kda_pact_db::{MemoryDb, StoredModule, WriteSemantics};
use kda_pact_ir::{Locations, SourceName};
use kda_pact_syntax::Entry;
use kda_pact_value::{Field, Guard, Hash, KeySet, KeySetPredicate, ModuleName, NamespaceName, Object, PactValue, Text};
use kda_pact_verify::{ModuleSource, Replay, SolverConfig, Verdict, VerifyOptions, VerifyReport, verify_module};
use kda_pact_vm::{Machine, TxEnv};

struct Loaded(RefCell<Machine>);

/// Stored modules, by name.
struct Snapshot(BTreeMap<ModuleName, Arc<StoredModule>>);

impl ModuleSource for Snapshot {
  fn stored(&self, name: &ModuleName) -> Option<Arc<StoredModule>> {
    self.0.get(name).cloned()
  }

  fn names(&self) -> Vec<ModuleName> {
    self.0.keys().cloned().collect()
  }
}

impl ModuleSource for Loaded {
  fn stored(&self, name: &ModuleName) -> Option<Arc<StoredModule>> {
    self
      .0
      .borrow_mut()
      .db_mut()
      .read_module(name)
      .ok()
      .flatten()
      .map(|(m, _)| m)
  }

  fn names(&self) -> Vec<ModuleName> {
    self.0.borrow_mut().db_mut().module_names().unwrap_or_default()
  }
}

fn machine() -> Machine {
  let mut env = TxEnv::new(Hash(Arc::from(&[][..])));
  let admin = PactValue::Guard(Arc::new(Guard::KeySet(KeySet {
    keys: std::iter::once(Text::from("admin")).collect(),
    predicate: KeySetPredicate::KeysAll,
  })));
  env.data = PactValue::Object(Arc::new(Object::from_fields([(Field(Text::from("ks")), admin)])));
  env.signers.insert(Text::from("admin"), Vec::new());
  Machine::new(Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)), env)
}

fn run(m: &mut Machine, name: &str, code: &str) -> Result<(), String> {
  m.run_source(&SourceName::new(name), code, Entry::Repl)
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// The namespace a corpus file name puts its module in: `ns.name-height`.
fn namespace(file: &Path) -> Option<String> {
  let stem = file.file_stem()?.to_str()?;
  let (qualified, _) = stem.rsplit_once('-')?;
  qualified.split_once('.').map(|(ns, _)| ns.to_owned())
}

fn module_name(file: &Path) -> Option<ModuleName> {
  let stem = file.file_stem()?.to_str()?;
  let (qualified, _) = stem.rsplit_once('-')?;
  Some(match qualified.split_once('.') {
    Some((ns, n)) => ModuleName::new(n, Some(NamespaceName(Text::from(ns)))),
    None => ModuleName::new(qualified, None),
  })
}

/// Loads a module, defining the keysets and namespace it needs; `Err`
/// with the last error when it cannot.
fn load(m: &mut Machine, file: &Path, code: &str) -> Result<(), String> {
  let name = file.display().to_string();
  let ns = namespace(file);
  if let Some(ns) = &ns {
    let _ = run(
      m,
      "ns",
      &format!("(define-namespace '{ns} (read-keyset \"ks\") (read-keyset \"ks\"))"),
    );
  }
  let mut last = String::new();
  for _ in 0..4 {
    // The namespace is its own form, so the module's lines are the file's.
    if let Some(ns) = &ns {
      let _ = run(m, "ns", &format!("(namespace '{ns})"));
    }
    let r = run(m, &name, code);
    let _ = run(m, "reset", "(namespace \"\")");
    match r {
      Ok(()) => return Ok(()),
      Err(e) => {
        let Some(ks) = missing_keyset(&e) else { return Err(e) };
        if e == last {
          return Err(e);
        }
        let _ = run(m, "keyset", &format!("(define-keyset \"{ks}\" (read-keyset \"ks\"))"));
        last = e;
      },
    }
  }
  Err(last)
}

fn missing_keyset(e: &str) -> Option<String> {
  let rest = e
    .split("No such keyset: ")
    .nth(1)
    .or_else(|| e.split("keyset not found: ").nth(1))?;
  let ks: String = rest
    .trim_start_matches(['\'', '"'])
    .chars()
    .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'')
    .collect();
  (!ks.is_empty()).then_some(ks)
}

#[derive(Default)]
struct Totals {
  files: usize,
  load_errors: usize,
  modules: usize,
  failed: usize,
  checks: BTreeMap<&'static str, usize>,
  reasons: BTreeMap<String, usize>,
  time: Duration,
  slowest: Vec<(Duration, String)>,
}

fn label(v: &Verdict) -> &'static str {
  match v {
    Verdict::Verified => "verified",
    Verdict::Falsified {
      replay: Replay::Confirmed,
    } => "falsified (replayed)",
    Verdict::Falsified {
      replay: Replay::Diverged(_),
    } => "falsified (did not replay)",
    Verdict::Falsified {
      replay: Replay::Skipped,
    } => "falsified",
    Verdict::Vacuous => "vacuous",
    Verdict::InvalidProperty => "invalid property",
    Verdict::Unknown(_) => "unknown",
    Verdict::Unsupported(_) => "unsupported",
  }
}

/// The construct an unsupported verdict names, without the location.
fn reason(v: &Verdict) -> Option<String> {
  match v {
    Verdict::Unsupported(r) | Verdict::Unknown(r) => Some(r.split(" (at ").next().unwrap_or(r).to_owned()),
    Verdict::Falsified {
      replay: Replay::Diverged(r),
    } => Some(format!("replay: {r}")),
    _ => None,
  }
}

/// What to print besides the tallies.
struct Output<'a> {
  /// Prints the report of each file whose path contains this.
  show: Option<&'a str>,
  /// Writes every report into this directory, as `<file>.txt`.
  reports: Option<&'a Path>,
}

fn chain(dir: &Path, prelude: &[(PathBuf, String)], options: &VerifyOptions, out: &Output<'_>, totals: &mut Totals) {
  let mut m = machine();
  let _ = run(&mut m, "ks", "(define-keyset 'ks (read-keyset \"ks\"))");
  for (p, code) in prelude {
    if let Err(e) = load(&mut m, p, code) {
      eprintln!("prelude {}: {e}", p.display());
    }
  }
  let mut files: Vec<(PathBuf, String)> = std::fs::read_dir(dir)
    .map(|rd| {
      rd.filter_map(Result::ok)
        .map(|e| e.path())
        .filter_map(|p| std::fs::read_to_string(&p).ok().map(|c| (p, c)))
        .filter(|(_, c)| !c.trim().is_empty())
        .collect()
    })
    .unwrap_or_default();
  files.sort();
  let mut pending = files.clone();
  let mut errors: BTreeMap<PathBuf, String> = BTreeMap::new();
  loop {
    let before = pending.len();
    let mut next = Vec::new();
    for (p, code) in pending {
      match load(&mut m, &p, &code) {
        Ok(()) => {
          errors.remove(&p);
        },
        Err(e) => {
          errors.insert(p.clone(), e);
          next.push((p, code));
        },
      }
    }
    pending = next;
    if pending.is_empty() || pending.len() == before {
      break;
    }
  }
  let loaded = Loaded(RefCell::new(m));
  // The loaded modules, shared by threads verifying several at once.
  let snapshot = Snapshot(
    loaded
      .names()
      .into_iter()
      .filter_map(|n| loaded.stored(&n).map(|s| (n, s)))
      .collect(),
  );
  let mut targets = Vec::new();
  for (p, code) in &files {
    if !code.contains("@model") {
      continue;
    }
    totals.files += 1;
    if let Some(e) = errors.get(p) {
      totals.load_errors += 1;
      println!("{}\tload-error\t{}", p.display(), e.lines().next().unwrap_or_default());
      continue;
    }
    if let Some(name) = module_name(p) {
      targets.push((p.clone(), name));
    }
  }
  let next = AtomicUsize::new(0);
  let done: Mutex<Vec<(usize, Duration, VerifyReport)>> = Mutex::new(Vec::new());
  let workers = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
  std::thread::scope(|scope| {
    for _ in 0..workers {
      scope.spawn(|| {
        loop {
          let i = next.fetch_add(1, Ordering::Relaxed);
          let Some((_, name)) = targets.get(i) else { break };
          let start = Instant::now();
          let report = verify_module(name, &snapshot, options);
          if let Ok(mut d) = done.lock() {
            d.push((i, start.elapsed(), report));
          }
        }
      });
    }
  });
  let mut done = done.into_inner().unwrap_or_default();
  done.sort_by_key(|(i, ..)| *i);
  for (i, took, report) in done {
    let p = &targets[i].0;
    tally(p, took, &report, out, totals);
  }
}

fn tally(p: &Path, took: Duration, report: &VerifyReport, out: &Output<'_>, totals: &mut Totals) {
  totals.modules += 1;
  totals.time += took;
  totals.slowest.push((took, p.display().to_string()));
  if report.failed() {
    totals.failed += 1;
  }
  let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
  for c in &report.checks {
    *counts.entry(label(&c.verdict)).or_default() += 1;
    *totals.checks.entry(label(&c.verdict)).or_default() += 1;
    if let Some(r) = reason(&c.verdict) {
      *totals.reasons.entry(r).or_default() += 1;
    }
  }
  let module_failures = report.lines.iter().filter(|l| l.span.is_none()).count();
  if module_failures > 0 {
    *totals.checks.entry("module failure").or_default() += 1;
    for l in report.lines.iter().filter(|l| l.span.is_none()) {
      let first = l.text.lines().next().unwrap_or_default();
      let key = first
        .split(": could not parse")
        .nth(1)
        .map_or(first, |r| r.rsplit(": ").next().unwrap_or(r));
      *totals.reasons.entry(format!("module: {key}")).or_default() += 1;
    }
  }
  if out.show.is_some_and(|s| p.display().to_string().contains(s)) {
    println!("{}", report.render());
  }
  if let (Some(dir), Some(file)) = (out.reports, p.file_name()) {
    let chain = p
      .parent()
      .and_then(Path::parent)
      .and_then(Path::file_name)
      .map(|c| c.to_string_lossy().into_owned())
      .unwrap_or_default();
    let _ = std::fs::write(
      dir.join(format!("{chain}-{}.txt", file.to_string_lossy())),
      report.render(),
    );
  }
  println!(
    "{}\t{}\t{:.2}s\t{counts:?}",
    p.display(),
    if report.failed() { "failed" } else { "succeeded" },
    took.as_secs_f64()
  );
}

fn main() {
  let mut args = std::env::args().skip(1);
  let Some(root) = args.next() else {
    eprintln!("usage: corpus <pact-corpus> [prelude.pact ...] [--timeout ms]");
    std::process::exit(2);
  };
  let mut prelude = Vec::new();
  let mut show = None;
  let mut reports = None;
  let mut smt_dir = None;
  let mut solver = SolverConfig::z3();
  solver.timeout_ms = 10_000;
  while let Some(a) = args.next() {
    if a == "--reports" {
      reports = args.next().map(PathBuf::from);
      if let Some(d) = &reports {
        let _ = std::fs::create_dir_all(d);
      }
      continue;
    }
    if a == "--solver" {
      if args.next().as_deref() == Some("cvc5") {
        let timeout = solver.timeout_ms;
        solver = SolverConfig::cvc5();
        solver.timeout_ms = timeout;
      }
      continue;
    }
    if a == "--smt-dir" {
      smt_dir = args.next().map(PathBuf::from);
      continue;
    }
    if a == "--show" {
      show = args.next();
      continue;
    }
    if a == "--timeout" {
      solver.timeout_ms = args.next().and_then(|t| t.parse().ok()).unwrap_or(10_000);
      continue;
    }
    let p = PathBuf::from(a);
    if let Ok(code) = std::fs::read_to_string(&p) {
      prelude.push((p, code));
    }
  }
  let options = VerifyOptions {
    solver,
    smt_dir,
    replay: true,
  };
  let mut chains: Vec<PathBuf> = std::fs::read_dir(&root)
    .map(|rd| {
      rd.filter_map(Result::ok)
        .map(|e| e.path().join("latest"))
        .filter(|p| p.is_dir())
        .collect()
    })
    .unwrap_or_default();
  chains.sort();
  let mut totals = Totals::default();
  for c in &chains {
    let out = Output {
      show: show.as_deref(),
      reports: reports.as_deref(),
    };
    chain(c, &prelude, &options, &out, &mut totals);
  }
  totals.slowest.sort();
  println!("\nfiles with @model: {}", totals.files);
  println!("load errors: {}", totals.load_errors);
  println!(
    "modules verified: {} ({} with a failure)",
    totals.modules, totals.failed
  );
  let per = totals.time / u32::try_from(totals.modules.max(1)).unwrap_or(u32::MAX);
  println!(
    "time: {:.1}s total, {:.3}s per module",
    totals.time.as_secs_f64(),
    per.as_secs_f64()
  );
  if let Some((t, f)) = totals.slowest.last() {
    println!("slowest: {:.2}s {f}", t.as_secs_f64());
  }
  println!("checks:");
  for (k, v) in &totals.checks {
    println!("  {k}: {v}");
  }
  println!("reasons:");
  let mut reasons: Vec<_> = totals.reasons.into_iter().collect();
  reasons.sort_by_key(|r| std::cmp::Reverse(r.1));
  for (k, v) in reasons {
    println!("  {v}\t{k}");
  }
}

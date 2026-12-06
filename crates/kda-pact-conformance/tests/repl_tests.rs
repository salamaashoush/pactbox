//! The reference's REPL-driven suites, run on its own data:
//! `ReplTests.hs` over every top-level script of `pact-tests/pact-tests`,
//! on the in-memory database and on SQLite, and `LegacySerialiseTests.hs`
//! over the Pact 4 module rows of `pact-tests/legacy-serial-tests`.
//!
//! A script passes as `runReplTest'` decides: it runs without an uncaught
//! error, every result it records passed, and every module it leaves in
//! the database hashes the same after a round trip through the REPL's
//! stored encoding (the reference checks that REPL natives cannot perturb
//! a module's hash).
//!
//! The scripts below the top level, which that suite never runs, are
//! checked against what the reference binary prints for them.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use kda_pact_db::{PactDb, StoredModule};
use kda_pact_db_sqlite::SqliteDb;
use kda_pact_ir::{Locations, ModuleData};
use kda_pact_repl::files::Files;
use kda_pact_repl::{Capture, Channel, Database, Discard, InMemory, Repl, ReplConfig, ReplError};

#[derive(Debug)]
struct SqliteInMemory;

impl Database for SqliteInMemory {
  fn open(&self) -> Box<dyn PactDb> {
    match SqliteDb::open_in_memory(Locations::Span) {
      Ok(db) => Box::new(db),
      Err(e) => panic!("SQLite cannot open an in-memory database: {e:?}"),
    }
  }
}

/// One script to run: its label, its path, the database it runs on and
/// the module rows written into that database first.
struct Case {
  label: String,
  /// The directory the script is run from, as `ReplSourceDir`.
  dir: PathBuf,
  /// The script's name in `dir`, as the reference loads it: module
  /// locations carry it into storage, so the gas `use` charges for reading
  /// a module back depends on its length.
  script: String,
  database: Arc<dyn Database>,
  rows: Arc<Vec<Vec<u8>>>,
}

/// Why `case` fails the reference's criteria, if it does.
fn run(case: &Case) -> Result<(), String> {
  let config = ReplConfig {
    database: case.database.clone(),
    files: Arc::new(InDir(case.dir.clone())),
    ..ReplConfig::default()
  };
  let mut repl = Repl::new(config, Discard);
  for row in case.rows.iter() {
    match repl.write_module_row(row) {
      Ok(Some(_)) => {},
      Ok(None) => return Err("a module row does not decode".into()),
      Err(e) => return Err(format!("writing a module row: {e:?}")),
    }
  }
  repl.load(&case.script).map_err(|e| e.to_string())?;
  let failures: Vec<String> = repl.failures().iter().map(ToString::to_string).collect();
  if !failures.is_empty() {
    return Err(failures.join("\n"));
  }
  let modules = repl.stored_modules().map_err(|e| format!("{e:?}"))?;
  for (name, stored) in modules {
    let ModuleData::Module(module) = &stored.module else {
      continue;
    };
    let again = StoredModule::decode(&stored.encode(Locations::Span), Locations::Span)
      .ok_or_else(|| format!("{name}: its stored row does not decode"))?;
    let ModuleData::Module(again) = &again.module else {
      return Err(format!("{name}: its stored row decodes as an interface"));
    };
    let (before, after) = (
      kda_pact_ir::hash::module_hash(module.as_ref()),
      kda_pact_ir::hash::module_hash(again.as_ref()),
    );
    if before != after {
      return Err(format!(
        "{name}: hash {before} becomes {after} through the stored encoding"
      ));
    }
  }
  Ok(())
}

/// Disk, with relative paths read from a directory of their own.
#[derive(Debug)]
struct InDir(PathBuf);

impl Files for InDir {
  fn read(&self, path: &str) -> std::io::Result<String> {
    std::fs::read_to_string(self.0.join(path))
  }
}

/// The name of `path` in its directory.
fn file_name(path: &Path) -> String {
  path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Every entry of `dir`, sorted.
fn entries(dir: &Path) -> Vec<PathBuf> {
  let read = match std::fs::read_dir(dir) {
    Ok(r) => r,
    Err(e) => panic!("{}: {e}", dir.display()),
  };
  let mut out: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
  out.sort();
  out
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
  path
    .extension()
    .is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn files_with(dir: &Path, extensions: &[&str]) -> Vec<PathBuf> {
  entries(dir)
    .into_iter()
    .filter(|p| p.is_file() && has_extension(p, extensions))
    .collect()
}

/// Runs the cases on as many threads as there are cores and fails with
/// every failure at once.
fn run_all(cases: &[Case]) {
  let jobs = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
  let next = AtomicUsize::new(0);
  let failures = Mutex::new(Vec::new());
  std::thread::scope(|scope| {
    for _ in 0..jobs {
      scope.spawn(|| {
        while let Some(case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
          if let Err(why) = kda_pact_syntax::stack::grow(|| run(case)) {
            failures
              .lock()
              .unwrap_or_else(PoisonError::into_inner)
              .push(format!("{}: {why}", case.label));
          }
        }
      });
    }
  });
  let failures = failures.into_inner().unwrap_or_else(PoisonError::into_inner);
  assert!(
    failures.is_empty(),
    "{} of {} failed:\n{}",
    failures.len(),
    cases.len(),
    failures.join("\n\n")
  );
}

#[test]
fn repl_tests() {
  let Some(dir) = kda_pact_conformance::pact_tests("repl_tests") else {
    return;
  };
  let dir = dir.join("pact-tests");
  let files = files_with(&dir, &["repl", "pact"]);
  assert!(files.len() >= 62, "{} scripts in {}", files.len(), dir.display());
  let none = Arc::new(Vec::new());
  let backends: [(&str, Arc<dyn Database>); 2] =
    [("in-memory", Arc::new(InMemory)), ("sqlite", Arc::new(SqliteInMemory))];
  let mut cases = Vec::new();
  for (backend, database) in backends {
    for f in &files {
      cases.push(Case {
        label: format!("{} ({backend})", file_name(f)),
        dir: dir.clone(),
        script: file_name(f),
        database: database.clone(),
        rows: none.clone(),
      });
    }
  }
  run_all(&cases);
}

/// `LegacySerialiseTests.hs`: each directory holds Pact 4 `SYS:Modules`
/// rows in JSON and scripts that use them; the rows are written into the
/// database, read with the reference's legacy translation, before each
/// script runs.
#[test]
fn legacy_serial_tests() {
  let Some(dir) = kda_pact_conformance::pact_tests("legacy_serial_tests") else {
    return;
  };
  let dir = dir.join("legacy-serial-tests");
  let dirs: Vec<PathBuf> = entries(&dir).into_iter().filter(|p| p.is_dir()).collect();
  assert_eq!(dirs.len(), 3, "{dirs:?}");
  let mut cases = Vec::new();
  for d in &dirs {
    let rows: Vec<Vec<u8>> = files_with(d, &["json"])
      .iter()
      .map(|f| std::fs::read(f).unwrap())
      .collect();
    let rows = Arc::new(rows);
    for script in files_with(d, &["repl"]) {
      cases.push(Case {
        label: script.strip_prefix(&dir).unwrap_or(&script).display().to_string(),
        dir: d.clone(),
        script: file_name(&script),
        database: Arc::new(InMemory),
        rows: rows.clone(),
      });
    }
  }
  assert_eq!(cases.len(), 3);
  run_all(&cases);
}

/// Disk, but with every `(typecheck "...")` form removed from `.repl`
/// files, as `oracle/nested_scripts.py` removed them before recording.
#[derive(Debug)]
struct WithoutTypecheck;

impl Files for WithoutTypecheck {
  fn read(&self, path: &str) -> std::io::Result<String> {
    let text = std::fs::read_to_string(path)?;
    Ok(if has_extension(Path::new(path), &["repl"]) {
      strip_typecheck(&text)
    } else {
      text
    })
  }
}

/// Removes each match of `\(typecheck "[^"]*"\)`.
fn strip_typecheck(text: &str) -> String {
  const OPEN: &str = "(typecheck \"";
  let mut out = String::with_capacity(text.len());
  let mut rest = text;
  while let Some(at) = rest.find(OPEN) {
    let after = &rest[at + OPEN.len()..];
    match after.find('"') {
      Some(close) if after[close + 1..].starts_with(')') => {
        out.push_str(&rest[..at]);
        rest = &after[close + 2..];
      },
      _ => {
        out.push_str(&rest[..=at]);
        rest = &rest[at + 1..];
      },
    }
  }
  out.push_str(rest);
  out
}

/// What `pact FILE` prints for `script` on stdout and on stderr, with
/// paths relative to the script's directory, as when run from there.
fn pact_file(script: &Path) -> (String, String) {
  let config = ReplConfig {
    files: Arc::new(WithoutTypecheck),
    ..ReplConfig::default()
  };
  let capture = Capture::default();
  let mut repl = Repl::new(config, capture.clone());
  let result = repl.run_file(&script.to_string_lossy());
  let mut stdout = String::new();
  for line in capture.texts(Channel::Print) {
    let _ = writeln!(stdout, "{line}");
  }
  let mut stderr = String::new();
  match result {
    Ok(()) => {
      let failures = repl.failures();
      if failures.is_empty() {
        stdout.push_str("Load successful\n");
      } else {
        for f in &failures {
          let _ = writeln!(stdout, "{f}");
        }
        stderr.push_str("Load failed\n");
      }
    },
    Err(e @ ReplError::Pact { .. }) => {
      let _ = write!(stderr, "{e}\nLoad failed\n");
    },
    Err(e) => {
      let _ = write!(stderr, "pact: {e}\n\n");
    },
  }
  let dir = format!("{}/", script.parent().unwrap_or(Path::new("")).display());
  (stdout.replace(&dir, ""), stderr.replace(&dir, ""))
}

fn collect_repl(dir: &Path, out: &mut Vec<PathBuf>) {
  for p in entries(dir) {
    if p.is_dir() {
      collect_repl(&p, out);
    } else if has_extension(&p, &["repl"]) {
      out.push(p);
    }
  }
}

/// The scripts below the top level of `pact-tests/pact-tests` against what
/// the reference binary prints for them (recorded by
/// `oracle/nested_scripts.py`): the same failed expectations with the same
/// messages, or the same uncaught error.
#[test]
fn nested_scripts() {
  let Some(dir) = kda_pact_conformance::pact_tests("nested_scripts") else {
    return;
  };
  let dir = dir.join("pact-tests");
  let recorded = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/nested-scripts");
  let mut scripts = Vec::new();
  for sub in entries(&dir).into_iter().filter(|p| p.is_dir()) {
    collect_repl(&sub, &mut scripts);
  }
  scripts.sort();
  assert_eq!(scripts.len(), 17, "{scripts:?}");
  let mut failures = Vec::new();
  for script in &scripts {
    let rel = script.strip_prefix(&dir).unwrap().to_string_lossy().replace('/', "__");
    let want_out = std::fs::read_to_string(recorded.join(format!("{rel}.stdout"))).unwrap();
    let want_err = std::fs::read_to_string(recorded.join(format!("{rel}.stderr"))).unwrap();
    let (stdout, stderr) = kda_pact_syntax::stack::grow(|| pact_file(script));
    if stdout != want_out || stderr != want_err {
      failures.push(format!(
        "{rel}\n--- reference stdout\n{want_out}--- ours\n{stdout}--- reference stderr\n{want_err}--- ours\n{stderr}"
      ));
    }
  }
  assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn typecheck_forms_are_removed_as_the_recorder_removes_them() {
  assert_eq!(
    strip_typecheck("(a) (typecheck \"m.x\")\n(typecheck 'q) (typecheck \"y\" ) (typecheck \"z\")"),
    "(a) \n(typecheck 'q) (typecheck \"y\" ) "
  );
}

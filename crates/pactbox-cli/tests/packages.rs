//! `pact add`, `remove`, `update` and `vendor` on a scratch project, with
//! `PACT_HOME` in the scratch directory so no user cache is touched.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
  let dir = std::env::temp_dir().join(format!("pactbox-cli-packages-{}-{name}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(dir.join("app")).unwrap_or_else(|e| panic!("{e}"));
  std::fs::write(
    dir.join("app/pact.toml"),
    "# the app\n[project]\nname = \"app\"\nnamespace = \"free\"\ncontracts = [\"pact/*.pact\"]\n",
  )
  .unwrap_or_else(|e| panic!("{e}"));
  dir
}

fn pact(dir: &Path, args: &[&str]) -> Output {
  Command::new(env!("CARGO_BIN_EXE_pact"))
    .args(args)
    .current_dir(dir.join("app"))
    .env("NO_COLOR", "1")
    .env("PACT_HOME", dir.join("home"))
    .output()
    .unwrap_or_else(|e| panic!("{e}"))
}

fn ok(out: &Output) -> String {
  assert!(
    out.status.success(),
    "{}{}",
    String::from_utf8_lossy(&out.stdout),
    String::from_utf8_lossy(&out.stderr)
  );
  String::from_utf8_lossy(&out.stdout).into_owned()
}

fn read(path: &Path) -> String {
  std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn util() -> String {
  std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../pactbox-network/packages/util"))
    .unwrap_or_else(|e| panic!("{e}"))
    .display()
    .to_string()
}

#[test]
fn add_and_remove_edit_the_manifest_and_pin_the_lock() {
  let dir = scratch("add");
  let util = util();
  let out = ok(&pact(&dir, &["add", "util", "--path", &util]));
  assert!(
    out.starts_with("Added util; the project now depends on:\n  kip 1.0.0 path+"),
    "{out}"
  );
  let manifest = read(&dir.join("app/pact.toml"));
  assert!(manifest.starts_with("# the app\n[project]\n"), "{manifest}");
  assert!(
    manifest.contains(&format!("[dependencies]\nutil = {{ path = \"{util}\" }}\n")),
    "{manifest}"
  );
  let lock = read(&dir.join("app/pact.lock"));
  assert!(
    lock.contains("name = \"kip\"") && lock.contains("name = \"util\"\nversion = \"1.0.0\""),
    "{lock}"
  );
  let out = ok(&pact(&dir, &["update"]));
  assert!(out.starts_with("Updated pact.lock:\n"), "{out}");
  assert_eq!(read(&dir.join("app/pact.lock")), lock);
  ok(&pact(&dir, &["remove", "util"]));
  assert!(!read(&dir.join("app/pact.toml")).contains("util ="));
  assert_eq!(
    read(&dir.join("app/pact.lock")),
    "# Written by pact; edit pact.toml instead.\nversion = 1\n"
  );
}

#[test]
fn a_failing_add_changes_nothing() {
  let dir = scratch("failing");
  let before = read(&dir.join("app/pact.toml"));
  let out = pact(&dir, &["add", "missing", "--path", "../nowhere"]);
  assert_eq!(out.status.code(), Some(1));
  assert!(String::from_utf8_lossy(&out.stderr).starts_with("pact: "));
  assert_eq!(read(&dir.join("app/pact.toml")), before);
  assert!(!dir.join("app/pact.lock").exists());
  let out = pact(&dir, &["remove", "missing"]);
  assert_eq!(
    String::from_utf8_lossy(&out.stderr),
    "pact: pact.toml has no dependency `missing`\n"
  );
}

fn git(repo: &Path, args: &[&str]) -> String {
  let out = Command::new("git")
    .args([
      "-c",
      "user.name=pact",
      "-c",
      "user.email=pact@example.com",
      "-c",
      "init.defaultBranch=main",
    ])
    .args(args)
    .current_dir(repo)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .output()
    .unwrap_or_else(|e| panic!("git: {e}"));
  assert!(
    out.status.success(),
    "git {args:?}: {}",
    String::from_utf8_lossy(&out.stderr)
  );
  String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[test]
fn a_git_dependency_is_added_by_tag_and_vendored() {
  let dir = scratch("git");
  let repo = dir.join("repo");
  std::fs::create_dir_all(repo.join("kip")).unwrap_or_else(|e| panic!("{e}"));
  std::fs::write(
    repo.join("kip/pact.toml"),
    "[package]\nname = \"kip\"\nversion = \"1.0.0\"\nnamespace = \"kip\"\ncontracts = [\"*.pact\"]\n",
  )
  .unwrap_or_else(|e| panic!("{e}"));
  std::fs::write(repo.join("kip/iface.pact"), "(interface iface (defun f:integer ()))\n")
    .unwrap_or_else(|e| panic!("{e}"));
  git(&repo, &["init", "-q"]);
  git(&repo, &["add", "."]);
  git(&repo, &["commit", "-q", "-m", "kip"]);
  git(&repo, &["tag", "v1.0.0"]);
  let commit = git(&repo, &["rev-parse", "HEAD"]);
  let url = format!("file://{}", repo.display());
  ok(&pact(
    &dir,
    &["add", "kip", "--git", &url, "--tag", "v1.0.0", "--path", "kip"],
  ));
  let lock = read(&dir.join("app/pact.lock"));
  assert!(
    lock.contains(&format!(
      "source = \"git+{url}#{commit}\"\ntag = \"v1.0.0\"\nmember = \"kip\"\n"
    )),
    "{lock}"
  );
  let out = ok(&pact(&dir, &["vendor"]));
  assert!(out.starts_with("Vendored into vendor/"), "{out}");
  std::fs::remove_dir_all(&repo).unwrap_or_else(|e| panic!("{e}"));
  std::fs::remove_dir_all(dir.join("home")).unwrap_or_else(|e| panic!("{e}"));
  let out = ok(&pact(&dir, &["update", "--", "nothing-else"]));
  assert!(out.contains(&format!("kip 1.0.0 git+{url}#{commit}")), "{out}");
}

#[test]
fn scripts_load_package_files_by_name_and_the_checker_sees_package_modules() {
  let dir = scratch("load");
  ok(&pact(&dir, &["add", "util", "--path", &util()]));
  std::fs::write(
    dir.join("app/t.repl"),
    "(load \"@kip/account-protocols-v1.pact\")\n(expect \"loaded\" true (contains \"enforce-reserved\" (at 'code (describe-module \"account-protocols-v1\"))))\n",
  )
  .unwrap_or_else(|e| panic!("{e}"));
  let out = ok(&pact(&dir, &["run", "t.repl"]));
  assert!(out.ends_with("Load successful\n"), "{out}");
  std::fs::write(
    dir.join("app/app.pact"),
    "(namespace 'free)\n(module app G\n  (defcap G () true)\n  (implements kip.account-protocols-v1)\n  (defun enforce-reserved:bool (account:string guard:guard) true))\n",
  )
  .unwrap_or_else(|e| panic!("{e}"));
  let out = pact(&dir, &["check", "app.pact"]);
  assert_eq!(
    String::from_utf8_lossy(&out.stdout),
    "",
    "{}",
    String::from_utf8_lossy(&out.stderr)
  );
  assert!(out.status.success());
}

/// A child process stopped when the test ends, however it ends.
struct Stop(std::process::Child);

impl Drop for Stop {
  fn drop(&mut self) {
    let _ = self.0.kill();
    let _ = self.0.wait();
  }
}

/// Lines of the child's output up to and including the first that holds
/// `needle`.
fn until(rx: &std::sync::mpsc::Receiver<String>, needle: &str) -> Vec<String> {
  let mut seen = Vec::new();
  while let Ok(line) = rx.recv_timeout(std::time::Duration::from_secs(60)) {
    let found = line.contains(needle);
    seen.push(line);
    if found {
      return seen;
    }
  }
  panic!("no line with {needle:?} in {seen:#?}");
}

#[test]
fn dev_binds_a_dependency_and_the_project_into_the_principal_namespace() {
  let dir = scratch("bound");
  write(
    &dir.join("marmalade/pact.toml"),
    "[package]\nname = \"marmalade\"\nversion = \"2.1.0\"\nnamespace = \"marmalade-v2\"\ncontracts = [\"*.pact\"]\n\n[package.keysets]\nmarmalade-contract-admin = \"admin\"\n\n[package.data]\nns = \"namespace\"\n",
  );
  write(
    &dir.join("marmalade/ledger.pact"),
    "(namespace (read-msg \"ns\"))\n\n(module ledger \"marmalade-v2.marmalade-contract-admin\"\n  (defun owner:string () (+ \"marmalade\" \"\")))\n",
  );
  write(
    &dir.join("app/pact.toml"),
    "[project]\nname = \"app\"\nnamespace = \"app\"\ncontracts = [\"pact/*.pact\"]\n\n[keysets.admin]\nkeys = [\"deployer\"]\n\n[networks.local]\nchains = 1\nport = 0\naccounts = [\"alice\"]\nnamespace = { principal = \"admin\" }\n\n[networks.local.signers]\ndeployer = { dev = \"alice\" }\n\n[networks.local.bind]\nmarmalade-v2 = { principal = \"admin\" }\n",
  );
  write(
    &dir.join("app/pact/app.pact"),
    "(namespace \"app\")\n\n(module app \"app.admin\"\n  (defun owner:string () (marmalade-v2.ledger.owner)))\n",
  );
  ok(&pact(&dir, &["add", "marmalade", "--path", "../marmalade"]));

  let mut child = Stop(
    Command::new(env!("CARGO_BIN_EXE_pact"))
      .args(["dev"])
      .current_dir(dir.join("app"))
      .env("NO_COLOR", "1")
      .env("PACT_HOME", dir.join("home"))
      .stdout(std::process::Stdio::piped())
      .spawn()
      .unwrap_or_else(|e| panic!("{e}")),
  );
  let (tx, rx) = std::sync::mpsc::channel();
  let stdout = child.0.stdout.take().unwrap_or_else(|| panic!("no stdout"));
  std::thread::spawn(move || {
    for line in std::io::BufRead::lines(std::io::BufReader::new(stdout)).map_while(Result::ok) {
      if tx.send(line).is_err() {
        return;
      }
    }
  });
  let started = until(&rx, "Watching for changes");
  let summary = started.iter().find(|l| l.contains(" sent; namespace n_"));
  let ns = summary
    .and_then(|l| l.rsplit("namespace ").next())
    .unwrap_or_else(|| panic!("{started:#?}"))
    .to_owned();
  let has = |line: &str| started.iter().any(|l| l == line);
  assert!(
    started
      .iter()
      .any(|l| l.starts_with(&format!("  chain 0: define: {ns}.marmalade-contract-admin "))),
    "{started:#?}"
  );
  assert!(has("marmalade/ledger.pact"), "{started:#?}");
  assert!(
    started
      .iter()
      .any(|l| l.starts_with(&format!("  chain 0: install: {ns}.ledger"))),
    "{started:#?}"
  );
  assert!(
    started
      .iter()
      .any(|l| l.starts_with(&format!("  chain 0: install: {ns}.app"))),
    "{started:#?}"
  );

  write(
    &dir.join("app/pact/app.pact"),
    "(namespace \"app\")\n\n(module app \"app.admin\"\n  (defun owner:string () (marmalade-v2.ledger.owner))\n  (defun owners:[string] () [(owner)]))\n",
  );
  let upgraded = until(&rx, "sent; namespace");
  assert!(
    upgraded
      .iter()
      .any(|l| l.starts_with(&format!("  chain 0: upgrade: {ns}.app: "))),
    "{upgraded:#?}"
  );
  assert_eq!(
    upgraded.last().map(String::as_str),
    Some(format!("1 sent; namespace {ns}").as_str())
  );
}

/// An edit saved while `pact dev` starts, after it has read the project
/// and before its first deploy ends, is deployed once that one is: the
/// watch compares against the files as they were read, not as they were
/// when the first deploy finished.
#[test]
fn dev_deploys_an_edit_saved_while_it_starts() {
  let dir = scratch("starting");
  write(
    &dir.join("app/pact.toml"),
    "[project]\nname = \"app\"\nnamespace = \"app\"\ncontracts = [\"pact/*.pact\"]\n\n[keysets.admin]\nkeys = [\"deployer\"]\n\n[networks.local]\nchains = 1\nport = 0\naccounts = [\"alice\"]\nnamespace = { principal = \"admin\" }\n\n[networks.local.signers]\ndeployer = { dev = \"alice\" }\n",
  );
  let module = dir.join("app/pact/app.pact");
  write(
    &module,
    "(namespace \"app\")\n\n(module app \"app.admin\"\n  (defun one:integer () 1))\n",
  );
  let mut child = Stop(
    Command::new(env!("CARGO_BIN_EXE_pact"))
      .args(["dev"])
      .current_dir(dir.join("app"))
      .env("NO_COLOR", "1")
      .env("PACT_HOME", dir.join("home"))
      .stdout(std::process::Stdio::piped())
      .spawn()
      .unwrap_or_else(|e| panic!("{e}")),
  );
  let (tx, rx) = std::sync::mpsc::channel();
  let stdout = child.0.stdout.take().unwrap_or_else(|| panic!("no stdout"));
  std::thread::spawn(move || {
    for line in std::io::BufRead::lines(std::io::BufReader::new(stdout)).map_while(Result::ok) {
      if tx.send(line).is_err() {
        return;
      }
    }
  });
  until(&rx, "Serving 1 chains");
  write(
    &module,
    "(namespace \"app\")\n\n(module app \"app.admin\"\n  (defun one:integer () 1)\n  (defun two:integer () 2))\n",
  );
  let started = until(&rx, "Watching for changes");
  assert!(
    started.iter().any(|l| l.contains(": install: ") && l.contains(".app")),
    "{started:#?}"
  );
  let upgraded = until(&rx, "sent; namespace");
  assert!(
    upgraded
      .iter()
      .any(|l| l.contains(": upgrade: ") && l.contains(".app: ")),
    "{upgraded:#?}"
  );
}

fn write(path: &Path, text: &str) {
  if let Some(dir) = path.parent() {
    std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{e}"));
  }
  std::fs::write(path, text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

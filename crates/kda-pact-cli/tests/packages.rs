//! `pact add`, `remove`, `update` and `vendor` on a scratch project, with
//! `PACT_HOME` in the scratch directory so no user cache is touched.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
  let dir = std::env::temp_dir().join(format!("kda-pact-cli-packages-{}-{name}", std::process::id()));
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
  std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/util"))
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

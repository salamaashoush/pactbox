//! Git sources through the cache, over `file://` repositories written by
//! the `git` command here (gix's local transport runs `git upload-pack`).

use std::path::{Path, PathBuf};
use std::process::Command;

use kda_pact_packages::{Cache, Fetcher, Mode, Source, Tree, from_lock, resolve, roots};
use kda_pact_project::{GitPin, MANIFEST, Manifest};

fn temp_dir(name: &str) -> PathBuf {
  let dir = std::env::temp_dir().join(format!("kda-pact-packages-git-{name}-{}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
  dir
}

fn write(path: &Path, text: &str) {
  if let Some(dir) = path.parent() {
    std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
  }
  std::fs::write(path, text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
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

const KIP: &str = "[package]\nname = \"kip\"\nversion = \"1.0.0\"\nnamespace = \"kip\"\ncontracts = [\"*.pact\"]\n";

/// A repository whose first commit (tagged `v1.0.0`) holds a `kip`
/// package, and whose second changes its contract.
fn repository(dir: &Path) -> (String, String, String) {
  std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
  git(dir, &["init", "-q"]);
  write(&dir.join("pact/kip").join(MANIFEST), KIP);
  write(
    &dir.join("pact/kip/iface.pact"),
    "(interface iface (defun f:integer ()))\n",
  );
  git(dir, &["add", "."]);
  git(dir, &["commit", "-q", "-m", "first"]);
  git(dir, &["tag", "v1.0.0"]);
  let first = git(dir, &["rev-parse", "HEAD"]);
  write(
    &dir.join("pact/kip/iface.pact"),
    "(interface iface (defun f:integer ()) (defun g:integer ()))\n",
  );
  git(dir, &["commit", "-q", "-am", "second"]);
  let second = git(dir, &["rev-parse", "HEAD"]);
  (format!("file://{}", dir.display()), first, second)
}

#[test]
fn a_tag_and_a_commit_check_out_their_trees_and_the_cache_serves_them_again() {
  let root = temp_dir("checkout");
  let (url, first, second) = repository(&root.join("repo"));
  let cache = Cache::new(root.join("cache"));
  let tagged = cache
    .git(&url, &GitPin::Tag("v1.0.0".to_owned()))
    .unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(tagged.commit, first);
  let iface = std::fs::read_to_string(tagged.root.join("pact/kip/iface.pact")).unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(iface, "(interface iface (defun f:integer ()))\n");
  assert!(!tagged.root.join(".git").exists());
  let short = cache
    .git(&url, &GitPin::Rev(second[..7].to_owned()))
    .unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(short.commit, second);
  std::fs::remove_dir_all(root.join("repo")).unwrap_or_else(|e| panic!("{e}"));
  std::fs::remove_dir_all(root.join("cache/git")).unwrap_or_else(|e| panic!("{e}"));
  let again = cache
    .git(&url, &GitPin::Rev(first.clone()))
    .unwrap_or_else(|e| panic!("{e}"));
  assert_eq!((again.root, again.commit), (tagged.root, first));
  let gone = cache.git(&url, &GitPin::Tag("v1.0.0".to_owned()));
  assert!(gone.is_err(), "a tag is read from the repository, which is gone");
}

#[test]
fn a_symbolic_link_is_refused_and_a_submodule_is_left_out() {
  let root = temp_dir("entries");
  let repo = root.join("repo");
  git(&root, &["init", "-q", "repo"]);
  write(&repo.join(MANIFEST), KIP);
  write(&repo.join("iface.pact"), "(interface iface (defun f:integer ()))\n");
  git(&repo, &["add", "."]);
  git(&repo, &["commit", "-q", "-m", "files"]);
  let blob = git(&repo, &["rev-parse", "HEAD"]);
  git(
    &repo,
    &[
      "update-index",
      "--add",
      "--cacheinfo",
      &format!("160000,{blob},vendor/sub"),
    ],
  );
  git(&repo, &["commit", "-q", "-m", "submodule"]);
  let with_submodule = git(&repo, &["rev-parse", "HEAD"]);
  let url = format!("file://{}", repo.display());
  let cache = Cache::new(root.join("cache"));
  let checkout = cache
    .git(&url, &GitPin::Rev(with_submodule))
    .unwrap_or_else(|e| panic!("{e}"));
  let tree = Tree::of(&checkout.root).unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(
    tree.files.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
    ["iface.pact", MANIFEST]
  );
  #[cfg(unix)]
  {
    std::os::unix::fs::symlink("/etc/hosts", repo.join("hosts")).unwrap_or_else(|e| panic!("{e}"));
    git(&repo, &["add", "hosts"]);
    git(&repo, &["commit", "-q", "-m", "link"]);
    let linked = git(&repo, &["rev-parse", "HEAD"]);
    let e = cache.git(&url, &GitPin::Rev(linked)).err();
    assert!(e.is_some_and(|e| e.contains("symbolic links")));
  }
}

#[test]
fn a_git_dependency_resolves_through_the_fetcher_and_locks_its_commit() {
  let root = temp_dir("resolve");
  let (url, first, _) = repository(&root.join("repo"));
  let project = root.join("project");
  let text = format!(
    "[project]\nname = \"app\"\nnamespace = \"free\"\ncontracts = [\"*.pact\"]\n\n[dependencies]\nkip = {{ git = \"{url}\", tag = \"v1.0.0\", path = \"pact/kip\" }}\n"
  );
  write(&project.join(MANIFEST), &text);
  let manifest = Manifest::parse(MANIFEST, &text).unwrap_or_else(|e| panic!("{e}"));
  let mut fetch = Fetcher::new(Cache::new(root.join("cache")), std::collections::BTreeMap::new());
  let r = resolve(&project, &manifest, None, &mut fetch, &Mode::Normal).unwrap_or_else(|e| panic!("{e}"));
  let kip = r.lock.package("kip").unwrap_or_else(|| panic!("locked"));
  assert_eq!(kip.source, Source::Git { url, commit: first });
  assert_eq!(
    (kip.tag.as_deref(), kip.member.as_deref()),
    (Some("v1.0.0"), Some("pact/kip"))
  );
  let again = resolve(&project, &manifest, Some(&r.lock), &mut fetch, &Mode::Locked).unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(again.lock, r.lock);
}

#[test]
fn the_lock_alone_reads_a_git_package_from_the_cache_and_refuses_an_edited_one() {
  let root = temp_dir("offline");
  let (url, _, _) = repository(&root.join("repo"));
  let project = root.join("project");
  let text = format!(
    "[project]\nname = \"app\"\nnamespace = \"free\"\ncontracts = [\"*.pact\"]\n\n[dependencies]\nkip = {{ git = \"{url}\", tag = \"v1.0.0\", path = \"pact/kip\" }}\n"
  );
  write(&project.join(MANIFEST), &text);
  let manifest = Manifest::parse(MANIFEST, &text).unwrap_or_else(|e| panic!("{e}"));
  let cache = Cache::new(root.join("cache"));
  let mut fetch = Fetcher::new(cache.clone(), std::collections::BTreeMap::new());
  let r = resolve(&project, &manifest, None, &mut fetch, &Mode::Normal).unwrap_or_else(|e| panic!("{e}"));
  std::fs::remove_dir_all(root.join("repo")).unwrap_or_else(|e| panic!("{e}"));
  let offline = from_lock(&project, &r.lock, &cache).unwrap_or_else(|e| panic!("{e}"));
  let roots = roots(&offline);
  let kip = roots.get("kip").unwrap_or_else(|| panic!("kip"));
  assert!(kip.join("iface.pact").is_file());
  write(
    &kip.join("iface.pact"),
    "(interface iface (defun f:integer ()) (defun h:integer ()))\n",
  );
  let e = from_lock(&project, &r.lock, &cache).err().map(|e| e.to_string());
  assert!(
    e.as_deref()
      .is_some_and(|e| e.starts_with("kip: the files at the locked commit")),
    "{e:?}"
  );
}

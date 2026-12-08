//! Resolution and `pact.lock` over packages on disk: this repository's own
//! `kip` and `util` packages, and fixture packages written per test.
//! Git and on-chain sources come through a `Fetch` that serves fixture
//! directories and recorded modules, so nothing here uses the network.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use pactbox_chainweb_version::ChainId;
use pactbox_packages::{
  Checkout, Checksum, Fetch, FetchedModule, Lock, LockedModule, LockedNetwork, LockedPackage, Mode, Resolution,
  ResolveError, Source, Tree, TreeError, resolve,
};
use pactbox_project::{Chains, GitPin, MANIFEST, Manifest};

fn temp_dir(name: &str) -> PathBuf {
  let dir = std::env::temp_dir().join(format!("pactbox-packages-{name}-{}", std::process::id()));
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

/// A package directory with one contract defining `modules` in
/// `namespace`, and these dependencies.
fn package(dir: &Path, name: &str, namespace: &str, modules: &[&str], dependencies: &str) {
  write(
    &dir.join(MANIFEST),
    &format!(
      "[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nnamespace = \"{namespace}\"\ncontracts = [\"*.pact\"]\n\n[package.dependencies]\n{dependencies}"
    ),
  );
  let code = modules
    .iter()
    .map(|m| format!("(module {m} G (defcap G () true))"))
    .collect::<Vec<_>>()
    .join("\n");
  write(&dir.join(format!("{name}.pact")), &code);
}

fn project(dir: &Path, dependencies: &str) -> Manifest {
  let text = format!(
    "[project]\nname = \"app\"\nnamespace = \"free\"\ncontracts = [\"pact/*.pact\"]\n\n[dependencies]\n{dependencies}"
  );
  write(&dir.join(MANIFEST), &text);
  Manifest::parse(MANIFEST, &text).unwrap_or_else(|e| panic!("{e}"))
}

fn repo_packages() -> PathBuf {
  PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pactbox-network/packages")
}

/// Git repositories and network modules from fixtures, recording what
/// was asked for.
#[derive(Default)]
struct Fixtures {
  repos: BTreeMap<String, (PathBuf, String)>,
  tags: BTreeMap<(String, String), String>,
  networks: BTreeMap<String, Vec<FetchedModule>>,
  asked: Vec<String>,
}

impl Fetch for Fixtures {
  fn git(&mut self, url: &str, pin: &GitPin) -> Result<Checkout, String> {
    let (root, head) = self
      .repos
      .get(url)
      .cloned()
      .ok_or_else(|| format!("no repository {url}"))?;
    let commit = match pin {
      GitPin::Rev(r) if head.starts_with(r.as_str()) => head,
      GitPin::Tag(t) => self
        .tags
        .get(&(url.to_owned(), t.clone()))
        .cloned()
        .ok_or_else(|| format!("no tag {t}"))?,
      GitPin::Rev(r) => return Err(format!("no commit {r}")),
    };
    self.asked.push(format!("git {url} {pin:?}"));
    Ok(Checkout { root, commit })
  }

  fn chain(&mut self, network: &str, modules: &[String]) -> Result<Vec<FetchedModule>, String> {
    self.asked.push(format!("chain {network} {}", modules.join(" ")));
    let all = self
      .networks
      .get(network)
      .ok_or_else(|| format!("no network {network}"))?;
    Ok(all.iter().filter(|m| modules.contains(&m.name)).cloned().collect())
  }
}

fn names(r: &Resolution) -> Vec<&str> {
  r.packages.iter().map(pactbox_packages::Resolved::name).collect()
}

fn ok(r: Result<Resolution, ResolveError>) -> Resolution {
  r.unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn this_repositorys_util_package_resolves_after_kip() {
  let root = temp_dir("util");
  let util = std::fs::canonicalize(repo_packages().join("util")).unwrap_or_else(|e| panic!("{e}"));
  let manifest = project(&root, &format!("util = {{ path = \"{}\" }}\n", util.display()));
  let r = ok(resolve(&root, &manifest, None, &mut Fixtures::default(), &Mode::Normal));
  assert_eq!(names(&r), ["kip", "util"]);
  let util = r.lock.package("util").unwrap_or_else(|| panic!("util locked"));
  assert_eq!(util.dependencies, ["kip"]);
  assert_eq!(util.version.as_deref(), Some("1.0.0"));
  let kip = r.lock.package("kip").unwrap_or_else(|| panic!("kip locked"));
  let Source::Path(path) = &kip.source else {
    panic!("{:?}", kip.source)
  };
  assert!(path.ends_with("packages/kip"), "{path}");
  let tree = Tree::of(&repo_packages().join("kip")).unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(kip.checksum, Some(tree.checksum));
  assert_eq!(
    tree.files.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
    ["account-protocols-v1.pact", "pact.toml"]
  );
}

#[test]
fn the_lock_round_trips_through_its_text() {
  let checksum = Checksum::of(b"files");
  let lock = Lock {
    packages: vec![
      LockedPackage {
        name: "guards".to_owned(),
        version: None,
        source: Source::Chain {
          network: "mainnet01".to_owned(),
        },
        tag: None,
        member: None,
        checksum: None,
        modules: vec![
          LockedModule {
            name: "util.guards".to_owned(),
            hash: "Rr2ylG3dBrpSFsWSbyKqtnV1WhpcvYDJjdlwhwJvBh4".to_owned(),
            code: Checksum::of(b"code"),
            chains: Chains::Only(vec![ChainId(0), ChainId(2)]),
          },
          LockedModule {
            name: "util.guards".to_owned(),
            hash: "kjdW0lxHuB1Pd6ZXo4n0K3NeOu4Qu6BXakpUwDdvqWc".to_owned(),
            code: Checksum::of(b"other code"),
            chains: Chains::All,
          },
        ],
        dependencies: Vec::new(),
      },
      LockedPackage {
        name: "marmalade".to_owned(),
        version: Some("2.1.0".to_owned()),
        source: Source::Git {
          url: "https://github.com/acme/marmalade".to_owned(),
          commit: "0404eb7c8f1f6c2d4b9c4d2c3e2e1f0a9b8c7d6e".to_owned(),
        },
        tag: Some("v2.1.0".to_owned()),
        member: Some("pact/marmalade".to_owned()),
        checksum: Some(checksum),
        modules: Vec::new(),
        dependencies: vec!["kip".to_owned(), "util".to_owned()],
      },
      LockedPackage {
        name: "mylib".to_owned(),
        version: Some("0.1.0".to_owned()),
        source: Source::Path("../my lib".to_owned()),
        tag: None,
        member: None,
        checksum: Some(checksum),
        modules: Vec::new(),
        dependencies: Vec::new(),
      },
    ],
    networks: vec![LockedNetwork {
      name: "testnet04".to_owned(),
      bind: BTreeMap::from([("marmalade-v2".to_owned(), "n_4e47".to_owned())]),
      existing: BTreeMap::from([(
        "util.guards".to_owned(),
        "Rr2ylG3dBrpSFsWSbyKqtnV1WhpcvYDJjdlwhwJvBh4".to_owned(),
      )]),
    }],
  };
  let text = lock.to_string();
  assert_eq!(Lock::parse(&text), Ok(lock.clone()));
  assert!(
    text.starts_with("# Written by pact; edit pact.toml instead.\nversion = 1\n\n[[package]]\nname = \"guards\"\n")
  );
  assert!(text.contains("source = \"git+https://github.com/acme/marmalade#0404eb7c8f1f6c2d4b9c4d2c3e2e1f0a9b8c7d6e\"\ntag = \"v2.1.0\"\nmember = \"pact/marmalade\"\n"));
  assert!(text.contains("chains = [0, 2]\n"));
  assert!(text.contains("bind = { marmalade-v2 = \"n_4e47\" }\n"));
}

#[test]
fn a_malformed_lock_names_the_key() {
  let e = Lock::parse("version = 1\n[[package]]\nname = \"a\"\nsource = \"path+x\"\nchecksum = \"md5:00\"\n").err();
  assert_eq!(
    e.map(|e| (e.at, e.message.starts_with("expected `blake2b256:"))),
    Some(("package[0].checksum".to_owned(), true))
  );
  let e = Lock::parse("version = 2\n").err().map(|e| e.at);
  assert_eq!(e.as_deref(), Some("version"));
  let e = Lock::parse("version = 1\n[[package]]\nname = \"a\"\nsource = \"git+https://x#abc\"\nchecksum = \"blake2b256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\"\n").err();
  assert_eq!(e.map(|e| e.at), Some("package[0].source".to_owned()));
}

#[test]
fn a_changed_file_is_refused_under_locked_and_repinned_otherwise() {
  let root = temp_dir("locked");
  package(&root.join("lib"), "lib", "free", &["lib"], "");
  let manifest = project(&root, "lib = { path = \"lib\" }\n");
  let first = ok(resolve(&root, &manifest, None, &mut Fixtures::default(), &Mode::Normal));
  assert_eq!(
    ok(resolve(
      &root,
      &manifest,
      Some(&first.lock),
      &mut Fixtures::default(),
      &Mode::Locked
    ))
    .lock,
    first.lock
  );
  write(&root.join("lib/lib.pact"), "(module lib G (defcap G () false))\n");
  let e = resolve(
    &root,
    &manifest,
    Some(&first.lock),
    &mut Fixtures::default(),
    &Mode::Locked,
  )
  .err();
  assert!(
    matches!(&e, Some(ResolveError::Locked { name: Some(n), .. }) if n == "lib"),
    "{e:?}"
  );
  let again = ok(resolve(
    &root,
    &manifest,
    Some(&first.lock),
    &mut Fixtures::default(),
    &Mode::Normal,
  ));
  assert_ne!(
    again.lock.package("lib").and_then(|p| p.checksum),
    first.lock.package("lib").and_then(|p| p.checksum)
  );
  let e = resolve(&root, &manifest, None, &mut Fixtures::default(), &Mode::Locked).err();
  assert!(matches!(e, Some(ResolveError::Locked { name: None, .. })), "{e:?}");
}

#[test]
fn a_removed_dependency_makes_a_locked_resolve_fail() {
  let root = temp_dir("removed");
  package(&root.join("a"), "a", "free", &["a"], "");
  package(&root.join("b"), "b", "free", &["b"], "");
  let both = project(&root, "a = { path = \"a\" }\nb = { path = \"b\" }\n");
  let lock = ok(resolve(&root, &both, None, &mut Fixtures::default(), &Mode::Normal)).lock;
  let one = project(&root, "a = { path = \"a\" }\n");
  let e = resolve(&root, &one, Some(&lock), &mut Fixtures::default(), &Mode::Locked).err();
  assert!(matches!(e, Some(ResolveError::Locked { name: None, .. })), "{e:?}");
  let r = ok(resolve(
    &root,
    &one,
    Some(&lock),
    &mut Fixtures::default(),
    &Mode::Normal,
  ));
  assert_eq!(names(&r), ["a"]);
}

#[test]
fn two_packages_requiring_one_name_from_two_places_conflict() {
  let root = temp_dir("conflict");
  package(&root.join("x1"), "x", "free", &["x"], "");
  package(&root.join("x2"), "x", "free", &["x"], "");
  package(&root.join("a"), "a", "free", &["a"], "x = { path = \"../x1\" }\n");
  package(&root.join("b"), "b", "free", &["b"], "x = { path = \"../x2\" }\n");
  let manifest = project(&root, "a = { path = \"a\" }\nb = { path = \"b\" }\n");
  match resolve(&root, &manifest, None, &mut Fixtures::default(), &Mode::Normal) {
    Err(e @ ResolveError::Conflict { .. }) => {
      let text = e.to_string();
      assert!(
        text.contains("`x` is required from two sources: by a (path ../x1) and by b (path ../x2)"),
        "{text}"
      );
    },
    other => panic!("{:?}", other.map(|r| r.lock)),
  }
}

#[test]
fn the_root_manifest_overrides_a_transitive_requirement() {
  let root = temp_dir("override");
  package(&root.join("x1"), "x", "free", &["x"], "");
  package(&root.join("x2"), "x", "free", &["x"], "");
  package(&root.join("a"), "a", "free", &["a"], "x = { path = \"../x1\" }\n");
  package(&root.join("b"), "b", "free", &["b"], "x = { path = \"../nowhere\" }\n");
  let manifest = project(
    &root,
    "a = { path = \"a\" }\nb = { path = \"b\" }\nx = { path = \"x2\" }\n",
  );
  let r = ok(resolve(&root, &manifest, None, &mut Fixtures::default(), &Mode::Normal));
  assert_eq!(names(&r), ["x", "a", "b"]);
  assert_eq!(
    r.lock.package("x").map(|p| &p.source),
    Some(&Source::Path("x2".to_owned()))
  );
}

#[test]
fn packages_that_depend_on_each_other_are_refused() {
  let root = temp_dir("cycle");
  package(&root.join("a"), "a", "free", &["a"], "b = { path = \"../b\" }\n");
  package(&root.join("b"), "b", "free", &["b"], "a = { path = \"../a\" }\n");
  let manifest = project(&root, "a = { path = \"a\" }\n");
  match resolve(&root, &manifest, None, &mut Fixtures::default(), &Mode::Normal) {
    Err(ResolveError::Cycle(names)) => assert_eq!(names, ["a", "b", "a"]),
    other => panic!("{:?}", other.map(|r| r.lock)),
  }
}

#[test]
fn a_dependency_must_be_the_package_it_names() {
  let root = temp_dir("named");
  write(&root.join("bare/code.pact"), "(module m G (defcap G () true))");
  let manifest = project(&root, "bare = { path = \"bare\" }\n");
  let e = resolve(&root, &manifest, None, &mut Fixtures::default(), &Mode::Normal).err();
  assert!(
    matches!(&e, Some(ResolveError::NotAPackage { name, .. }) if name == "bare"),
    "{e:?}"
  );
  package(&root.join("other"), "real", "free", &["m"], "");
  let manifest = project(&root, "other = { path = \"other\" }\n");
  let e = resolve(&root, &manifest, None, &mut Fixtures::default(), &Mode::Normal).err();
  assert!(
    matches!(&e, Some(ResolveError::Named { key, package }) if key == "other" && package == "real"),
    "{e:?}"
  );
}

#[test]
fn two_packages_declaring_one_module_in_one_namespace_collide() {
  let root = temp_dir("collision");
  package(&root.join("a"), "a", "kip", &["iface"], "");
  package(&root.join("b"), "b", "kip", &["iface", "other"], "");
  let manifest = project(&root, "a = { path = \"a\" }\nb = { path = \"b\" }\n");
  match resolve(&root, &manifest, None, &mut Fixtures::default(), &Mode::Normal) {
    Err(ResolveError::Collision { module, first, second }) => {
      assert_eq!(
        (module.as_str(), first.as_str(), second.as_str()),
        ("kip.iface", "a", "b")
      );
    },
    other => panic!("{:?}", other.map(|r| r.lock)),
  }
  package(&root.join("b"), "b", "kip", &["other"], "");
  ok(resolve(&root, &manifest, None, &mut Fixtures::default(), &Mode::Normal));
}

const COMMIT: &str = "0404eb7c8f1f6c2d4b9c4d2c3e2e1f0a9b8c7d6e";
const URL: &str = "https://example.com/acme/marmalade";

/// A repository with members `kip` and `marmalade`, the second depending
/// on the first by a path inside the repository.
fn repository(root: &Path) -> Fixtures {
  let repo = root.join("checkout");
  package(&repo.join("pact/kip"), "kip", "kip", &["poly-fungible-v3"], "");
  package(
    &repo.join("pact/marmalade"),
    "marmalade",
    "marmalade-v2",
    &["ledger"],
    "kip = { path = \"../kip\" }\n",
  );
  let mut f = Fixtures::default();
  f.repos.insert(URL.to_owned(), (repo, COMMIT.to_owned()));
  f.tags.insert((URL.to_owned(), "v2.1.0".to_owned()), COMMIT.to_owned());
  f
}

#[test]
fn a_git_dependency_pins_the_commit_its_tag_resolved_to() {
  let root = temp_dir("git");
  let mut fetch = repository(&root);
  let manifest = project(
    &root,
    &format!("marmalade = {{ git = \"{URL}\", tag = \"v2.1.0\", path = \"pact/marmalade\" }}\n"),
  );
  let first = ok(resolve(&root, &manifest, None, &mut fetch, &Mode::Normal));
  assert_eq!(names(&first), ["kip", "marmalade"]);
  let git = Source::Git {
    url: URL.to_owned(),
    commit: COMMIT.to_owned(),
  };
  let marmalade = first.lock.package("marmalade").unwrap_or_else(|| panic!("locked"));
  assert_eq!(
    (&marmalade.source, marmalade.tag.as_deref(), marmalade.member.as_deref()),
    (&git, Some("v2.1.0"), Some("pact/marmalade"))
  );
  let kip = first.lock.package("kip").unwrap_or_else(|| panic!("locked"));
  assert_eq!((&kip.source, kip.member.as_deref()), (&git, Some("pact/kip")));
  let mut fetch = repository(&root);
  let again = ok(resolve(&root, &manifest, Some(&first.lock), &mut fetch, &Mode::Locked));
  assert_eq!(again.lock, first.lock);
  assert_eq!(fetch.asked, [format!("git {URL} Rev(\"{COMMIT}\")")]);
}

#[test]
fn a_locked_commit_whose_files_changed_is_refused() {
  let root = temp_dir("tampered");
  let mut fetch = repository(&root);
  let manifest = project(
    &root,
    &format!("marmalade = {{ git = \"{URL}\", rev = \"0404eb7\", path = \"pact/marmalade\" }}\n"),
  );
  let first = ok(resolve(&root, &manifest, None, &mut fetch, &Mode::Normal));
  let mut fetch = repository(&root);
  write(
    &root.join("checkout/pact/kip/kip.pact"),
    "(module poly-fungible-v3 G (defcap G () false))\n",
  );
  let e = resolve(&root, &manifest, Some(&first.lock), &mut fetch, &Mode::Normal).err();
  assert!(
    matches!(&e, Some(ResolveError::Tampered { name }) if name == "kip"),
    "{e:?}"
  );
}

#[test]
fn a_path_out_of_a_git_checkout_is_refused() {
  let root = temp_dir("escape");
  let mut fetch = repository(&root);
  package(
    &root.join("checkout/pact/marmalade"),
    "marmalade",
    "marmalade-v2",
    &["ledger"],
    "kip = { path = \"../../../outside\" }\n",
  );
  let manifest = project(
    &root,
    &format!("marmalade = {{ git = \"{URL}\", rev = \"{COMMIT}\", path = \"pact/marmalade\" }}\n"),
  );
  let e = resolve(&root, &manifest, None, &mut fetch, &Mode::Normal).err();
  assert!(
    matches!(&e, Some(ResolveError::Escapes { name, .. }) if name == "kip"),
    "{e:?}"
  );
}

fn guards(hash: &str) -> FetchedModule {
  FetchedModule {
    name: "util.guards".to_owned(),
    hash: hash.to_owned(),
    code: "(module guards AUTONOMOUS (defcap AUTONOMOUS () (enforce false \"Non-upgradeable\")))".to_owned(),
    chains: Chains::All,
  }
}

#[test]
fn an_on_chain_module_whose_hash_moves_needs_an_update() {
  let root = temp_dir("chain");
  let manifest = project(
    &root,
    "guards = { chain = \"mainnet01\", modules = [\"util.guards\"] }\n",
  );
  let mut fetch = Fixtures::default();
  fetch.networks.insert("mainnet01".to_owned(), vec![guards("first")]);
  let first = ok(resolve(&root, &manifest, None, &mut fetch, &Mode::Normal));
  let locked = first.lock.package("guards").unwrap_or_else(|| panic!("locked"));
  assert_eq!(
    locked.modules.iter().map(|m| m.hash.as_str()).collect::<Vec<_>>(),
    ["first"]
  );
  assert_eq!(first.packages[0].modules[0].code, guards("first").code);
  fetch.networks.insert("mainnet01".to_owned(), vec![guards("second")]);
  let e = resolve(&root, &manifest, Some(&first.lock), &mut fetch, &Mode::Normal).err();
  assert!(
    matches!(&e, Some(ResolveError::Moved { module, locked, found, .. }) if module == "util.guards" && locked == "first" && found == "second"),
    "{e:?}"
  );
  let update = Mode::Update(Some(BTreeSet::from(["guards".to_owned()])));
  let updated = ok(resolve(&root, &manifest, Some(&first.lock), &mut fetch, &update));
  assert_eq!(
    updated.lock.package("guards").map(|p| p.modules[0].hash.as_str()),
    Some("second")
  );
}

#[test]
fn an_on_chain_module_and_a_package_declaring_it_collide() {
  let root = temp_dir("chain-collision");
  let util = std::fs::canonicalize(repo_packages().join("util")).unwrap_or_else(|e| panic!("{e}"));
  let manifest = project(
    &root,
    &format!(
      "util = {{ path = \"{}\" }}\nguards = {{ chain = \"mainnet01\", modules = [\"util.guards\"] }}\n",
      util.display()
    ),
  );
  let mut fetch = Fixtures::default();
  fetch.networks.insert("mainnet01".to_owned(), vec![guards("first")]);
  let e = resolve(&root, &manifest, None, &mut fetch, &Mode::Normal).err();
  assert!(
    matches!(&e, Some(ResolveError::Collision { module, .. }) if module == "util.guards"),
    "{e:?}"
  );
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_in_a_package_is_refused() {
  let root = temp_dir("symlink");
  package(&root.join("lib"), "lib", "free", &["lib"], "");
  std::os::unix::fs::symlink("/etc/hosts", root.join("lib/hosts")).unwrap_or_else(|e| panic!("{e}"));
  let manifest = project(&root, "lib = { path = \"lib\" }\n");
  let e = resolve(&root, &manifest, None, &mut Fixtures::default(), &Mode::Normal).err();
  assert!(
    matches!(&e, Some(ResolveError::Tree(name, TreeError::Symlink(_))) if name == "lib"),
    "{e:?}"
  );
}

#[test]
fn a_tree_checksum_ignores_order_and_names_what_changed() {
  let root = temp_dir("tree");
  write(&root.join("b.pact"), "b");
  write(&root.join("a/x.pact"), "x");
  write(&root.join(".git/HEAD"), "ignored");
  let first = Tree::of(&root).unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(
    first.files.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
    ["a/x.pact", "b.pact"]
  );
  write(&root.join(".git/HEAD"), "still ignored");
  assert_eq!(Tree::of(&root).unwrap_or_else(|e| panic!("{e}")), first);
  write(&root.join("b.pact"), "changed");
  write(&root.join("c.pact"), "new");
  let second = Tree::of(&root).unwrap_or_else(|e| panic!("{e}"));
  assert_ne!(second.checksum, first.checksum);
  assert_eq!(second.changed(&first), ["b.pact", "c.pact"]);
  let parsed: Checksum = first
    .checksum
    .to_string()
    .parse()
    .unwrap_or_else(|e: String| panic!("{e}"));
  assert_eq!(parsed, first.checksum);
}

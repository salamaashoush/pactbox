//! Deploy units over fixture packages: a network's binding from the
//! resolution, each package's files bound in an order that has what they
//! use, and the checker's hash check on every one.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kda_pact_ir::ModuleData;
use kda_pact_packages::{Checkout, Fetch, FetchedModule, Mode, UnitError, binding, dependency_units, resolve, units};
use kda_pact_project::{Code, Data, GitPin, MANIFEST, Manifest, When};
use kda_pact_repl::check::{BindError, Host};
use kda_pact_value::{ModuleName, NamespaceName, Text};

fn temp_dir(name: &str) -> PathBuf {
  let dir = std::env::temp_dir().join(format!("kda-pact-packages-units-{name}-{}", std::process::id()));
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

struct Offline;

impl Fetch for Offline {
  fn git(&mut self, url: &str, _: &GitPin) -> Result<Checkout, String> {
    Err(format!("offline: {url}"))
  }

  fn chain(&mut self, network: &str, _: &[String]) -> Result<Vec<FetchedModule>, String> {
    Err(format!("offline: {network}"))
  }
}

struct Empty;

impl Host for Empty {
  fn module(&self, _: &ModuleName) -> Option<ModuleData> {
    None
  }

  fn read(&self, _: &str) -> Option<Arc<str>> {
    None
  }
}

/// `kip` with one interface, and `util`, whose module implements it, is
/// governed by a declared keyset, and is split over two files where the
/// first in path order uses the second.
fn fixtures(root: &Path) -> Manifest {
  write(
    &root.join("kip").join(MANIFEST),
    "[package]\nname = \"kip\"\nversion = \"1.0.0\"\nnamespace = \"kip\"\ncontracts = [\"*.pact\"]\n",
  );
  write(
    &root.join("kip/iface.pact"),
    "(namespace 'kip)\n(interface account-protocols-v1 (defun enforce-reserved:bool (account:string guard:guard)))\n",
  );
  write(
    &root.join("util").join(MANIFEST),
    "[package]\nname = \"util\"\nversion = \"1.0.0\"\nnamespace = \"util\"\ncontracts = [\"pact/*.pact\"]\n\n[package.keysets]\nutil-admin = \"admin\"\n\n[package.dependencies]\nkip = { path = \"../kip\" }\n",
  );
  write(
    &root.join("util/pact/a-fungible-util.pact"),
    "(namespace (read-msg 'ns))\n(module fungible-util \"util.util-admin\"\n  (implements kip.account-protocols-v1)\n  (use util.guards)\n  (defun enforce-reserved:bool (account:string guard:guard) (util.guards.yes))\n)\n",
  );
  write(
    &root.join("util/pact/b-guards.pact"),
    "(namespace (read-msg 'ns))\n(module guards \"util.util-admin\" (defun yes:bool () true))\n",
  );
  let text = "[project]\nname = \"app\"\nnamespace = \"free\"\ncontracts = [\"pact/*.pact\"]\n\n[dependencies]\nutil = { path = \"util\" }\n";
  write(&root.join(MANIFEST), text);
  Manifest::parse(MANIFEST, text).unwrap_or_else(|e| panic!("{e}"))
}

fn ns(s: &str) -> NamespaceName {
  NamespaceName(Text::from(s))
}

#[test]
fn packages_bind_to_a_networks_namespaces_in_the_order_their_files_need() {
  let root = temp_dir("bound");
  let manifest = fixtures(&root);
  let resolution = resolve(&root, &manifest, None, &mut Offline, &Mode::Normal).unwrap_or_else(|e| panic!("{e}"));
  let bind = BTreeMap::from([
    ("kip".to_owned(), "n_kip".to_owned()),
    ("util".to_owned(), "n_util".to_owned()),
  ]);
  let b = binding(&resolution, &bind);
  assert_eq!(b.target(&ns("util")), Some(&ns("n_util")));
  let all = BTreeSet::from(["kip".to_owned(), "util".to_owned()]);
  let units = units(&resolution, &all, &b, &Empty).unwrap_or_else(|e| panic!("{e}"));
  let order: Vec<(&str, &str)> = units.iter().map(|u| (u.package.as_str(), u.path.as_str())).collect();
  assert_eq!(
    order,
    [
      ("kip", "iface.pact"),
      ("util", "pact/b-guards.pact"),
      ("util", "pact/a-fungible-util.pact")
    ]
  );
  assert_eq!(
    units[0].file.text,
    "(namespace \"n_kip\")\n(interface account-protocols-v1 (defun enforce-reserved:bool (account:string guard:guard)))\n"
  );
  assert_eq!(
    units[2].file.text,
    "(namespace (read-msg 'ns))\n(module fungible-util \"n_util.util-admin\"\n  (implements n_kip.account-protocols-v1)\n  (use n_util.guards)\n  (defun enforce-reserved:bool (account:string guard:guard) (n_util.guards.yes))\n)\n"
  );
  let names: Vec<String> = units
    .iter()
    .flat_map(|u| u.file.modules.iter().map(|m| m.name().to_string()))
    .collect();
  assert_eq!(
    names,
    ["n_kip.account-protocols-v1", "n_util.guards", "n_util.fungible-util"]
  );
}

#[test]
fn an_unbound_network_sends_the_sources_as_written() {
  let root = temp_dir("home");
  let manifest = fixtures(&root);
  let resolution = resolve(&root, &manifest, None, &mut Offline, &Mode::Normal).unwrap_or_else(|e| panic!("{e}"));
  let b = binding(&resolution, &BTreeMap::new());
  let all = BTreeSet::from(["kip".to_owned(), "util".to_owned()]);
  for unit in units(&resolution, &all, &b, &Empty).unwrap_or_else(|e| panic!("{e}")) {
    let original = std::fs::read_to_string(root.join(&unit.package).join(&unit.path)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(unit.file.text, original);
    assert_eq!(unit.file.rebound, []);
  }
}

#[test]
fn a_package_whose_dependency_is_not_on_the_target_does_not_bind() {
  let root = temp_dir("missing");
  let manifest = fixtures(&root);
  let resolution = resolve(&root, &manifest, None, &mut Offline, &Mode::Normal).unwrap_or_else(|e| panic!("{e}"));
  let b = binding(&resolution, &BTreeMap::new());
  let only_util = BTreeSet::from(["util".to_owned()]);
  match units(&resolution, &only_util, &b, &Empty) {
    Err(UnitError::Bind {
      package,
      error: BindError::Lower(e),
      ..
    }) => {
      assert_eq!(package, "util");
      assert_eq!(e.to_string(), "Cannot find module:  kip.account-protocols-v1");
    },
    other => panic!("{:?}", other.map(|u| u.len())),
  }
}

#[test]
fn an_undeclared_name_in_a_bound_namespace_stops_its_file() {
  let root = temp_dir("undeclared");
  let manifest = fixtures(&root);
  write(
    &root.join("util/pact/b-guards.pact"),
    "(namespace (read-msg 'ns))\n(module guards \"util.util-admin\" (defconst OTHER \"util.secret\") (defun yes:bool () true))\n",
  );
  let resolution = resolve(&root, &manifest, None, &mut Offline, &Mode::Normal).unwrap_or_else(|e| panic!("{e}"));
  let bind = BTreeMap::from([("util".to_owned(), "n_util".to_owned())]);
  let b = binding(&resolution, &bind);
  let all = BTreeSet::from(["kip".to_owned(), "util".to_owned()]);
  let e = units(&resolution, &all, &b, &Empty).err().map(|e| e.to_string());
  assert!(
    e.as_deref()
      .is_some_and(|e| e.starts_with("util/pact/b-guards.pact:") && e.contains("\"util.secret\"")),
    "{e:?}"
  );
}

#[test]
fn dependency_units_carry_non_upgrade_deploy_steps_with_files_loaded() {
  let root = temp_dir("dep-steps");
  write(
    &root.join("pkg").join(MANIFEST),
    r#"
[package]
name = "pkg"
version = "1.0.0"
namespace = "pkg"
contracts = ["pact/*.pact"]

[[package.deploy]]
name = "init"
code-file = "scripts/init.pact"
data-file = "scripts/init.yaml"
when = "once"

[[package.deploy]]
name = "install-hook"
after = ["a"]
code = "(a.ready)"
when = "install"

[[package.deploy]]
name = "upgrade-only"
code = "(enforce false \"upgrade only\")"
when = "upgrade"
"#,
  );
  write(
    &root.join("pkg/pact/a.pact"),
    "(namespace 'pkg)\n(module a G (defcap G () true) (defun ready:bool () true))\n",
  );
  write(
    &root.join("pkg/pact/b.pact"),
    "(namespace 'pkg)\n(module b G (defcap G () true) (defun ok:bool () true))\n",
  );
  write(&root.join("pkg/scripts/init.pact"), "(pkg.a.ready)\n");
  write(&root.join("pkg/scripts/init.yaml"), "flag: true\n");
  let text =
    "[project]\nname = \"app\"\nnamespace = \"free\"\ncontracts = []\n\n[dependencies]\npkg = { path = \"pkg\" }\n";
  write(&root.join(MANIFEST), text);
  let manifest = Manifest::parse(MANIFEST, text).unwrap();
  let resolution = resolve(&root, &manifest, None, &mut Offline, &Mode::Normal).unwrap();
  let selected = BTreeSet::from(["pkg".to_owned()]);
  let dep_units = dependency_units(&resolution, &selected).unwrap();
  assert_eq!(dep_units.len(), 2);
  // Deploy steps are attached once (on the last unit of the package), never duplicated.
  assert_eq!(dep_units[0].deploy.len(), 0);
  assert_eq!(dep_units[1].deploy.len(), 2);
  assert_eq!(dep_units[1].deploy[0].name, "init");
  assert_eq!(dep_units[1].deploy[0].when, When::Once);
  assert_eq!(dep_units[1].deploy[0].code, Code::Inline("(pkg.a.ready)\n".to_owned()));
  assert!(matches!(dep_units[1].deploy[0].data, Some(Data::Inline(_))));
  assert_eq!(dep_units[1].deploy[1].name, "install-hook");
  assert_eq!(dep_units[1].deploy[1].when, When::Install);
}

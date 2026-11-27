//! Packages beside a workspace folder: their sources, in their own
//! namespace, are where definitions lead and what the checker sees, and
//! are never diagnosed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kda_pact_lsp::{PackageRoot, Packages};

use crate::support::{Client, find, uri, workspace};

/// One package, `kip`, whose interface is written without a
/// `(namespace ...)`, as stored module code is.
struct Kip(PathBuf);

impl Packages for Kip {
  fn of(&self, _: &Path) -> Vec<PackageRoot> {
    vec![PackageRoot {
      dir: self.0.clone(),
      namespace: "kip".to_owned(),
    }]
  }
}

/// The module's type error would be reported for a file of the workspace.
const IFACE: &str = "(interface account-protocols-v1\n  (defun enforce-reserved:bool (account:string guard:guard)))\n(module broken G (defcap G () true) (defun f:integer () (+ 1 \"a\")))\n";

const APP: &str = "(namespace 'free)\n(module app G\n  (defcap G () true)\n  (implements kip.account-protocols-v1)\n  (defun enforce-reserved:bool (account:string guard:guard) true))\n";

#[test]
fn definitions_lead_into_a_package_and_its_modules_check_the_project() {
  let packages = workspace("packages-kip", &[("account-protocols-v1.pact", IFACE)]);
  let root = workspace("packages-app", &[]);
  let mut c = Client::start_with_packages(root, Arc::new(Kip(packages.clone())));
  // A request waits for the index, so the file opened after it is checked
  // against the package.
  let probe = c.open("probe.pact", "(+ 1 2)\n");
  let _ = c.definition(&probe, find("(+ 1 2)\n", "1", 0, 0));
  let app = c.open("app.pact", APP);
  let at = find(APP, "account-protocols-v1)", 0, 1);
  let target = c.definition(&app, at).unwrap_or_else(|| panic!("no definition"));
  assert_eq!(target.uri, uri(&packages.join("account-protocols-v1.pact")));
  assert_eq!(target.range.start, find(IFACE, "account-protocols-v1", 0, 0));
  assert_eq!(c.diagnostics(&app), []);
  let package_file = c.open_existing(&packages.join("account-protocols-v1.pact"), IFACE);
  assert_eq!(c.diagnostics(&package_file), []);
  c.shutdown();
}

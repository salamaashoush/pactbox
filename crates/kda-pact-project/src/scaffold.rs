//! The project `pact new` writes: a manifest with a local network, a
//! module in the project's home namespace, a test that deploys it as the
//! REPL would, and a `.gitignore` for what `pact` keeps locally.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScaffoldFile {
  /// Relative to the project's directory.
  pub path: String,
  pub contents: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScaffoldError(pub String);

impl fmt::Display for ScaffoldError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      f,
      "`{}` cannot name a project: start with a letter, then use letters, digits, `-` or `_`",
      self.0
    )
  }
}

impl std::error::Error for ScaffoldError {}

/// The files of a new project called `name`, which is also its home
/// namespace and its module's name.
///
/// # Errors
///
/// A name that is not a letter followed by letters, digits, `-` or `_`,
/// which every place the name goes (directory, namespace, module, manifest
/// key) accepts.
pub fn scaffold(name: &str) -> Result<Vec<ScaffoldFile>, ScaffoldError> {
  let mut chars = name.chars();
  let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
    && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
  if !valid {
    return Err(ScaffoldError(name.to_owned()));
  }
  let file = |path: String, contents: String| ScaffoldFile { path, contents };
  Ok(vec![
    file("pact.toml".to_owned(), manifest(name)),
    file(format!("pact/{name}.pact"), module(name)),
    file(format!("pact/{name}.repl"), test(name)),
    file(".gitignore".to_owned(), ".pact/\ncoverage/\n".to_owned()),
  ])
}

fn manifest(name: &str) -> String {
  format!(
    r#"[project]
name = "{name}"
namespace = "{name}"
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl"]

[keysets.admin]
keys = ["deployer"]

[networks.local]
chains = "petersen"
genesis = "development"
accounts = ["alice", "bob"]
namespace = "{name}"

[networks.local.signers]
deployer = {{ dev = "alice" }}

# A real network:
#
# [networks.testnet]
# url = "https://api.testnet.chainweb-community.org"
# network-id = "testnet06"
# namespace = {{ principal = "admin" }}
# gas-payer = {{ account = "k:<public key>", signer = "deployer" }}
#
# [networks.testnet.signers]
# deployer = {{ env = "DEPLOYER_SECRET_KEY", public = "<public key>" }}
"#
  )
}

fn module(name: &str) -> String {
  format!(
    r#"(namespace "{name}")

(module {name} "{name}.admin"
  @doc "Messages by id."

  (defschema message
    text:string)

  (deftable messages:{{message}})

  (defun set-message:string (id:string text:string)
    @doc "Stores TEXT under ID."
    (write messages id {{ "text": text }}))

  (defun get-message:string (id:string)
    @doc "The text stored under ID."
    (at "text" (read messages id)))
)

(if (read-msg "upgrade")
  "Upgraded {name}"
  (create-table messages))
"#
  )
}

fn test(name: &str) -> String {
  format!(
    r#"(env-data
  {{ "admin": {{ "keys": ["admin-key"], "pred": "keys-all" }}
  , "upgrade": false }})
(env-keys ["admin-key"])

(begin-tx "Deploy {name}")
(define-namespace "{name}" (read-keyset "admin") (read-keyset "admin"))
(namespace "{name}")
(define-keyset "{name}.admin" (read-keyset "admin"))
(load "{name}.pact")
(commit-tx)

(begin-tx "Messages")
({name}.{name}.set-message "greeting" "hello")
(expect "a message reads back" "hello" ({name}.{name}.get-message "greeting"))
(commit-tx)
"#
  )
}

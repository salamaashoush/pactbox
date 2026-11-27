//! `pact key`: the keystore (`docs/plans/project-and-deploy.md` section
//! 4.3), and the keystore as a source of deploy keys.

use std::io::{BufRead as _, IsTerminal as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Subcommand;
use kda_pact_api::KeyFile;
use kda_pact_crypto::{decode_base16, encode_base16, generate_ed25519_keypair};
use kda_pact_project::{Key, Keystore, keychain};
use kda_pact_value::json::Json;

#[derive(Subcommand)]
pub(crate) enum KeyCommand {
  /// Generate a key and seal it in the keystore under a passphrase.
  New { name: String },
  /// Seal an existing key in the keystore: a key file as `pact keygen`
  /// writes it, or a kadena-cli plain key.
  Import { name: String, file: PathBuf },
  /// The keystore's keys and their public keys.
  List,
  /// A key's public key, or with --secret its secret key once the
  /// passphrase is given.
  Export {
    name: String,
    #[arg(long)]
    secret: bool,
  },
  /// Delete a key from the keystore.
  Remove { name: String },
  /// Check a key's passphrase and have the OS keychain remember it, so
  /// deploys do not ask for it.
  Unlock { name: String },
  /// Have the OS keychain forget a key's passphrase.
  Lock { name: String },
}

fn keystore() -> Result<Keystore, String> {
  Keystore::default_dir()
    .map(Keystore::new)
    .ok_or_else(|| "no configuration directory for the keystore; set PACT_HOME".to_owned())
}

/// A passphrase from the terminal without echo, or from standard input's
/// first line when it is not a terminal.
pub(crate) fn passphrase(prompt: &str) -> Result<String, String> {
  if std::io::stdin().is_terminal() {
    rpassword::prompt_password(prompt).map_err(|e| e.to_string())
  } else {
    let mut line = String::new();
    std::io::stdin()
      .lock()
      .read_line(&mut line)
      .map_err(|e| e.to_string())?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
  }
}

fn new_passphrase(name: &str) -> Result<String, String> {
  let first = passphrase(&format!("Passphrase for {name}: "))?;
  if std::io::stdin().is_terminal() && passphrase("Again: ")? != first {
    return Err("the passphrases differ".to_owned());
  }
  Ok(first)
}

/// A key file's secret: `pact keygen`'s `public`/`secret`, or kadena-cli's
/// plain key `publicKey`/`secretKey`.
fn imported(path: &Path) -> Result<[u8; 32], String> {
  let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
  if let Ok(key) = KeyFile::from_yaml(&text) {
    return Ok(key.secret);
  }
  let yaml = kda_pact_api::parse_yaml(&text).map_err(|e| format!("{}: {e}", path.display()))?;
  let field = |k: &str| yaml.get(k).and_then(Json::as_str);
  let (Some(public), Some(secret)) = (field("publicKey"), field("secretKey")) else {
    return Err(format!(
      "{}: neither a pact keygen key file nor a kadena-cli plain key",
      path.display()
    ));
  };
  let secret: [u8; 32] = decode_base16(secret.as_bytes())
    .ok()
    .and_then(|s| s.try_into().ok())
    .ok_or_else(|| format!("{}: secretKey is not a hex Ed25519 secret key", path.display()))?;
  if encode_base16(&kda_pact_crypto::ed25519_public_key(&secret)) != public {
    return Err(format!("{}: publicKey is not secretKey's", path.display()));
  }
  Ok(secret)
}

pub(crate) fn run(command: &KeyCommand) -> ExitCode {
  let outcome = keystore().and_then(|ks| match command {
    KeyCommand::New { name } => {
      let pair = generate_ed25519_keypair().map_err(|e| format!("no randomness for a key: {e}"))?;
      let pass = new_passphrase(name)?;
      let stored = ks.create(name, &pair.secret, &pass).map_err(|e| e.to_string())?;
      Ok(format!("{}  {}", stored.name, stored.public))
    },
    KeyCommand::Import { name, file } => {
      let secret = imported(file)?;
      let pass = new_passphrase(name)?;
      let stored = ks.create(name, &secret, &pass).map_err(|e| e.to_string())?;
      Ok(format!("{}  {}", stored.name, stored.public))
    },
    KeyCommand::List => Ok(
      ks.list()
        .map_err(|e| e.to_string())?
        .iter()
        .map(|k| format!("{}  {}", k.name, k.public))
        .collect::<Vec<_>>()
        .join("\n"),
    ),
    KeyCommand::Export { name, secret: false } => ks.public(name).map_err(|e| e.to_string()),
    KeyCommand::Export { name, secret: true } => {
      let pass = passphrase(&format!("Passphrase for {name}: "))?;
      ks.unlock(name, &pass)
        .map(|k| encode_base16(&k.secret))
        .map_err(|e| e.to_string())
    },
    KeyCommand::Remove { name } => {
      ks.remove(name).map_err(|e| e.to_string())?;
      keychain::forget(name)?;
      Ok(format!("Removed {name}"))
    },
    KeyCommand::Unlock { name } => {
      let pass = passphrase(&format!("Passphrase for {name}: "))?;
      ks.unlock(name, &pass).map_err(|e| e.to_string())?;
      keychain::remember(name, &pass)?;
      Ok(format!("The keychain remembers the passphrase for {name}"))
    },
    KeyCommand::Lock { name } => {
      keychain::forget(name)?;
      Ok(format!("The keychain forgot the passphrase for {name}"))
    },
  });
  match outcome {
    Ok(out) => {
      if !out.is_empty() {
        crate::outln!("{out}");
      }
      ExitCode::SUCCESS
    },
    Err(e) => {
      eprintln!("pact: {e}");
      ExitCode::FAILURE
    },
  }
}

/// A keystore key for a deploy: only its public key for a dry run;
/// otherwise unlocked with the passphrase the keychain remembers, or one
/// asked for on the terminal. With `CI` set the keystore is not opened:
/// CI signs with keys from the environment.
pub(crate) fn deploy_key(name: &str, publics_only: bool) -> Result<Key, String> {
  if std::env::var_os("CI").is_some() {
    return Err(format!(
      "keystore key `{name}` is not used with CI set; give this signer {{ env = \"VAR\" }}"
    ));
  }
  let ks = keystore()?;
  let public = ks.public(name).map_err(|e| e.to_string())?;
  if publics_only {
    return Ok(Key {
      public,
      secret: None,
      external: None,
    });
  }
  let pass = match keychain::remembered(name) {
    Some(p) => p,
    None => passphrase(&format!("Passphrase for keystore key {name}: "))?,
  };
  let secret = ks.unlock(name, &pass).map_err(|e| e.to_string())?;
  Ok(Key {
    public,
    secret: Some(secret),
    external: None,
  })
}

/// The key a `pact sign --keystore NAME` signs with.
pub(crate) fn unlock(name: &str) -> Result<KeyFile, String> {
  let ks = keystore()?;
  let pass = match keychain::remembered(name) {
    Some(p) => p,
    None => passphrase(&format!("Passphrase for {name}: "))?,
  };
  ks.unlock(name, &pass).map_err(|e| e.to_string())
}

//! Keystore passphrases remembered by the operating system's keychain
//! (macOS Keychain, Windows Credential Manager, the Linux kernel's session
//! keyring), which holds the passphrase and never the key.

use std::sync::{Arc, LazyLock};

use keyring_core::{CredentialStore, Entry};

const SERVICE: &str = "pact keystore";

fn native() -> Result<Arc<CredentialStore>, String> {
  #[cfg(target_os = "macos")]
  let store = apple_native_keyring_store::keychain::Store::new();
  #[cfg(target_os = "windows")]
  let store = windows_native_keyring_store::Store::new();
  #[cfg(target_os = "linux")]
  let store = linux_keyutils_keyring_store::Store::new();
  #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
  {
    store.map(|s| s as Arc<CredentialStore>).map_err(|e| e.to_string())
  }
  #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
  Err("no keychain on this platform".to_owned())
}

/// The native store, set once unless a store was set before (tests set a
/// mock one).
static STORE: LazyLock<Result<(), String>> = LazyLock::new(|| {
  if keyring_core::get_default_store().is_none() {
    keyring_core::set_default_store(native()?);
  }
  Ok(())
});

fn entry(key: &str) -> Result<Entry, String> {
  STORE.clone()?;
  Entry::new(SERVICE, key).map_err(|e| e.to_string())
}

/// The passphrase remembered for the keystore key `key`.
#[must_use]
pub fn remembered(key: &str) -> Option<String> {
  entry(key).ok()?.get_password().ok()
}

/// Remembers `passphrase` for the keystore key `key`.
///
/// # Errors
///
/// No keychain, or it refusing the entry.
pub fn remember(key: &str, passphrase: &str) -> Result<(), String> {
  entry(key)?.set_password(passphrase).map_err(|e| e.to_string())
}

/// Forgets the passphrase remembered for `key`, if any.
///
/// # Errors
///
/// No keychain, or it failing to delete an entry it has.
pub fn forget(key: &str) -> Result<(), String> {
  match entry(key)?.delete_credential() {
    Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
    Err(e) => Err(e.to_string()),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_passphrase_is_remembered_and_forgotten() {
    keyring_core::set_default_store(keyring_core::mock::Store::new().unwrap());
    assert_eq!(remembered("deployer"), None);
    remember("deployer", "pass").unwrap();
    assert_eq!(remembered("deployer").as_deref(), Some("pass"));
    forget("deployer").unwrap();
    assert_eq!(remembered("deployer"), None);
    forget("deployer").unwrap();
  }
}

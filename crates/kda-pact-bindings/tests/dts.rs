//! The committed declarations of each surface are the ones its list
//! writes (`UPDATE_SNAPSHOTS=1` rewrites them).

#[cfg(test)]
mod dts {
  use std::path::PathBuf;

  fn check(relative: &str, text: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative);
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
      std::fs::create_dir_all(path.parent().unwrap()).unwrap();
      std::fs::write(&path, text).unwrap();
    }
    assert_eq!(
      std::fs::read_to_string(&path).unwrap_or_default(),
      text,
      "{} is out of date (UPDATE_SNAPSHOTS=1 rewrites it)",
      path.display()
    );
  }

  #[test]
  fn runtime_declarations_are_current() {
    check(
      "../../packages/runtime/src/native.d.ts",
      &kda_pact_bindings::dts::runtime(),
    );
  }

  #[test]
  fn dev_wallet_declarations_are_current() {
    check(
      "../../packages/dev-wallet/src/native.d.ts",
      &kda_pact_bindings::dts::wallet(),
    );
  }

  #[cfg(feature = "toolchain")]
  #[test]
  fn toolchain_declarations_are_current() {
    check(
      "../../packages/toolchain/src/native.d.ts",
      &kda_pact_bindings::dts::toolchain(),
    );
  }
}

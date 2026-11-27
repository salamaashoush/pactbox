//! The runtime surface's committed declarations are the ones its list
//! writes (`UPDATE_SNAPSHOTS=1` rewrites them).

#[cfg(test)]
mod dts {
  use std::path::PathBuf;

  #[test]
  fn runtime_declarations_are_current() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/runtime/src/native.d.ts");
    let text = kda_pact_bindings::dts::runtime();
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
      std::fs::create_dir_all(path.parent().unwrap()).unwrap();
      std::fs::write(&path, &text).unwrap();
    }
    assert_eq!(
      std::fs::read_to_string(&path).unwrap_or_default(),
      text,
      "{} is out of date (UPDATE_SNAPSHOTS=1 rewrites it)",
      path.display()
    );
  }
}

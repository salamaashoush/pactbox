//! The reference's gas goldens (`pact-tests/Pact/Core/Test/GasGolden.hs`):
//! one script per native under `pact-tests/gas-goldens`, each run in a
//! fresh REPL session with the table gas model and the largest limit, and
//! the milligas the whole script used compared with
//! `goldens/builtinGas.golden`, and with `goldens/builtinGas50.golden`
//! under `DisablePact51`.

#[cfg(test)]
mod tests {
  use std::collections::BTreeSet;
  use std::path::{Path, PathBuf};
  use std::sync::Arc;

  use kda_pact_ir::Builtin;
  use kda_pact_repl::files::Memory;
  use kda_pact_repl::{Discard, Repl, ReplConfig};
  use kda_pact_vm::{Flag, Flags, GasModel};

  /// The reference's `opToFileName`: natives whose names cannot be file
  /// names.
  const OP_TO_FILE: [(&str, &str); 17] = [
    ("=", "eq"),
    ("!=", "neq"),
    ("&", "and"),
    ("*", "mult"),
    ("+", "add"),
    ("-", "sub"),
    ("/", "div"),
    ("<", "lt"),
    ("<=", "leq"),
    (">", "gt"),
    (">=", "geq"),
    ("^", "pow"),
    ("and?", "and-p"),
    ("not?", "not-p"),
    ("or?", "or-p"),
    ("|", "binary-or"),
    ("~", "binary-inverse"),
  ];

  fn file_to_op(stem: &str) -> &str {
    OP_TO_FILE.iter().find(|(_, f)| *f == stem).map_or(stem, |(op, _)| op)
  }

  fn op_to_file(op: &str) -> &str {
    OP_TO_FILE.iter().find(|(o, _)| *o == op).map_or(op, |(_, f)| f)
  }

  fn dir(test: &str) -> Option<PathBuf> {
    kda_pact_conformance::pact_tests(test).map(|p| p.join("gas-goldens"))
  }

  /// Each script's stem and path.
  fn cases(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
      let path = entry.path();
      if path.extension().is_some_and(|e| e == "repl" || e == "pact") {
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        out.push((stem, path));
      }
    }
    out.sort();
    out
  }

  /// The core natives a transaction can name under `flags`: the reference's
  /// `versionedNatives` over `coreBuiltinMap`, which leaves out overloads
  /// and drops what a fork flag disables.
  fn natives(flags: Flags) -> BTreeSet<&'static str> {
    Builtin::ALL
      .iter()
      .filter(|b| !b.is_overload())
      .map(|b| b.name())
      .filter(|n| !(flags.has(Flag::DisablePact51) && matches!(*n, "hash-poseidon" | "hash-keccak256")))
      .collect()
  }

  /// Runs a script under the name the reference's suite gives it, relative
  /// to its checkout: a stored module's spans carry that name, and loading a
  /// module charges for its stored size.
  fn run(path: &Path, flags: Flags) -> Result<u64, String> {
    let name = format!("pact-tests/gas-goldens/{}", path.file_name().unwrap().to_string_lossy());
    let files = Memory::default();
    files.insert(name.as_str(), std::fs::read_to_string(path).unwrap());
    let config = ReplConfig {
      gas_model: GasModel::Table,
      gas_limit: Some(u64::MAX),
      flags,
      files: Arc::new(files),
      ..ReplConfig::default()
    };
    let mut repl = Repl::new(config, Discard);
    repl.run_file(&name).map_err(|e| format!("{name}: {e}"))?;
    Ok(repl.milligas())
  }

  fn golden_text(dir: &Path, flags: Flags) -> String {
    let enabled = natives(flags);
    let mut lines = Vec::new();
    let mut errors = Vec::new();
    for (stem, path) in cases(dir) {
      let op = file_to_op(&stem);
      if !enabled.contains(op) {
        continue;
      }
      match run(&path, flags) {
        Ok(milligas) => lines.push(format!("{op}: {milligas}")),
        Err(e) => errors.push(e),
      }
    }
    assert!(errors.is_empty(), "scripts failed:\n{}", errors.join("\n"));
    lines.sort();
    lines.join("\n")
  }

  fn compare(test: &str, golden: &str, flags: Flags) {
    let Some(dir) = dir(test) else { return };
    let expected = std::fs::read_to_string(dir.join("goldens").join(golden)).unwrap();
    let actual = golden_text(&dir, flags);
    let expected: Vec<&str> = expected.lines().collect();
    let actual: Vec<&str> = actual.lines().collect();
    let missing: Vec<&&str> = expected.iter().filter(|l| !actual.contains(l)).collect();
    let extra: Vec<&&str> = actual.iter().filter(|l| !expected.contains(l)).collect();
    assert!(
      expected == actual,
      "{golden} differs\n  expected, not produced: {missing:?}\n  produced, not expected: {extra:?}"
    );
  }

  #[test]
  fn every_native_has_a_gas_golden() {
    let Some(dir) = dir("every_native_has_a_gas_golden") else {
      return;
    };
    let covered: BTreeSet<String> = cases(&dir).into_iter().map(|(stem, _)| stem).collect();
    let missing: Vec<&str> = natives(Flags::default())
      .into_iter()
      .filter(|n| *n != "verify-spv" && !covered.contains(op_to_file(n)))
      .collect();
    assert!(missing.is_empty(), "natives without a gas golden: {missing:?}");
  }

  #[test]
  fn gas_matches_the_latest_goldens() {
    compare("gas_matches_the_latest_goldens", "builtinGas.golden", Flags::default());
  }

  #[test]
  fn gas_matches_the_pact_5_0_goldens() {
    compare(
      "gas_matches_the_pact_5_0_goldens",
      "builtinGas50.golden",
      Flags::default().with(Flag::DisablePact51),
    );
  }
}

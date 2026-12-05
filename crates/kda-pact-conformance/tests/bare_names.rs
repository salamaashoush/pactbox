//! A native named alone at the top level of a script. The reference's
//! REPL shows the native's documentation page instead of evaluating the
//! name (`topLevelHasDocs`), so the script loads; a native without a page
//! of its own, a special form and an unknown name fail as they would in
//! code. Every case is a script the reference binary ran, with what it
//! printed (`tests/data/bare-names.txt`, recorded by
//! `oracle/bare_names.py`).

#[cfg(test)]
mod tests {
  use kda_pact_repl::{Capture, Channel, Repl, ReplConfig, ReplError};

  /// The recorded cases: label, the script's file name and what the
  /// reference printed.
  fn recorded() -> Vec<(&'static str, &'static str)> {
    include_str!("data/bare-names.txt")
      .split("=== ")
      .skip(1)
      .map(|chunk| chunk.split_once('\n').unwrap())
      .collect()
  }

  /// The source of a case, as the recorder wrote it.
  fn source(label: &str) -> (&'static str, &str) {
    match label {
      "two names" => ("case.repl", "keys-2 keys-all"),
      "repl native in a .pact file" => ("case.pact", "expect"),
      "a used module's member" => (
        "case.repl",
        "(module m g (defcap g () true) (defun keys-2 () 1))\n(use m)\nkeys-2",
      ),
      name => ("case.repl", name),
    }
  }

  #[test]
  fn a_native_named_alone_loads_as_the_reference_loads_it() {
    let cases = recorded();
    assert_eq!(cases.len(), 213, "the recording changed; update the count");
    let dir = std::env::temp_dir().join(format!("kda-pact-bare-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut failures = Vec::new();
    for (label, expected) in &cases {
      let (file, source) = source(label);
      let path = dir.join(file);
      std::fs::write(&path, format!("{source}\n")).unwrap();
      let capture = Capture::default();
      let mut repl = Repl::new(ReplConfig::default(), capture.clone());
      let result = repl.run_file(&path.to_string_lossy());
      let printed: String = capture
        .texts(Channel::Print)
        .iter()
        .flat_map(|t| [t.as_str(), "\n"])
        .collect();
      let got = match result {
        Ok(()) => format!("{printed}Load successful\n"),
        Err(e @ ReplError::Pact { .. }) => format!("{printed}{e}\n").replace(&format!("{}/", dir.display()), ""),
        Err(e) => format!("{e}"),
      };
      if got != *expected {
        failures.push(format!("{label}: printed\n{got}reference printed\n{expected}"));
      }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
      failures.is_empty(),
      "{} of {} cases:\n{}",
      failures.len(),
      cases.len(),
      failures.join("\n")
    );
  }
}

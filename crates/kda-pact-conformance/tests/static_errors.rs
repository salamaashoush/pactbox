//! The reference's `StaticErrorTests` (`pact-tests/Pact/Core/Test/StaticErrorTests.hs`):
//! programs that must fail, each with the error family and constructor it
//! must fail with. The cases are read from the driver itself.
//!
//! Each case runs as a REPL script after `(env-enable-repl-natives true)`,
//! as the driver enables them. It must fail with the error the driver
//! names, mapped onto our error kinds, and the REPL must print exactly what
//! the reference binary printed for it, notices and the error block
//! (`tests/data/static-errors.txt`, recorded by `oracle/static_errors.py`).

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::path::Path;

  use kda_pact_ir::error::ErrorCategory;
  use kda_pact_repl::{Capture, Channel, Repl, ReplConfig, ReplError};
  use kda_pact_vm::{ErrorKind, PactError};

  struct Case {
    label: String,
    family: String,
    constructor: String,
    source: String,
  }

  /// `NeatInterpolation`'s `text`: leading and trailing blank lines dropped,
  /// then the indentation common to every non-blank line.
  fn dedent(body: &str) -> String {
    let mut lines: Vec<&str> = body.split('\n').collect();
    while lines.first().is_some_and(|l| l.trim().is_empty()) {
      lines.remove(0);
    }
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
      lines.pop();
    }
    let indent = lines
      .iter()
      .filter(|l| !l.trim().is_empty())
      .map(|l| l.len() - l.trim_start_matches(' ').len())
      .min()
      .unwrap_or(0);
    lines
      .iter()
      .map(|l| l.get(indent..).unwrap_or(""))
      .collect::<Vec<_>>()
      .join("\n")
  }

  /// Replaces `$name` and `${name}` with the driver's bindings.
  fn interpolate(body: &str, bindings: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some(i) = rest.find('$') {
      out.push_str(&rest[..i]);
      let after = &rest[i + 1..];
      let (braced, after) = match after.strip_prefix('{') {
        Some(a) => (true, a),
        None => (false, after),
      };
      let n = after
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(after.len());
      let name = &after[..n];
      out.push_str(bindings.get(name).unwrap_or_else(|| panic!("unbound ${name}")));
      rest = if braced { &after[n + 1..] } else { &after[n..] };
    }
    out.push_str(rest);
    out
  }

  /// The text of a `[text|...|]` quote starting at `s`, and what follows it.
  fn quote(s: &str) -> Option<(&str, &str)> {
    let body = s.strip_prefix("[text|")?;
    let end = body.find("|]")?;
    Some((&body[..end], &body[end + 2..]))
  }

  /// A Haskell string literal starting at `s` (only `\"` escapes occur), and
  /// what follows it.
  fn string_literal(s: &str) -> Option<(String, &str)> {
    let body = s.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
      match c {
        '"' => return Some((out, &body[i + 1..])),
        '\\' => out.push(chars.next()?.1),
        c => out.push(c),
      }
    }
    None
  }

  fn bindings(hs: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut rest = hs;
    while let Some(i) = rest.find("let ") {
      rest = &rest[i + 4..];
      let Some((name, value)) = rest.split_once(" = ") else {
        continue;
      };
      if name.contains(char::is_whitespace) {
        continue;
      }
      if let Some((body, _)) = quote(value) {
        out.insert(name.to_owned(), dedent(body));
      } else if let Some(args) = value.strip_prefix("T.replicate ") {
        let (count, text) = args.split_once(' ').unwrap();
        let (text, _) = string_literal(text).unwrap();
        out.insert(name.to_owned(), text.repeat(count.parse().unwrap()));
      }
    }
    out
  }

  /// Every `("label", isFamilyError _Constructor, source)` in the driver, in
  /// order.
  fn cases(hs: &str) -> Vec<Case> {
    let bindings = bindings(hs);
    let mut out = Vec::new();
    let mut rest = hs;
    while let Some(i) = rest.find("(\"") {
      rest = &rest[i + 1..];
      let Some((label, after)) = string_literal(rest) else {
        break;
      };
      let Some(after) = after.trim_start().strip_prefix(',') else {
        continue;
      };
      let Some(pred) = after.trim_start().strip_prefix("is") else {
        continue;
      };
      let Some((family, pred)) = pred.split_once("Error _") else {
        continue;
      };
      let Some((constructor, after)) = pred.split_once(',') else {
        continue;
      };
      let after = after.trim_start();
      let (source, after) = if let Some((body, after)) = quote(after) {
        (interpolate(&dedent(body), &bindings), after)
      } else if let Some((text, after)) = string_literal(after) {
        (text, after)
      } else {
        continue;
      };
      assert!(after.trim_start().starts_with(')'), "{label}");
      out.push(Case {
        label,
        family: family.to_owned(),
        constructor: constructor.trim().to_owned(),
        source,
      });
      rest = after;
    }
    out
  }

  /// The reference's family and constructor for one of our errors. Our
  /// variants carry the reference's constructor names but for these.
  fn classify(e: &PactError) -> (&'static str, String) {
    let variant = |debug: String| {
      let end = debug.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(debug.len());
      debug[..end].to_owned()
    };
    match &e.kind {
      ErrorKind::Syntax(_) => ("Parse", "ParsingError".to_owned()),
      ErrorKind::Lower(l) => {
        let family = match l.category() {
          ErrorCategory::Desugar => "Desugar",
          ErrorCategory::Execution => "Execution",
        };
        (family, variant(format!("{:?}", l.kind)))
      },
      ErrorKind::Eval(e) => {
        let v = variant(format!("{e:?}"));
        let name = match v.as_str() {
          "ArrayOutOfBounds" => "ArrayOutOfBoundsException",
          "Arithmetic" => "ArithmeticException",
          "Enumeration" => "EnumerationError",
          "Decode" => "DecodeError",
          "FloatingPoint" => "FloatingPointError",
          "NativeArguments" => "NativeArgumentsError",
          "NativeExecution" => "NativeExecutionError",
          "RootNamespaceInstall" => "RootNamespaceInstallError",
          "Unhandled" => "EvalError",
          _ => &v,
        };
        ("Execution", name.to_owned())
      },
      ErrorKind::User(u) => ("UserRecoverable", variant(format!("{u:?}"))),
    }
  }

  /// The recorded blocks by case number.
  fn recorded() -> BTreeMap<usize, (String, String)> {
    let text = include_str!("data/static-errors.txt");
    let mut out = BTreeMap::new();
    for chunk in text.split("=== ").skip(1) {
      let (head, block) = chunk.split_once('\n').unwrap();
      let (n, label) = head.split_once(' ').unwrap();
      out.insert(n.parse().unwrap(), (label.to_owned(), block.to_owned()));
    }
    out
  }

  /// Runs a case as the binary runs a script, and what it printed first.
  fn run(dir: &Path, name: &str, source: &str) -> (Result<(), ReplError>, String) {
    let path = dir.join(name);
    std::fs::write(&path, format!("(env-enable-repl-natives true)\n{source}\n")).unwrap();
    let capture = Capture::default();
    let mut repl = Repl::new(ReplConfig::default(), capture.clone());
    let result = repl.run_file(&path.to_string_lossy());
    let printed: String = capture
      .texts(Channel::Print)
      .iter()
      .flat_map(|t| [t.as_str(), "\n"])
      .collect();
    (result, printed)
  }

  #[test]
  fn static_errors() {
    let Some(tests) = kda_pact_conformance::pact_tests("static_errors") else {
      return;
    };
    let hs = std::fs::read_to_string(tests.join("Pact/Core/Test/StaticErrorTests.hs")).unwrap();
    let cases = cases(&hs);
    let recorded = recorded();
    assert_eq!(
      cases.len(),
      recorded.len(),
      "the driver's cases changed; record them again"
    );
    let dir = std::env::temp_dir().join(format!("kda-pact-static-errors-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut failures = Vec::new();
    for (i, case) in cases.iter().enumerate() {
      let name = format!("{i:03}-{}.repl", case.label);
      let (label, expected) = &recorded[&i];
      assert_eq!(label, &case.label);
      let (result, printed) = run(&dir, &name, &case.source);
      match result {
        Err(e @ ReplError::Pact { .. }) => {
          let ReplError::Pact { error, .. } = &e else {
            unreachable!()
          };
          let (family, constructor) = classify(error);
          if (family, constructor.as_str()) != (case.family.as_str(), case.constructor.as_str()) {
            failures.push(format!(
              "{name}: expected {} {}, got {family} {constructor}: {error}",
              case.family, case.constructor
            ));
          }
          let block = format!("{printed}{e}").replace(&format!("{}/", dir.display()), "");
          if &block != expected {
            failures.push(format!("{name}: printed\n{block}\nreference printed\n{expected}"));
          }
        },
        Err(e) => failures.push(format!("{name}: {e}")),
        Ok(()) => failures.push(format!("{name}: succeeded")),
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

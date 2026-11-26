//! `ConTagGolden.hs`: the reference pins the constructor order of
//! `CoreBuiltin` and of its error types in `constructor-tag-goldens`.
//!
//! Only two of those orders are observable. A native's position in
//! `CoreBuiltin` is its index in a stored module's encoding, and so in
//! every module hash; that is checked against `CoreBuiltin.golden`, each
//! constructor named by its text in the reference's `coreBuiltinToText`
//! (the Haskell constructor names are not observable). Of the
//! error types, only the `PactError` category reaches a command result,
//! as its `type` (`pactErrorToOnChainError`); that mapping is checked for
//! each category in `PactError().golden`. The orders of `LexerError`,
//! `ParseError`, `DesugarError`, `EvalError` and `UserRecoverableError`
//! constructors are not used anywhere in the reference or in Chainweb
//! besides the golden test itself, so nothing here has to follow them.

use std::collections::BTreeMap;
use std::path::Path;

use kda_pact_db::{MemoryDb, WriteSemantics};
use kda_pact_ir::{Builtin, Locations};
use kda_pact_value::Hash;
use kda_pact_vm::{Machine, TxEnv};

/// The text of the string field `key` of a one-line JSON object.
fn field(line: &str, key: &str) -> Option<String> {
  let start = line.find(&format!("\"{key}\":\""))? + key.len() + 4;
  Some(line[start..].split('"').next()?.to_owned())
}

/// `(conName, conIndex)` of each line of a golden file, `None` for a line
/// that is neither empty nor such a pair.
fn golden(text: &str) -> Option<Vec<(String, usize)>> {
  text
    .lines()
    .filter(|l| !l.is_empty())
    .map(|l| {
      let index = usize::from_str_radix(&field(l, "conIndex")?, 16).ok()?;
      Some((field(l, "conName")?, index))
    })
    .collect()
}

fn read_golden(dir: &Path, name: &str) -> Vec<(String, usize)> {
  let path = dir.join("constructor-tag-goldens").join(name);
  let text = std::fs::read_to_string(&path).unwrap_or_default();
  match golden(&text) {
    Some(lines) if !lines.is_empty() => lines,
    _ => panic!("{}: no golden lines", path.display()),
  }
}

/// Each `CoreBuiltin` constructor's text, from the `coreBuiltinToText`
/// cases in the reference's `Builtin.hs`.
fn core_builtin_texts(source: &str) -> BTreeMap<String, String> {
  let start = source.find("coreBuiltinToText = \\case").unwrap_or(source.len());
  source[start..]
    .lines()
    .skip(1)
    .take_while(|l| l.is_empty() || l.starts_with(' '))
    .filter(|l| !l.trim_start().starts_with("--"))
    .filter_map(|l| {
      let (con, text) = l.trim().split_once(" -> \"")?;
      Some((con.to_owned(), text.strip_suffix('"')?.to_owned()))
    })
    .collect()
}

#[test]
fn natives_are_numbered_as_core_builtin_is() {
  let Some(dir) = kda_pact_conformance::pact_tests("natives_are_numbered_as_core_builtin_is") else {
    return;
  };
  let lines = read_golden(&dir, "CoreBuiltin.golden");
  let source = dir.join("../pact/Pact/Core/Builtin.hs");
  let texts = core_builtin_texts(&std::fs::read_to_string(&source).expect("the reference's Builtin.hs"));
  assert_eq!(lines.len(), Builtin::ALL.len());
  assert_eq!(texts.len(), Builtin::ALL.len());
  for (i, (con_name, index)) in lines.iter().enumerate() {
    assert_eq!(*index, i, "{con_name}");
    let b = Builtin::from_ordinal(u8::try_from(*index).expect("an index below 256")).expect("a native");
    assert_eq!(usize::from(b.ordinal()), *index);
    assert_eq!(
      Some(b.name()),
      texts.get(con_name).map(String::as_str),
      "native {index}, {con_name}"
    );
  }
}

/// The result `type` of a transaction failing in each category the
/// reference's `PactError` has, as `pactErrorToOnChainError` names it.
/// A verifier plugin's failure (`PEVerifierError`, `EvalError`) is
/// Chainweb's, reported by `kda-pact-network`.
#[test]
fn error_categories_reach_results_as_the_reference_names_them() {
  let Some(dir) = kda_pact_conformance::pact_tests("error_categories_reach_results_as_the_reference_names_them") else {
    return;
  };
  let lines = read_golden(&dir, "PactError().golden");
  let categories: Vec<&str> = lines.iter().map(|(n, _)| n.as_str()).collect();
  assert_eq!(
    categories,
    [
      "PELexerError",
      "PEParseError",
      "PEDesugarError",
      "PEExecutionError",
      "PEUserRecoverableError",
      "PEVerifierError"
    ]
  );
  let cases = [
    ("PELexerError", "\"unterminated", "SyntaxError"),
    ("PEParseError", "(defun)", "SyntaxError"),
    ("PEDesugarError", "(no-such-name 1)", "EvalError"),
    ("PEExecutionError", "(at 5 [1])", "EvalError"),
    ("PEUserRecoverableError", "(enforce false \"no\")", "TxFailure"),
  ];
  for (category, code, expected) in cases {
    let mut m = Machine::new(
      Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Line)),
      TxEnv::new(Hash(Vec::new().into())),
    );
    let error = m.exec(code).result.expect_err(category);
    assert_eq!(error.on_chain_type(), expected, "{category}: {code}");
  }
}

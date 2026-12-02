//! Pact names as TypeScript names. Pact identifiers allow characters
//! TypeScript's do not (`-`, `?`, `!`, `*`, ...); each is a word break.

use std::fmt::Write as _;

/// `get-balance` as `getBalance`: the words after the first start upper
/// case, the rest of each word kept as written. Leading digits and
/// TypeScript reserved words are made valid identifiers.
pub(crate) fn camel(name: &str) -> String {
  let raw = join(name, |i, word| if i == 0 { word.to_owned() } else { upper_first(word) });
  sanitize_ident(raw)
}

/// `coin-schema` as `CoinSchema`. Leading digits and TypeScript reserved
/// words are made valid identifiers.
pub(crate) fn pascal(name: &str) -> String {
  let raw = join(name, |_, word| upper_first(word));
  sanitize_ident(raw)
}

/// A capability's name in its own case, each break an underscore:
/// `TRANSFER-XCHAIN` as `TRANSFER_XCHAIN`.
pub(crate) fn capability(name: &str) -> String {
  let raw = words(name).collect::<Vec<_>>().join("_");
  sanitize_ident(raw)
}

/// A parameter's name: camel case, with `_` after a word TypeScript
/// reserves.
pub(crate) fn parameter(name: &str) -> String {
  camel(name)
}

fn sanitize_ident(mut ident: String) -> String {
  if ident.is_empty() {
    return ident;
  }
  if ident.chars().next().is_some_and(|c| c.is_ascii_digit()) {
    ident.insert(0, '_');
  }
  if RESERVED.contains(&ident.as_str()) {
    ident.push('_');
  }
  ident
}

/// A property key: the name itself when it is an identifier, else quoted.
pub(crate) fn property(name: &str) -> String {
  if is_identifier(name) {
    name.to_owned()
  } else {
    quoted(name)
  }
}

/// A JavaScript string literal.
pub(crate) fn quoted(text: &str) -> String {
  let mut out = String::with_capacity(text.len() + 2);
  out.push('"');
  for c in text.chars() {
    match c {
      '"' => out.push_str("\\\""),
      '\\' => out.push_str("\\\\"),
      '\n' => out.push_str("\\n"),
      '\r' => out.push_str("\\r"),
      '\t' => out.push_str("\\t"),
      '\u{2028}' => out.push_str("\\u2028"),
      '\u{2029}' => out.push_str("\\u2029"),
      c if c.is_control() => {
        let _ = write!(out, "\\u{:04x}", u32::from(c));
      },
      c => out.push(c),
    }
  }
  out.push('"');
  out
}

pub(crate) fn is_identifier(name: &str) -> bool {
  let mut chars = name.chars();
  chars.next().is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
    && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

fn words(name: &str) -> impl Iterator<Item = &str> {
  name
    .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
    .filter(|w| !w.is_empty())
}

fn join(name: &str, word: impl Fn(usize, &str) -> String) -> String {
  words(name).enumerate().map(|(i, w)| word(i, w)).collect()
}

fn upper_first(word: &str) -> String {
  let mut chars = word.chars();
  chars
    .next()
    .map(|c| c.to_uppercase().chain(chars).collect())
    .unwrap_or_default()
}

/// Words a TypeScript parameter cannot be named in strict mode.
const RESERVED: &[&str] = &[
  "arguments",
  "await",
  "break",
  "case",
  "catch",
  "class",
  "const",
  "continue",
  "debugger",
  "default",
  "delete",
  "do",
  "else",
  "enum",
  "eval",
  "export",
  "extends",
  "false",
  "finally",
  "for",
  "function",
  "if",
  "implements",
  "import",
  "in",
  "instanceof",
  "interface",
  "let",
  "new",
  "null",
  "package",
  "private",
  "protected",
  "public",
  "return",
  "static",
  "super",
  "switch",
  "this",
  "throw",
  "true",
  "try",
  "typeof",
  "var",
  "void",
  "while",
  "with",
  "yield",
];

#[cfg(test)]
mod tests {
  use super::{camel, capability, parameter, pascal, property, quoted};

  #[test]
  fn pact_names_become_typescript_names() {
    assert_eq!(camel("get-balance"), "getBalance");
    assert_eq!(camel("transfer-create"), "transferCreate");
    assert_eq!(camel("enforce-unit?"), "enforceUnit");
    assert_eq!(camel("TRANSFER-mgr"), "TRANSFERMgr");
    assert_eq!(camel("x->y"), "xY");
    assert_eq!(pascal("coin-schema"), "CoinSchema");
    assert_eq!(capability("TRANSFER_XCHAIN"), "TRANSFER_XCHAIN");
    assert_eq!(capability("ROTATE-MGR"), "ROTATE_MGR");
    assert_eq!(parameter("default"), "default_");
    assert_eq!(parameter("account-name"), "accountName");
    assert_eq!(property("balance"), "balance");
    assert_eq!(property("account-name"), "\"account-name\"");
    assert_eq!(quoted("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
  }
}

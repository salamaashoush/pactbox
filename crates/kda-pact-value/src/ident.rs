//! The reference's character classes and its two identifier grammars.
//!
//! Text from outside a module (keyset names, principals, JSON) is parsed by
//! two families of reference parsers. The attoparsec ones (keyset names,
//! principals) are token parsers: an identifier swallows the whitespace
//! after it, and `true`/`false` are reserved. The megaparsec ones
//! (qualified names, module names, predicate names) are plain and must
//! consume the whole input.

use kda_pact_crypto::decode_base64url;
use kda_pact_syntax::chars::{is_alpha_num, is_letter, is_space};

use crate::names::{FullyQualifiedName, Hash, ModuleHash, ModuleName, NamespaceName, QualifiedName, TableName};

const SYMBOLS: &str = "%#+-_&$@<>=^?*!|/~";

fn is_ident_start(c: char) -> bool {
  is_letter(c) || SYMBOLS.contains(c)
}

fn is_ident_char(c: char) -> bool {
  is_ident_start(c) || c.is_ascii_digit()
}

/// Byte length of the identifier at the start of `s`, zero if none.
fn ident_len(s: &str) -> usize {
  let mut chars = s.char_indices();
  match chars.next() {
    Some((_, c)) if is_ident_start(c) => {},
    _ => return 0,
  }
  chars.find(|&(_, c)| !is_ident_char(c)).map_or(s.len(), |(i, _)| i)
}

fn is_ident(s: &str) -> bool {
  !s.is_empty() && ident_len(s) == s.len()
}

/// A cursor for the attoparsec token grammar. It is `Copy`, so a failed
/// alternative backtracks by keeping the old cursor.
#[derive(Clone, Copy)]
pub(crate) struct Tokens<'a> {
  rest: &'a str,
}

impl<'a> Tokens<'a> {
  pub(crate) fn new(s: &'a str) -> Self {
    Self { rest: s }
  }

  pub(crate) fn rest(self) -> &'a str {
    self.rest
  }

  pub(crate) fn at_end(self) -> bool {
    self.rest.is_empty()
  }

  fn skip_space(&mut self) {
    self.rest = self.rest.trim_start_matches(is_space);
  }

  /// `ident style`: an identifier that is not `true` or `false`, then any
  /// whitespace. Returns the identifier without the whitespace.
  pub(crate) fn ident(&mut self) -> Option<&'a str> {
    let n = ident_len(self.rest);
    let name = &self.rest[..n];
    if n == 0 || name == "true" || name == "false" {
      return None;
    }
    self.rest = &self.rest[n..];
    self.skip_space();
    Some(name)
  }

  /// `dot`: a `.` and any whitespace after it.
  pub(crate) fn dot(&mut self) -> bool {
    self.punct('.')
  }

  /// A bare character with no whitespace handling.
  pub(crate) fn char(&mut self, c: char) -> bool {
    match self.rest.strip_prefix(c) {
      Some(rest) => {
        self.rest = rest;
        true
      },
      None => false,
    }
  }

  fn punct(&mut self, c: char) -> bool {
    if self.char(c) {
      self.skip_space();
      true
    } else {
      false
    }
  }

  /// Exactly `n` characters satisfying `pred`.
  pub(crate) fn count(&mut self, n: usize, pred: impl Fn(char) -> bool) -> Option<&'a str> {
    let mut end = 0;
    let mut chars = self.rest.char_indices();
    for _ in 0..n {
      let (i, c) = chars.next()?;
      if !pred(c) {
        return None;
      }
      end = i + c.len_utf8();
    }
    let taken = &self.rest[..end];
    self.rest = &self.rest[end..];
    Some(taken)
  }
}

/// Splits `s` on dots into between one and `max` identifiers.
fn dotted(s: &str, max: usize) -> Option<Vec<&str>> {
  let parts: Vec<&str> = s.split('.').collect();
  (parts.len() <= max && parts.iter().all(|p| is_ident(p))).then_some(parts)
}

/// A name as the reference's `parsedTyNameParser` reads it: a bare name, or
/// a member of a module with an optional namespace.
pub(crate) enum ParsedTyName {
  Bare(String),
  Qualified(QualifiedName),
}

pub(crate) fn parse_parsed_ty_name(s: &str) -> Option<ParsedTyName> {
  let parts = dotted(s, 3)?;
  Some(match parts.as_slice() {
    [n] => ParsedTyName::Bare((*n).to_owned()),
    rest => ParsedTyName::Qualified(qualified(rest)?),
  })
}

fn qualified(parts: &[&str]) -> Option<QualifiedName> {
  match parts {
    [m, n] => Some(QualifiedName {
      name: (*n).into(),
      module: ModuleName::new(*m, None),
    }),
    [ns, m, n] => Some(QualifiedName {
      name: (*n).into(),
      module: ModuleName::new(*m, Some(NamespaceName((*ns).into()))),
    }),
    _ => None,
  }
}

impl ModuleName {
  /// The reference's `parseModuleName`: `m` or `ns.m`.
  #[must_use]
  pub fn parse(s: &str) -> Option<Self> {
    match dotted(s, 2)?.as_slice() {
      [m] => Some(Self::new(*m, None)),
      [ns, m] => Some(Self::new(*m, Some(NamespaceName((*ns).into())))),
      _ => None,
    }
  }
}

impl QualifiedName {
  /// The reference's `parseQualifiedName`: `m.n` or `ns.m.n`.
  #[must_use]
  pub fn parse(s: &str) -> Option<Self> {
    qualified(&dotted(s, 3)?)
  }
}

impl ModuleHash {
  /// A module hash in its unpadded base64url text form, as the reference's
  /// name parsers accept it inside braces.
  fn parse_braced(s: &str) -> Option<(Self, &str)> {
    let inner = s.strip_prefix('{')?;
    let end = inner
      .find(|c: char| !(is_alpha_num(c) || c == '-' || c == '_'))
      .unwrap_or(inner.len());
    if end == 0 {
      return None;
    }
    let rest = inner[end..].strip_prefix('}')?;
    let bytes = decode_base64url(&inner.as_bytes()[..end]).ok()?;
    Some((Self(Hash(bytes.into())), rest))
  }
}

impl FullyQualifiedName {
  /// The reference's `parseFullyQualifiedName`: `m.n.{hash}` or
  /// `ns.m.n.{hash}`.
  #[must_use]
  pub fn parse(s: &str) -> Option<Self> {
    let (names, _) = s.split_once(".{")?;
    let (hash, rest) = ModuleHash::parse_braced(&s[names.len() + 1..])?;
    if !rest.is_empty() {
      return None;
    }
    let q = qualified(&dotted(names, 3)?)?;
    Some(Self {
      module: q.module,
      name: q.name,
      hash,
    })
  }
}

impl TableName {
  /// The JSON-safe form `m:t` or `ns.m:t`.
  #[must_use]
  pub fn parse_json_safe(s: &str) -> Option<Self> {
    let (module, name) = s.split_once(':')?;
    if !is_ident(name) {
      return None;
    }
    Some(Self {
      name: name.into(),
      module: ModuleName::parse(module)?,
    })
  }

  /// `jsonSafeRenderTableName`.
  #[must_use]
  pub fn render_json_safe(&self) -> String {
    format!("{}:{}", self.module, self.name)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn token_idents_reserve_booleans_and_eat_whitespace() {
    let mut t = Tokens::new("abc  .x");
    assert_eq!(t.ident(), Some("abc"));
    assert!(t.dot());
    assert_eq!(t.ident(), Some("x"));
    assert!(t.at_end());
    assert_eq!(Tokens::new("true").ident(), None);
    assert_eq!(Tokens::new("trueish").ident(), Some("trueish"));
    assert_eq!(Tokens::new("1a").ident(), None);
  }

  #[test]
  fn name_grammars() {
    assert_eq!(ModuleName::parse("ns.m").map(|m| m.to_string()), Some("ns.m".into()));
    assert!(ModuleName::parse("a.b.c").is_none());
    assert!(ModuleName::parse("a.").is_none());
    assert_eq!(QualifiedName::parse("m.f").map(|q| q.to_string()), Some("m.f".into()));
    assert!(QualifiedName::parse("f").is_none());
    assert!(matches!(parse_parsed_ty_name("keys-all"), Some(ParsedTyName::Bare(_))));
    assert_eq!(
      TableName::parse_json_safe("ns.m:t").map(|t| t.render_json_safe()),
      Some("ns.m:t".into())
    );
    let fqn = FullyQualifiedName::parse("ns.m.C.{DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g}").unwrap();
    assert_eq!(fqn.to_string(), "ns.m.C");
    assert_eq!(fqn.hash.0.0.len(), 32);
  }
}

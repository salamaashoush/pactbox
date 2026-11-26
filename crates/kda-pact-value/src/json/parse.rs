//! Reading JSON text as aeson's `eitherDecode` does, failures included:
//! a byte-level tokenizer whose messages name the input that follows the
//! failure (`Unexpected "1}", expecting :`), which the reference returns
//! to API clients and records in failed results.
//!
//! The input is bytes, not text: only string literals are checked for
//! UTF-8, so a stray non-ASCII byte elsewhere is an unexpected token.

use std::collections::BTreeMap;
use std::fmt;

use super::decode::Json;
use crate::show;

/// Why bytes do not begin with a JSON value: aeson's message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntaxError(pub String);

impl fmt::Display for SyntaxError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

impl std::error::Error for SyntaxError {}

/// A value read from the start of some bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Leading {
  pub json: Json,
  /// Whether anything but whitespace follows the value. aeson reports this
  /// as `Trailing garbage` only once the value has decoded into the type
  /// asked for, so the caller decides when it matters.
  pub trailing: bool,
}

impl Json {
  /// Parses a complete JSON text, surrounding whitespace allowed.
  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    Self::read(text.as_bytes()).ok().filter(|l| !l.trailing).map(|l| l.json)
  }

  /// Reads the JSON value at the start of `bytes`, after any whitespace.
  ///
  /// # Errors
  ///
  /// aeson's message for the first byte that cannot continue a value.
  pub fn read(bytes: &[u8]) -> Result<Leading, SyntaxError> {
    let mut p = Parser { s: bytes, pos: 0 };
    let json = p.value()?;
    p.ws();
    Ok(Leading {
      json,
      trailing: p.pos < bytes.len(),
    })
  }
}

type Parsed<T> = Result<T, SyntaxError>;

fn err<T>(message: impl Into<String>) -> Parsed<T> {
  Err(SyntaxError(message.into()))
}

const END_OF_STRING: &str = "Unexpected end-of-input while parsing string literal";
const END_OF_NUMBER: &str = "Unexpected end-of-input while parsing number literal";

/// `show` of a `Data.Text` decoding failure, which is what aeson reports
/// for any string literal it cannot unescape or decode as UTF-8.
const INVALID_STRING: &str = "Cannot decode input: Data.Text.Internal.Encoding.decodeUtf8: Invalid UTF-8 stream";

struct Parser<'a> {
  s: &'a [u8],
  pos: usize,
}

impl Parser<'_> {
  fn ws(&mut self) {
    while matches!(self.s.get(self.pos), Some(b' ' | b'\t' | b'\n' | b'\r')) {
      self.pos += 1;
    }
  }

  fn peek(&self) -> Option<u8> {
    self.s.get(self.pos).copied()
  }

  /// aeson's `Unexpected <up to 30 bytes, shown>, expecting <what>`.
  fn unexpected<T>(&self, at: usize, expecting: &str) -> Parsed<T> {
    let end = self.s.len().min(at + 30);
    err(format!(
      "Unexpected {}, expecting {expecting}",
      show::bytes(&self.s[at..end])
    ))
  }

  fn end_of_input<T>(expecting: &str) -> Parsed<T> {
    err(format!("Unexpected end-of-input, expecting {expecting}"))
  }

  fn value(&mut self) -> Parsed<Json> {
    self.ws();
    if self.pos == self.s.len() {
      return Self::end_of_input("JSON value");
    }
    self.token()
  }

  /// The value starting at the current, non-space byte.
  fn token(&mut self) -> Parsed<Json> {
    kda_pact_syntax::stack::grow(|| self.token_inner())
  }

  fn token_inner(&mut self) -> Parsed<Json> {
    let start = self.pos;
    let rest = &self.s[start..];
    let literal = |word: &[u8], json: Json| rest.starts_with(word).then_some((word.len(), json));
    let found = match self.s[start] {
      b'{' => {
        self.pos += 1;
        return self.object();
      },
      b'[' => {
        self.pos += 1;
        return self.array();
      },
      b'"' => {
        self.pos += 1;
        return self.string().map(Json::String);
      },
      b'-' | b'0'..=b'9' => return self.number(),
      b'n' => literal(b"null", Json::Null),
      b't' => literal(b"true", Json::Bool(true)),
      b'f' => literal(b"false", Json::Bool(false)),
      _ => None,
    };
    match found {
      Some((len, json)) => {
        self.pos += len;
        Ok(json)
      },
      None => self.unexpected(start, "JSON value"),
    }
  }

  fn array(&mut self) -> Parsed<Json> {
    let mut items = Vec::new();
    self.ws();
    match self.peek() {
      None => return Self::end_of_input("JSON value or ]"),
      Some(b']') => {
        self.pos += 1;
        return Ok(Json::Array(items));
      },
      Some(_) => items.push(self.token()?),
    }
    loop {
      self.ws();
      match self.peek() {
        None => return Self::end_of_input(", or ]"),
        Some(b']') => {
          self.pos += 1;
          return Ok(Json::Array(items));
        },
        Some(b',') => {
          self.pos += 1;
          items.push(self.value()?);
        },
        Some(_) => return self.unexpected(self.pos, ", or ]"),
      }
    }
  }

  fn object(&mut self) -> Parsed<Json> {
    let mut members = BTreeMap::new();
    self.ws();
    match self.peek() {
      None => return Self::end_of_input("record key literal or }"),
      Some(b'}') => {
        self.pos += 1;
        return Ok(Json::Object(members));
      },
      Some(b'"') => self.pos += 1,
      Some(_) => return self.unexpected(self.pos, "record key literal or }"),
    }
    loop {
      let key = self.string()?;
      self.ws();
      match self.peek() {
        None => return Self::end_of_input(":"),
        Some(b':') => self.pos += 1,
        Some(_) => return self.unexpected(self.pos, ":"),
      }
      let value = self.value()?;
      members.entry(key).or_insert(value);
      self.ws();
      match self.peek() {
        None => return Self::end_of_input(", or }"),
        Some(b'}') => {
          self.pos += 1;
          return Ok(Json::Object(members));
        },
        Some(b',') => {
          let comma = self.pos;
          self.pos += 1;
          self.ws();
          match self.peek() {
            None => return Self::end_of_input("key literal"),
            Some(b'"') => self.pos += 1,
            // aeson shows the input from the comma, not from the byte it
            // could not take.
            Some(_) => return self.unexpected(comma, "key literal"),
          }
        },
        Some(_) => return self.unexpected(self.pos, ", or }"),
      }
    }
  }

  /// A string literal after its opening quote. The whole literal is found
  /// before any of it is decoded, so a literal that never closes reports
  /// that rather than a bad escape inside it.
  fn string(&mut self) -> Parsed<String> {
    let start = self.pos;
    let mut plain = true;
    loop {
      let Some(b) = self.peek() else {
        return err(END_OF_STRING);
      };
      self.pos += 1;
      match b {
        b'"' => break,
        b'\\' => {
          plain = false;
          if self.peek().is_none() {
            return err(END_OF_STRING);
          }
          self.pos += 1;
        },
        // The byte after a backslash is taken whatever it is, so an escaped
        // control character fails in decoding rather than here.
        0..0x20 => return err("Unespected control character while parsing string literal"),
        0x80.. => plain = false,
        _ => {},
      }
    }
    let body = &self.s[start..self.pos - 1];
    if plain {
      // Only ASCII, no escapes.
      return Ok(body.iter().map(|&b| char::from(b)).collect());
    }
    unescape(body).ok_or_else(|| SyntaxError(INVALID_STRING.to_owned()))
  }

  fn digits(&mut self) -> usize {
    let start = self.pos;
    while self.peek().is_some_and(|b| b.is_ascii_digit()) {
      self.pos += 1;
    }
    self.pos - start
  }

  /// A number, its text kept. aeson shows an unexpected byte as a number
  /// where the integer or fraction should start, and as a character where
  /// the exponent should.
  fn number(&mut self) -> Parsed<Json> {
    let start = self.pos;
    if self.peek() == Some(b'-') {
      self.pos += 1;
    }
    match self.peek() {
      None => return err(END_OF_NUMBER),
      Some(b'0') => {
        self.pos += 1;
        if self.peek().is_some_and(|b| b.is_ascii_digit()) {
          return err("Number literal with leading zero");
        }
      },
      Some(b'1'..=b'9') => {
        self.digits();
      },
      Some(b) => return err(format!("Unexpected {b} while parsing number literal")),
    }
    if self.peek() == Some(b'.') {
      self.pos += 1;
      match self.peek() {
        None => return err(END_OF_NUMBER),
        Some(b) if b.is_ascii_digit() => {
          self.digits();
        },
        Some(b) => return err(format!("Unexpected {b} while parsing number literal")),
      }
    }
    if matches!(self.peek(), Some(b'e' | b'E')) {
      self.pos += 1;
      if matches!(self.peek(), Some(b'+' | b'-')) {
        self.pos += 1;
      }
      match self.peek() {
        None => return err(END_OF_NUMBER),
        Some(b) if b.is_ascii_digit() => {
          self.digits();
        },
        Some(b) => {
          return err(format!(
            "Unexpected {} while parsing number literal",
            show::char(char::from(b))
          ));
        },
      }
    }
    let text = &self.s[start..self.pos];
    Ok(Json::Number(text.iter().map(|&b| char::from(b)).collect()))
  }
}

fn hex4(s: &[u8]) -> Option<u32> {
  let digits = s.get(..4)?;
  digits
    .iter()
    .try_fold(0, |acc, &b| char::from(b).to_digit(16).map(|d| acc << 4 | d))
}

/// A string literal's body with its escapes resolved, if it is valid UTF-8
/// and every escape is well formed.
fn unescape(body: &[u8]) -> Option<String> {
  let mut out = Vec::with_capacity(body.len());
  let mut i = 0;
  while i < body.len() {
    let b = body[i];
    i += 1;
    if b != b'\\' {
      out.push(b);
      continue;
    }
    let e = *body.get(i)?;
    i += 1;
    let c = match e {
      b'"' => '"',
      b'\\' => '\\',
      b'/' => '/',
      b'b' => '\u{8}',
      b'f' => '\u{c}',
      b'n' => '\n',
      b'r' => '\r',
      b't' => '\t',
      b'u' => {
        let hi = hex4(&body[i..])?;
        i += 4;
        match hi {
          0xd800..0xdc00 => {
            if body.get(i..i + 2)? != b"\\u" {
              return None;
            }
            let lo = hex4(&body[i + 2..])?;
            i += 6;
            if !(0xdc00..0xe000).contains(&lo) {
              return None;
            }
            char::from_u32(0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00))?
          },
          _ => char::from_u32(hi)?,
        }
      },
      _ => return None,
    };
    let mut buf = [0u8; 4];
    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
  }
  // Escapes write whole characters, so the result is valid exactly when
  // every raw run in the literal is.
  String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
  use super::{Json, Leading, SyntaxError};

  fn error(bytes: &[u8]) -> String {
    match Json::read(bytes) {
      Err(SyntaxError(m)) => m,
      Ok(l) => panic!("{:?} read as {l:?}", String::from_utf8_lossy(bytes)),
    }
  }

  fn read(bytes: &[u8]) -> Leading {
    Json::read(bytes).unwrap_or_else(|e| panic!("{:?}: {e}", String::from_utf8_lossy(bytes)))
  }

  #[test]
  fn end_of_input_names_what_was_expected() {
    for (input, expected) in [
      (&b""[..], "Unexpected end-of-input, expecting JSON value"),
      (b"  ", "Unexpected end-of-input, expecting JSON value"),
      (b"{", "Unexpected end-of-input, expecting record key literal or }"),
      (b"  {  ", "Unexpected end-of-input, expecting record key literal or }"),
      (b"{\"a\"", "Unexpected end-of-input, expecting :"),
      (b"{\"a\":", "Unexpected end-of-input, expecting JSON value"),
      (b"{\"a\":1", "Unexpected end-of-input, expecting , or }"),
      (b"{\"a\":1,", "Unexpected end-of-input, expecting key literal"),
      (b"[", "Unexpected end-of-input, expecting JSON value or ]"),
      (b"[1", "Unexpected end-of-input, expecting , or ]"),
      (b"[1,", "Unexpected end-of-input, expecting JSON value"),
    ] {
      assert_eq!(error(input), expected, "{input:?}");
    }
  }

  #[test]
  fn unexpected_input_is_shown_up_to_thirty_bytes() {
    for (input, expected) in [
      (&b"}"[..], r#"Unexpected "}", expecting JSON value"#),
      (b"tru", r#"Unexpected "tru", expecting JSON value"#),
      (b"nul ", r#"Unexpected "nul ", expecting JSON value"#),
      (b"{\"a\":}", r#"Unexpected "}", expecting JSON value"#),
      (b"{\"a\" 1}", r#"Unexpected "1}", expecting :"#),
      (b"{\"a\":1 2}", r#"Unexpected "2}", expecting , or }"#),
      (b"{\"a\":1,}", r#"Unexpected ",}", expecting key literal"#),
      (b"{\"a\":1,  x", r#"Unexpected ",  x", expecting key literal"#),
      (b"{a}", r#"Unexpected "a}", expecting record key literal or }"#),
      (b"[1,]", r#"Unexpected "]", expecting JSON value"#),
      (b"[1 2]", r#"Unexpected "2]", expecting , or ]"#),
      (b"[}", r#"Unexpected "}", expecting JSON value"#),
      (
        b"[0123456789012345678901234567890123456789",
        "Number literal with leading zero",
      ),
      (
        b"xxxxxxxxxxyyyyyyyyyyzzzzzzzzzz-tail",
        r#"Unexpected "xxxxxxxxxxyyyyyyyyyyzzzzzzzzzz", expecting JSON value"#,
      ),
    ] {
      assert_eq!(error(input), expected, "{input:?}");
    }
  }

  #[test]
  fn unexpected_bytes_are_shown_as_haskell_shows_them() {
    assert_eq!(error("é".as_bytes()), r#"Unexpected "\195\169", expecting JSON value"#);
    assert_eq!(error(b"\xff"), r#"Unexpected "\255", expecting JSON value"#);
    assert_eq!(error(b"\x0e"), r#"Unexpected "\SO", expecting JSON value"#);
    assert_eq!(error(b"\x0eH"), r#"Unexpected "\SO\&H", expecting JSON value"#);
    assert_eq!(error(b"\xc3\xa91"), r#"Unexpected "\195\169\&1", expecting JSON value"#);
    assert_eq!(error(b"[\"a\"\x7f]"), r#"Unexpected "\DEL]", expecting , or ]"#);
  }

  #[test]
  fn strings_report_their_own_failures() {
    let invalid = "Cannot decode input: Data.Text.Internal.Encoding.decodeUtf8: Invalid UTF-8 stream";
    for (input, expected) in [
      (&b"\"abc"[..], "Unexpected end-of-input while parsing string literal"),
      (b"\"abc\\", "Unexpected end-of-input while parsing string literal"),
      (b"\"\\x", "Unexpected end-of-input while parsing string literal"),
      (b"{\"a", "Unexpected end-of-input while parsing string literal"),
      (b"\"a\nb\"", "Unespected control character while parsing string literal"),
      (
        b"\"\\n\x01\"",
        "Unespected control character while parsing string literal",
      ),
      (
        b"\"\xc3\xa9\t\"",
        "Unespected control character while parsing string literal",
      ),
      (b"\"\\\x01\"", invalid),
      (b"\"\\x\"", invalid),
      (b"\"\\u12\"", invalid),
      (b"\"\\u12g4\"", invalid),
      (b"\"\\udc00\"", invalid),
      (b"\"\\ud800\"", invalid),
      (b"\"\\ud800x\"", invalid),
      (b"\"\\ud800\\u0041\"", invalid),
      (b"\"\xff\"", invalid),
      (b"\"\xc0\x80\"", invalid),
      (b"\"\xed\xa0\x80\"", invalid),
      (b"\"\xf4\x90\x80\x80\"", invalid),
      (b"\"\xc3\"", invalid),
      (b"{\"\\q\":1}", invalid),
    ] {
      assert_eq!(error(input), expected, "{input:?}");
    }
  }

  #[test]
  fn strings_decode_escapes() {
    let text = |bytes: &[u8]| match &read(bytes).json {
      Json::String(s) => s.clone(),
      other => panic!("{other:?}"),
    };
    assert_eq!(
      text(br#""a\"\\\/\b\f\n\r\t\u00e9\uD83D\uDE00""#),
      "a\"\\/\u{8}\u{c}\n\r\té\u{1F600}"
    );
    assert_eq!(text(b"\"\\u0000\""), "\u{0}");
    assert_eq!(text("\"é\\t\"".as_bytes()), "é\t");
  }

  #[test]
  fn numbers_report_the_byte_they_stop_at() {
    for (input, expected) in [
      (&b"-"[..], "Unexpected end-of-input while parsing number literal"),
      (b"-x", "Unexpected 120 while parsing number literal"),
      (b"01", "Number literal with leading zero"),
      (b"-01", "Number literal with leading zero"),
      (b"1.", "Unexpected end-of-input while parsing number literal"),
      (b"1.e5", "Unexpected 101 while parsing number literal"),
      (b"1e", "Unexpected end-of-input while parsing number literal"),
      (b"1e+", "Unexpected end-of-input while parsing number literal"),
      (b"1ex", "Unexpected 'x' while parsing number literal"),
      (b"1e+x", "Unexpected 'x' while parsing number literal"),
      (b"1e\xff", r"Unexpected '\255' while parsing number literal"),
    ] {
      assert_eq!(error(input), expected, "{input:?}");
    }
    for (input, text) in [(&b"0"[..], "0"), (b"-0.5e+3", "-0.5e+3"), (b"12E-2", "12E-2")] {
      assert_eq!(read(input).json, Json::Number(text.to_owned()));
    }
  }

  #[test]
  fn trailing_input_is_left_to_the_caller() {
    assert!(!read(b" {} \n").trailing);
    assert!(read(b"{} x").trailing);
    assert!(read(b"1}").trailing);
    assert!(read(b"nullx").trailing);
    assert_eq!(Json::parse("{} x"), None);
    assert_eq!(Json::parse(" [] "), Some(Json::Array(Vec::new())));
  }

  #[test]
  fn duplicate_keys_keep_the_first() {
    let j = read(br#"{"a":1,"a":2}"#).json;
    assert_eq!(j.get("a"), Some(&Json::Number("1".to_owned())));
  }
}

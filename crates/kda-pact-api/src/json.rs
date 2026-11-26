//! Writing JSON in a fixed field order, and reading it with aeson's error
//! messages and paths (`Error in $.signers[0]: key "pubKey" not found`),
//! which the reference returns to clients and records in failed results.

use std::collections::BTreeMap;
use std::fmt;

use kda_pact_value::json::{Json, decimal_from_number, legacy_key_order};
pub(crate) use kda_pact_value::json::{array, string};
use kda_pact_value::{PactValue, show};

/// An object written in the order its fields are added.
pub(crate) struct ObjectWriter<'a> {
  out: &'a mut String,
  first: bool,
}

impl<'a> ObjectWriter<'a> {
  pub(crate) fn new(out: &'a mut String) -> Self {
    out.push('{');
    Self { out, first: true }
  }

  /// Starts a field; the caller writes its value into the returned buffer.
  pub(crate) fn key(&mut self, key: &str) -> &mut String {
    if !self.first {
      self.out.push(',');
    }
    self.first = false;
    string(self.out, key);
    self.out.push(':');
    self.out
  }

  pub(crate) fn finish(self) {
    self.out.push('}');
  }
}

pub(crate) fn optional_string(out: &mut String, s: Option<&str>) {
  match s {
    Some(s) => string(out, s),
    None => out.push_str("null"),
  }
}

/// Writes a parsed document back out. Numbers keep the text they were read
/// with and object keys come out in ascending order, as aeson writes a
/// `Value`.
pub(crate) fn write_json(out: &mut String, json: &Json) {
  match json {
    Json::Null => out.push_str("null"),
    Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
    Json::Number(n) => out.push_str(n),
    Json::String(s) => string(out, s),
    Json::Array(items) => array(out, items, write_json),
    Json::Object(members) => {
      let mut o = ObjectWriter::new(out);
      for (k, v) in members {
        write_json(o.key(k), v);
      }
      o.finish();
    },
  }
}

/// Writes a document as Pact 4 wrote message data: as
/// [`write_json`], but every object's keys in the legacy hash-map order.
pub(crate) fn write_legacy_json(out: &mut String, json: &Json) {
  match json {
    Json::Array(items) => array(out, items, write_legacy_json),
    Json::Object(members) => {
      let mut o = ObjectWriter::new(out);
      for (k, v) in legacy_key_order(members) {
        write_legacy_json(o.key(k), v);
      }
      o.finish();
    },
    scalar => write_json(out, scalar),
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Segment {
  Key(String),
  Index(usize),
}

/// Where a decoder failed in the document, rendered as aeson renders it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JsonPath(Vec<Segment>);

/// Where a decoder is in the document: steps back to the root, built
/// without allocating and turned into a [`JsonPath`] only on failure.
#[derive(Clone, Copy, Debug)]
pub enum Path<'a> {
  Root,
  Key(&'a Path<'a>, &'a str),
  Index(&'a Path<'a>, usize),
}

impl Path<'_> {
  fn to_json_path(self) -> JsonPath {
    let mut segments = Vec::new();
    let mut at = self;
    loop {
      match at {
        Path::Root => break,
        Path::Key(parent, key) => {
          segments.push(Segment::Key(key.to_owned()));
          at = *parent;
        },
        Path::Index(parent, i) => {
          segments.push(Segment::Index(i));
          at = *parent;
        },
      }
    }
    segments.reverse();
    JsonPath(segments)
  }
}

impl fmt::Display for JsonPath {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("$")?;
    for s in &self.0 {
      match s {
        Segment::Index(i) => write!(f, "[{i}]")?,
        Segment::Key(k) if is_identifier_key(k) => write!(f, ".{k}")?,
        Segment::Key(k) => {
          f.write_str("['")?;
          for c in k.chars() {
            match c {
              '\'' => f.write_str("\\'")?,
              '\\' => f.write_str("\\\\")?,
              c => write!(f, "{c}")?,
            }
          }
          f.write_str("']")?;
        },
      }
    }
    Ok(())
  }
}

fn is_identifier_key(k: &str) -> bool {
  let mut chars = k.chars();
  chars.next().is_some_and(char::is_alphabetic) && chars.all(char::is_alphanumeric)
}

/// A decoding failure: aeson's `Error in <path>: <message>`, or with no
/// path its bare message for input that is not JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError {
  pub path: Option<JsonPath>,
  pub message: String,
}

impl fmt::Display for DecodeError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match &self.path {
      Some(path) => write!(f, "Error in {path}: {}", self.message),
      None => f.write_str(&self.message),
    }
  }
}

impl std::error::Error for DecodeError {}

pub type Decoded<T> = Result<T, DecodeError>;

/// aeson's failure at `path`.
///
/// # Errors
///
/// Always.
pub fn fail<T>(path: &Path<'_>, message: impl Into<String>) -> Decoded<T> {
  Err(DecodeError {
    path: Some(path.to_json_path()),
    message: message.into(),
  })
}

/// aeson's `eitherDecode`: the JSON value in `bytes`, decoded. Input that is
/// not JSON fails first, then the decoder, and only then anything after the
/// value.
///
/// # Errors
///
/// The syntax error, the decoder's, or trailing garbage.
pub fn decode<T>(bytes: &[u8], decoder: impl FnOnce(At<'_>) -> Decoded<T>) -> Decoded<T> {
  let leading = Json::read(bytes).map_err(|e| DecodeError {
    path: None,
    message: e.0,
  })?;
  let value = root(&leading.json, decoder)?;
  if leading.trailing {
    return Err(DecodeError {
      path: None,
      message: "Trailing garbage".to_owned(),
    });
  }
  Ok(value)
}

/// aeson's name for the kind of a value, in its mismatch messages.
#[must_use]
pub fn type_name(j: &Json) -> &'static str {
  match j {
    Json::Null => "Null",
    Json::Bool(_) => "Boolean",
    Json::Number(_) => "Number",
    Json::String(_) => "String",
    Json::Array(_) => "Array",
    Json::Object(_) => "Object",
  }
}

fn mismatch<T>(path: &Path<'_>, name: &str, expected: &str, j: &Json) -> Decoded<T> {
  fail(
    path,
    format!(
      "parsing {name} failed, expected {expected}, but encountered {}",
      type_name(j)
    ),
  )
}

/// A value and where it sits.
#[derive(Clone, Copy)]
pub struct At<'a> {
  pub json: &'a Json,
  pub path: &'a Path<'a>,
}

/// An object being decoded field by field (aeson's `withObject`).
pub struct Obj<'a> {
  members: &'a BTreeMap<String, Json>,
  path: &'a Path<'a>,
}

/// A member's value and its path, held so decoders can borrow it.
pub struct Member<'a> {
  pub json: &'a Json,
  pub path: Path<'a>,
}

impl Member<'_> {
  #[must_use]
  pub fn at(&self) -> At<'_> {
    At {
      json: self.json,
      path: &self.path,
    }
  }
}

impl<'a> Obj<'a> {
  /// `.:`: the member must be present (it may be `null`).
  ///
  /// # Errors
  ///
  /// The key missing.
  pub fn required(&self, key: &'a str) -> Decoded<Member<'a>> {
    match self.members.get(key) {
      Some(json) => Ok(Member {
        json,
        path: Path::Key(self.path, key),
      }),
      None => fail(self.path, format!("key {} not found", show::string(key))),
    }
  }

  /// `.:?`: absent and `null` are both `None`.
  #[must_use]
  pub fn optional(&self, key: &'a str) -> Option<Member<'a>> {
    self.members.get(key).filter(|j| **j != Json::Null).map(|json| Member {
      json,
      path: Path::Key(self.path, key),
    })
  }
}

impl<'a> At<'a> {
  /// `withObject name`.
  ///
  /// # Errors
  ///
  /// A value that is not an object.
  pub fn object(self, name: &str) -> Decoded<Obj<'a>> {
    match self.json {
      Json::Object(members) => Ok(Obj {
        members,
        path: self.path,
      }),
      j => mismatch(self.path, name, "Object", j),
    }
  }

  /// `withText name`.
  ///
  /// # Errors
  ///
  /// A value that is not a string.
  pub fn text_named(self, name: &str) -> Decoded<&'a str> {
    match self.json {
      Json::String(s) => Ok(s),
      j => mismatch(self.path, name, "String", j),
    }
  }

  /// # Errors
  ///
  /// A value that is not a string.
  pub fn text(self) -> Decoded<&'a str> {
    self.text_named("Text")
  }

  /// A list, each element decoded at its index.
  ///
  /// # Errors
  ///
  /// A value that is not an array, or the first element that fails.
  pub fn list<T>(self, mut item: impl FnMut(At<'_>) -> Decoded<T>) -> Decoded<Vec<T>> {
    match self.json {
      Json::Array(items) => items
        .iter()
        .enumerate()
        .map(|(i, json)| {
          let path = Path::Index(self.path, i);
          item(At { json, path: &path })
        })
        .collect(),
      j => mismatch(self.path, "[]", "Array", j),
    }
  }
}

pub(crate) fn boolean(at: At<'_>) -> Decoded<bool> {
  match at.json {
    Json::Bool(b) => Ok(*b),
    j => fail(at.path, format!("expected Bool, but encountered {}", type_name(j))),
  }
}

/// Haskell's `Int`: a number with an integral value in 64 bits.
pub(crate) fn int(at: At<'_>) -> Decoded<i64> {
  match at.json {
    Json::Number(n) => {
      let Some(d) = decimal_from_number(n) else {
        return fail(at.path, "parsing Int failed, number out of range");
      };
      let whole = d.normalize();
      match (whole.places(), whole.mantissa().to_i64()) {
        (0, Some(i)) => Ok(i),
        _ => fail(
          at.path,
          format!(
            "parsing Int failed, value is either floating or will cause over or underflow {}",
            show::scientific(&d)
          ),
        ),
      }
    },
    j => mismatch(at.path, "Int", "Number", j),
  }
}

/// The reference's stable value decoder.
pub(crate) fn pact_value(at: At<'_>) -> Decoded<PactValue> {
  PactValue::from_json(at.json).map_or_else(|| fail(at.path, "parsing PactValue failed"), Ok)
}

/// Decodes the root of `json`.
pub(crate) fn root<T>(json: &Json, decode: impl FnOnce(At<'_>) -> Decoded<T>) -> Decoded<T> {
  decode(At {
    json,
    path: &Path::Root,
  })
}

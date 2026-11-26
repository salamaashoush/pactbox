//! YAML as the reference's `yaml` package reads it into JSON values, and
//! the libyaml emitter's output for the block mappings `pact -u` prints.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use kda_pact_num::Integer;
use kda_pact_value::json::Json;
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser, Tag};
use yaml_rust2::scanner::{Marker, TScalarStyle};

use kda_pact_value::show;

/// Why a YAML text could not be read. `Display` is the reference's `show`
/// of its exception, except for syntax errors, which carry this parser's
/// own message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum YamlError {
  Syntax(String),
  MultipleDocuments,
  UnknownAlias(String),
  /// A key that is not a scalar, and where it sits, innermost first.
  NonStringKey(Vec<PathElement>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathElement {
  Key(String),
  Index(usize),
}

impl fmt::Display for YamlError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Syntax(e) => f.write_str(e),
      Self::MultipleDocuments => f.write_str("MultipleDocuments"),
      Self::UnknownAlias(name) => write!(f, "UnknownAlias {{_anchorName = {}}}", show::string(name)),
      Self::NonStringKey(path) => {
        f.write_str("NonStringKey [")?;
        for (i, e) in path.iter().enumerate() {
          if i > 0 {
            f.write_str(",")?;
          }
          match e {
            PathElement::Key(k) => write!(f, "Key {}", show::string(k))?,
            PathElement::Index(n) => write!(f, "Index {n}")?,
          }
        }
        f.write_str("]")
      },
    }
  }
}

impl std::error::Error for YamlError {}

#[derive(Default)]
struct Events(Vec<Event>);

impl MarkedEventReceiver for Events {
  fn on_event(&mut self, ev: Event, _mark: Marker) {
    self.0.push(ev);
  }
}

/// Reads a YAML document as `Data.Yaml.decode` does: quoted, folded and
/// `!!str` scalars are strings; other scalars are `null`, a YAML 1.1
/// boolean, a number (including `0x` and `0o` integers) or else a string;
/// a later duplicate key replaces an earlier one; `<<` merges mappings.
///
/// # Errors
///
/// Malformed YAML, more than one document, an unknown alias, or a key that
/// is not a string.
pub fn parse_yaml(text: &str) -> Result<Json, YamlError> {
  let mut events = Events::default();
  Parser::new_from_str(text).load(&mut events, true).map_err(|e| {
    if e.info() == "while parsing node, found unknown anchor" {
      let name = text
        .chars()
        .skip(e.marker().index() + 1)
        .take_while(|c| !c.is_whitespace() && !",[]{}".contains(*c))
        .collect();
      YamlError::UnknownAlias(name)
    } else {
      YamlError::Syntax(e.to_string())
    }
  })?;
  let mut reader = Reader {
    events: events.0.into_iter(),
    anchors: HashMap::new(),
    path: Vec::new(),
  };
  let mut docs = Vec::new();
  while let Some(ev) = reader.events.next() {
    match ev {
      Event::DocumentStart => {
        docs.push(reader.value()?);
        if docs.len() > 1 {
          return Err(YamlError::MultipleDocuments);
        }
      },
      Event::StreamStart | Event::StreamEnd | Event::DocumentEnd | Event::Nothing => {},
      _ => return Err(YamlError::Syntax("unexpected event".to_owned())),
    }
  }
  Ok(docs.pop().unwrap_or(Json::Null))
}

struct Reader {
  events: std::vec::IntoIter<Event>,
  anchors: HashMap<usize, Json>,
  path: Vec<PathElement>,
}

impl Reader {
  fn non_string_key(&self) -> YamlError {
    YamlError::NonStringKey(self.path.iter().rev().cloned().collect())
  }

  fn define(&mut self, anchor: usize, v: &Json) {
    if anchor != 0 {
      self.anchors.insert(anchor, v.clone());
    }
  }

  fn value(&mut self) -> Result<Json, YamlError> {
    match self.events.next() {
      Some(Event::Scalar(text, style, anchor, tag)) => {
        let v = scalar_value(&text, style, tag.as_ref());
        self.define(anchor, &v);
        Ok(v)
      },
      Some(Event::Alias(id)) => self
        .anchors
        .get(&id)
        .cloned()
        .ok_or_else(|| YamlError::UnknownAlias(String::new())),
      Some(Event::SequenceStart(anchor, _)) => {
        let mut items = Vec::new();
        loop {
          if matches!(self.events.as_slice().first(), Some(Event::SequenceEnd)) {
            self.events.next();
            break;
          }
          self.path.push(PathElement::Index(items.len()));
          items.push(self.value()?);
          self.path.pop();
        }
        let v = Json::Array(items);
        self.define(anchor, &v);
        Ok(v)
      },
      Some(Event::MappingStart(anchor, _)) => {
        let mut members: BTreeMap<String, Json> = BTreeMap::new();
        loop {
          let key = match self.events.next() {
            Some(Event::MappingEnd) => break,
            Some(Event::Scalar(text, style, anchor, tag)) => {
              let v = scalar_value(&text, style, tag.as_ref());
              self.define(anchor, &v);
              text
            },
            Some(Event::Alias(id)) => match self.anchors.get(&id) {
              Some(Json::String(s)) => s.clone(),
              _ => return Err(self.non_string_key()),
            },
            _ => return Err(self.non_string_key()),
          };
          self.path.push(PathElement::Key(key.clone()));
          let v = self.value()?;
          self.path.pop();
          match (key.as_str(), &v) {
            ("<<", Json::Object(merged)) => merge(&mut members, merged),
            ("<<", Json::Array(items)) => {
              let mut merged = BTreeMap::new();
              for item in items {
                if let Json::Object(o) = item {
                  merge(&mut merged, o);
                }
              }
              merge(&mut members, &merged);
            },
            _ => {
              members.insert(key, v);
            },
          }
        }
        let v = Json::Object(members);
        self.define(anchor, &v);
        Ok(v)
      },
      _ => Err(YamlError::Syntax("unexpected event".to_owned())),
    }
  }
}

/// Keys already present win, as in `Map.union`.
fn merge(into: &mut BTreeMap<String, Json>, from: &BTreeMap<String, Json>) {
  for (k, v) in from {
    into.entry(k.clone()).or_insert_with(|| v.clone());
  }
}

fn is_str_tag(tag: Option<&Tag>) -> bool {
  tag.is_some_and(|t| (t.handle == "tag:yaml.org,2002:" || t.handle == "!!") && t.suffix == "str")
}

fn scalar_value(text: &str, style: TScalarStyle, tag: Option<&Tag>) -> Json {
  match style {
    TScalarStyle::SingleQuoted | TScalarStyle::DoubleQuoted | TScalarStyle::Folded => {
      return Json::String(text.to_owned());
    },
    TScalarStyle::Plain | TScalarStyle::Literal if is_str_tag(tag) => return Json::String(text.to_owned()),
    TScalarStyle::Plain | TScalarStyle::Literal => {},
  }
  if matches!(text, "null" | "Null" | "NULL" | "~" | "") {
    return Json::Null;
  }
  let like = |words: [&str; 4]| {
    words.iter().any(|w| {
      let title: String = w[..1].to_uppercase() + &w[1..];
      text == *w || text == w.to_uppercase() || text == title
    })
  };
  if like(["y", "yes", "on", "true"]) {
    return Json::Bool(true);
  }
  if like(["n", "no", "off", "false"]) {
    return Json::Bool(false);
  }
  number_text(text).map_or_else(|| Json::String(text.to_owned()), Json::Number)
}

/// `textToScientific`: `0x` hex, `0o` octal, or attoparsec's `scientific`
/// (an optional sign, digits, an optional `.` and fraction digits, and an
/// optional exponent), as JSON number text.
fn number_text(t: &str) -> Option<String> {
  let radix = |digits: &str, radix: u32| Integer::parse_radix(digits, radix).map(|n| n.to_string());
  if let Some(hex) = t.strip_prefix("0x")
    && let Some(n) = radix(hex, 16)
  {
    return Some(n);
  }
  if let Some(oct) = t.strip_prefix("0o")
    && let Some(n) = radix(oct, 8)
  {
    return Some(n);
  }
  let (negative, rest) = match t.as_bytes().first() {
    Some(b'-') => (true, &t[1..]),
    Some(b'+') => (false, &t[1..]),
    _ => (false, t),
  };
  let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
  let whole_len = digits(rest);
  if whole_len == 0 {
    return None;
  }
  let (whole, mut rest) = rest.split_at(whole_len);
  let mut frac = "";
  if let Some(after) = rest.strip_prefix('.') {
    let n = digits(after);
    frac = &after[..n];
    rest = &after[n..];
  }
  let mut exponent = String::new();
  if let Some(after) = rest.strip_prefix(['e', 'E']) {
    let (sign, unsigned) = match after.as_bytes().first() {
      Some(b'-') => ("-", &after[1..]),
      Some(b'+') => ("", &after[1..]),
      _ => ("", after),
    };
    let n = digits(unsigned);
    if n > 0 {
      exponent = format!("e{sign}{}", &unsigned[..n]);
      rest = &unsigned[n..];
    }
  }
  if !rest.is_empty() {
    return None;
  }
  let whole = whole.trim_start_matches('0');
  let whole = if whole.is_empty() { "0" } else { whole };
  let mut out = String::new();
  if negative {
    out.push('-');
  }
  out.push_str(whole);
  if !frac.is_empty() {
    out.push('.');
    out.push_str(frac);
  }
  out.push_str(&exponent);
  Some(out)
}

/// `value` as the yaml package's `encode` writes it: block mappings and
/// sequences, keys in order, with unlimited line width.
#[must_use]
pub fn emit_yaml(value: &Json) -> String {
  let mut e = Emitter::new();
  match value {
    Json::Object(o) if !o.is_empty() => {
      for (k, v) in o {
        e.value_entry(k, v);
      }
    },
    Json::Array(items) if !items.is_empty() => e.sequence(items),
    v => e.leaf(v),
  }
  e.finish()
}

/// A string the yaml package's encoder quotes so that it reads back as a
/// string.
fn is_special_string(s: &str) -> bool {
  const SPECIAL: [&str; 27] = [
    "y", "Y", "yes", "Yes", "YES", "n", "N", "no", "No", "NO", "true", "True", "TRUE", "false", "False", "FALSE", "on",
    "On", "ON", "off", "Off", "OFF", "null", "Null", "NULL", "~", "*",
  ];
  SPECIAL.contains(&s) || number_text(s).is_some()
}

/// A scalar the yaml package hands libyaml.
#[derive(Clone, Copy)]
pub(crate) enum Scalar<'a> {
  /// A string, styled by the package's `defaultStringStyle`.
  Text(&'a str),
  /// A number or boolean, always plain.
  Plain(&'a str),
  Null,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
  Plain,
  SingleQuoted,
  DoubleQuoted,
  Literal,
}

fn is_break(c: char) -> bool {
  matches!(c, '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// libyaml's `IS_PRINTABLE`, which leaves out U+0085 and everything
/// beyond the basic multilingual plane.
fn is_printable(c: char) -> bool {
  matches!(c, '\n' | '\u{20}'..='\u{7e}' | '\u{a0}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}') && c != '\u{feff}'
}

fn is_blank(c: Option<char>) -> bool {
  c.is_none_or(|c| c == ' ' || c == '\t' || is_break(c))
}

/// libyaml's choice of style for a scalar in block context, from the
/// style asked for and what the scalar's characters allow.
fn select_style(s: &str, requested: Style, simple_key: bool) -> Style {
  let chars: Vec<char> = s.chars().collect();
  let mut block_indicators = s.starts_with("---") || s.starts_with("...");
  let mut line_breaks = false;
  let mut special = false;
  let mut edge_space = false;
  let mut trailing_space = false;
  let (mut break_space, mut space_break) = (false, false);
  let (mut previous_space, mut previous_break) = (false, false);
  let mut preceded_by_whitespace = true;
  for (i, &c) in chars.iter().enumerate() {
    let followed_by_whitespace = is_blank(chars.get(i + 1).copied());
    let first = i == 0;
    let last = i + 1 == chars.len();
    if first {
      if "#,[]{}&*!|>'\"%@`".contains(c) || (matches!(c, '?' | ':' | '-') && followed_by_whitespace) {
        block_indicators = true;
      }
    } else if (c == ':' && followed_by_whitespace) || (c == '#' && preceded_by_whitespace) {
      block_indicators = true;
    }
    special |= !is_printable(c);
    line_breaks |= is_break(c);
    if c == ' ' {
      edge_space |= first || last;
      trailing_space |= last;
      break_space |= previous_break;
      previous_space = true;
      previous_break = false;
    } else if is_break(c) {
      edge_space |= first || last;
      space_break |= previous_space;
      previous_space = false;
      previous_break = true;
    } else {
      previous_space = false;
      previous_break = false;
    }
    preceded_by_whitespace = is_blank(Some(c));
  }
  let plain_allowed =
    s.is_empty() || !(edge_space || break_space || space_break || special || line_breaks || block_indicators);
  let single_allowed = !(break_space || space_break || special);
  let block_allowed = !(s.is_empty() || trailing_space || space_break || special);
  let mut style = requested;
  if simple_key && line_breaks {
    style = Style::DoubleQuoted;
  }
  if style == Style::Plain && (!plain_allowed || (s.is_empty() && simple_key)) {
    style = Style::SingleQuoted;
  }
  if style == Style::SingleQuoted && !single_allowed {
    style = Style::DoubleQuoted;
  }
  if style == Style::Literal && (!block_allowed || simple_key) {
    style = Style::DoubleQuoted;
  }
  style
}

fn is_multiline(s: &str) -> bool {
  s.chars().any(is_break)
}

/// libyaml's emitter for a document that is a block mapping whose values
/// are scalars or block mappings of scalars, with unlimited line width.
pub(crate) struct Emitter {
  out: String,
  column: usize,
  indent: usize,
  whitespace: bool,
  indention: bool,
}

impl Emitter {
  pub(crate) fn new() -> Self {
    Self {
      out: String::new(),
      column: 0,
      indent: 0,
      whitespace: true,
      indention: true,
    }
  }

  pub(crate) fn finish(mut self) -> String {
    self.write_indent();
    self.out
  }

  fn put(&mut self, c: char) {
    self.out.push(c);
    self.column += 1;
  }

  fn put_break(&mut self) {
    self.out.push('\n');
    self.column = 0;
  }

  fn write_break(&mut self, c: char) {
    if c == '\n' {
      self.put_break();
    } else {
      self.out.push(c);
      self.column = 0;
    }
  }

  fn write_indent(&mut self) {
    if !self.indention || self.column > self.indent || (self.column == self.indent && !self.whitespace) {
      self.put_break();
    }
    while self.column < self.indent {
      self.put(' ');
    }
    self.whitespace = true;
    self.indention = true;
  }

  fn indicator(&mut self, s: &str, need_whitespace: bool, is_whitespace: bool, is_indention: bool) {
    if need_whitespace && !self.whitespace {
      self.put(' ');
    }
    for c in s.chars() {
      self.put(c);
    }
    self.whitespace = is_whitespace;
    self.indention = self.indention && is_indention;
  }

  /// A mapping entry whose value is a scalar.
  pub(crate) fn entry(&mut self, key: &str, value: Scalar<'_>) {
    let simple = self.key(key);
    self.value_indicator(simple);
    self.scalar(value, false);
  }

  /// A mapping entry whose value is a mapping of scalars.
  pub(crate) fn mapping_entry<'a>(&mut self, key: &str, entries: impl IntoIterator<Item = (&'a str, Scalar<'a>)>) {
    let simple = self.key(key);
    self.value_indicator(simple);
    let mut entries = entries.into_iter().peekable();
    if entries.peek().is_none() {
      self.indicator("{", true, true, false);
      self.indicator("}", false, false, false);
      return;
    }
    let outer = self.indent;
    self.indent += 2;
    for (k, v) in entries {
      self.entry(k, v);
    }
    self.indent = outer;
  }

  /// A mapping entry with any value, as `Data.Yaml.encode` writes it.
  fn value_entry(&mut self, key: &str, value: &Json) {
    let simple = self.key(key);
    self.value_indicator(simple);
    match value {
      Json::Object(o) if !o.is_empty() => {
        let outer = self.indent;
        self.indent += 2;
        for (k, v) in o {
          self.value_entry(k, v);
        }
        self.indent = outer;
      },
      Json::Array(items) if !items.is_empty() => self.sequence(items),
      v => self.leaf(v),
    }
  }

  /// A block sequence at the current indentation.
  fn sequence(&mut self, items: &[Json]) {
    for item in items {
      self.write_indent();
      self.indicator("-", true, false, true);
      let outer = self.indent;
      self.indent += 2;
      match item {
        Json::Object(o) if !o.is_empty() => {
          for (k, v) in o {
            self.value_entry(k, v);
          }
        },
        Json::Array(items) if !items.is_empty() => self.sequence(items),
        v => {
          self.indent = outer;
          self.leaf(v);
        },
      }
      self.indent = outer;
    }
  }

  /// A scalar or an empty collection.
  fn leaf(&mut self, value: &Json) {
    match value {
      Json::Null => self.scalar(Scalar::Null, false),
      Json::Bool(b) => self.scalar(Scalar::Plain(if *b { "true" } else { "false" }), false),
      Json::Number(n) => self.scalar(Scalar::Plain(n), false),
      Json::String(s) => self.scalar(Scalar::Text(s), false),
      Json::Array(_) => {
        self.indicator("[", true, true, false);
        self.indicator("]", false, false, false);
      },
      Json::Object(_) => {
        self.indicator("{", true, true, false);
        self.indicator("}", false, false, false);
      },
    }
  }

  /// Writes a key, simple when it fits on one line in 128 bytes.
  fn key(&mut self, key: &str) -> bool {
    self.write_indent();
    let simple = !is_multiline(key) && key.len() <= 128;
    if !simple {
      self.indicator("?", true, false, true);
    }
    self.scalar(Scalar::Text(key), simple);
    simple
  }

  fn value_indicator(&mut self, simple: bool) {
    if simple {
      self.indicator(":", false, false, false);
    } else {
      self.write_indent();
      self.indicator(":", true, false, true);
    }
  }

  fn scalar(&mut self, value: Scalar<'_>, simple_key: bool) {
    let (text, requested) = match value {
      Scalar::Null => ("null", Style::Plain),
      Scalar::Text("") => ("", Style::SingleQuoted),
      Scalar::Text(s) if s.contains('\n') => (s, Style::Literal),
      Scalar::Text(s) if is_special_string(s) => (s, Style::SingleQuoted),
      Scalar::Text(s) | Scalar::Plain(s) => (s, Style::Plain),
    };
    let style = select_style(text, requested, simple_key);
    let outer = self.indent;
    self.indent += 2;
    match style {
      Style::Plain => self.plain(text),
      Style::SingleQuoted => self.single_quoted(text),
      Style::DoubleQuoted => self.double_quoted(text),
      Style::Literal => self.literal(text),
    }
    self.indent = outer;
  }

  fn plain(&mut self, s: &str) {
    if !self.whitespace && !s.is_empty() {
      self.put(' ');
    }
    for c in s.chars() {
      self.put(c);
    }
    self.whitespace = false;
    self.indention = false;
  }

  fn single_quoted(&mut self, s: &str) {
    self.indicator("'", true, false, false);
    let mut breaks = false;
    for c in s.chars() {
      if c == ' ' {
        self.put(c);
      } else if is_break(c) {
        if !breaks && c == '\n' {
          self.put_break();
        }
        self.write_break(c);
        self.indention = true;
        breaks = true;
      } else {
        if breaks {
          self.write_indent();
        }
        if c == '\'' {
          self.put('\'');
        }
        self.put(c);
        self.indention = false;
        breaks = false;
      }
    }
    if breaks {
      self.write_indent();
    }
    self.indicator("'", false, false, false);
    self.whitespace = false;
    self.indention = false;
  }

  fn double_quoted(&mut self, s: &str) {
    self.indicator("\"", true, false, false);
    for c in s.chars() {
      if !is_printable(c) || c == '\u{feff}' || is_break(c) || c == '"' || c == '\\' {
        self.out.push('\\');
        let named = match c {
          '\0' => Some('0'),
          '\u{7}' => Some('a'),
          '\u{8}' => Some('b'),
          '\t' => Some('t'),
          '\n' => Some('n'),
          '\u{b}' => Some('v'),
          '\u{c}' => Some('f'),
          '\r' => Some('r'),
          '\u{1b}' => Some('e'),
          '"' => Some('"'),
          '\\' => Some('\\'),
          '\u{85}' => Some('N'),
          '\u{a0}' => Some('_'),
          '\u{2028}' => Some('L'),
          '\u{2029}' => Some('P'),
          _ => None,
        };
        let escape = match named {
          Some(n) => n.to_string(),
          None => match u32::from(c) {
            v @ 0..=0xff => format!("x{v:02X}"),
            v @ 0x100..=0xffff => format!("u{v:04X}"),
            v => format!("U{v:08X}"),
          },
        };
        self.out.push_str(&escape);
        self.column += 1 + escape.len();
      } else {
        self.put(c);
      }
    }
    self.indicator("\"", false, false, false);
    self.whitespace = false;
    self.indention = false;
  }

  fn literal(&mut self, s: &str) {
    self.indicator("|", true, false, false);
    if s.starts_with(' ') || s.starts_with(is_break) {
      self.indicator("2", false, false, false);
    }
    let mut tail = s.chars().rev();
    let chomp = match (tail.next(), tail.next()) {
      (Some(last), _) if !is_break(last) => Some("-"),
      (Some(_), None) => Some("+"),
      (Some(_), Some(prev)) if is_break(prev) => Some("+"),
      _ => None,
    };
    if let Some(chomp) = chomp {
      self.indicator(chomp, false, false, false);
    }
    self.put_break();
    self.indention = true;
    self.whitespace = true;
    let mut breaks = true;
    for c in s.chars() {
      if is_break(c) {
        self.write_break(c);
        self.indention = true;
        breaks = true;
      } else {
        if breaks {
          self.write_indent();
        }
        self.put(c);
        self.indention = false;
        breaks = false;
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn nested_documents_are_written_in_block_style_and_read_back() {
    let text = "a:\n- b: 1\n  c:\n  - x\n  - 'yes'\n- 2\nd: []\ne: {}\nf:\n  g: ''\n";
    let json = parse_yaml(text).expect("YAML");
    assert_eq!(emit_yaml(&json), text);
    assert_eq!(parse_yaml(&emit_yaml(&json)), Ok(json));
  }
}

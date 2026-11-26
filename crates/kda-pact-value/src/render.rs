//! The reference's renderings of a value: the REPL's (`Pretty`, the
//! `Display` impl), `show`'s (`pactValueToText`), `format`'s, which is
//! `show`'s except that a string argument is inserted bare, and the
//! abbreviated one of stack-frame arguments (`AbbrevPretty`).
//!
//! None of them escapes strings: a quote or newline inside a string is
//! written raw.

use std::fmt;

use crate::names::{FullyQualifiedName, QualifiedName};
use crate::pretty::Doc;
use crate::value::{Guard, KeySet, KeySetPredicate, PactValue};
use crate::{RED_ZONE, STACK_SEGMENT};

/// A field name and the writer of its value.
type Member<'a> = (&'a str, &'a dyn Fn(&mut String));

impl KeySetPredicate {
  /// `predicateToText`.
  #[must_use]
  pub fn render(&self) -> String {
    match self {
      Self::KeysAll => "keys-all".into(),
      Self::Keys2 => "keys-2".into(),
      Self::KeysAny => "keys-any".into(),
      Self::Custom(q) => q.to_string(),
      Self::CustomBare(n) => n.to_string(),
    }
  }
}

impl PactValue {
  /// `show`: the reference's `pactValueToText`.
  #[must_use]
  pub fn render_show(&self) -> String {
    let mut out = String::new();
    show_into(&mut out, self);
    out
  }

  /// How `format` inserts an argument: a string bare, anything else as
  /// `show` renders it.
  #[must_use]
  pub fn render_format_arg(&self) -> String {
    match self {
      PactValue::String(s) => s.to_string(),
      v => v.render_show(),
    }
  }

  /// `AbbrevPretty`, laid out on its own: long strings, numbers, lists and
  /// objects are cut short with `...`.
  ///
  /// A guard can break across lines, and where it breaks depends on the
  /// column it starts at, so a stack frame is rendered whole by
  /// [`PactValue::render_stack_frame`].
  #[must_use]
  pub fn render_abbrev(&self) -> String {
    abbrev_doc(self).render()
  }

  /// One line of a REPL error's stack trace,
  /// `  at(<module>.<name>.{<hash>} <abbreviated args>):<location>`, laid
  /// out as the reference lays out each frame.
  #[must_use]
  pub fn render_stack_frame(name: &FullyQualifiedName, args: &[PactValue], location: &str) -> String {
    let mut parts = vec![Doc::text("  at("), fully_qualified(name)];
    for arg in args {
      parts.extend([Doc::text(" "), abbrev_doc(arg)]);
    }
    parts.extend([Doc::text("):"), Doc::pretty_text(location)]);
    Doc::Cat(parts).render()
  }
}

/// The REPL's rendering (`Pretty PactValue` under `layoutPretty`), also what
/// `print` and test failure messages use.
impl fmt::Display for PactValue {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&doc(self).render())
  }
}

fn quoted(s: &str) -> Doc {
  Doc::Cat(vec![Doc::text("\""), Doc::pretty_text(s), Doc::text("\"")])
}

fn doc(v: &PactValue) -> Doc {
  stacker::maybe_grow(RED_ZONE, STACK_SEGMENT, || doc_inner(v))
}

fn doc_inner(v: &PactValue) -> Doc {
  match v {
    PactValue::String(s) => quoted(s),
    PactValue::Integer(i) => Doc::text(i.to_string()),
    PactValue::Decimal(d) => Doc::text(d.to_pact_string()),
    PactValue::Bool(b) => Doc::text(if *b { "true" } else { "false" }),
    PactValue::Unit => Doc::text("()"),
    PactValue::Time(t) => quoted(&t.to_iso_string()),
    PactValue::List(items) => {
      let mut parts = vec![Doc::text("[")];
      for (i, item) in items.iter().enumerate() {
        if i > 0 {
          parts.push(Doc::text(" "));
        }
        parts.push(doc(item));
      }
      parts.push(Doc::text("]"));
      Doc::Cat(parts)
    },
    PactValue::Object(o) => {
      let mut parts = vec![Doc::text("{")];
      for (i, (k, v)) in o.iter().enumerate() {
        if i > 0 {
          parts.push(Doc::text(","));
        }
        parts.extend([quoted(&k.0), Doc::text(": "), doc(v)]);
      }
      parts.push(Doc::text("}"));
      Doc::Cat(parts)
    },
    PactValue::Guard(g) => guard_doc(g, doc),
    PactValue::ModRef(m) => Doc::pretty_text(&m.module.to_string()),
    PactValue::CapToken(c) => {
      let mut parts = vec![Doc::text("CapToken("), Doc::pretty_text(&c.name.to_string())];
      for arg in &c.args {
        parts.extend([Doc::text(" "), doc(arg)]);
      }
      parts.push(Doc::text(")"));
      Doc::Cat(parts)
    },
    PactValue::Table(t) => Doc::pretty_text(&format!("{}_{}", t.name.module, t.name.name)),
  }
}

/// `"Name" <+> commaBraces [field: value, ...]`.
fn record(name: &str, fields: Vec<(&str, Doc)>) -> Doc {
  let fields = fields
    .into_iter()
    .map(|(k, v)| Doc::Cat(vec![Doc::text(format!("{k}: ")), v]))
    .collect();
  Doc::Cat(vec![
    Doc::text(format!("{name} ")),
    Doc::enclose_sep(Doc::text("{"), Doc::text("}"), ",", fields),
  ])
}

fn qualified(q: &QualifiedName) -> Doc {
  Doc::pretty_text(&q.to_string())
}

/// `Pretty FullyQualifiedName`: the qualified name and the module hash.
fn fully_qualified(f: &FullyQualifiedName) -> Doc {
  Doc::pretty_text(&format!("{}.{}.{{{}}}", f.module, f.name, f.hash))
}

/// A guard, its arguments rendered by `arg`.
fn guard_doc(g: &Guard, arg: fn(&PactValue) -> Doc) -> Doc {
  match g {
    Guard::KeySet(KeySet { keys, predicate }) => record(
      "KeySet",
      vec![
        ("keys", Doc::list(keys.iter().map(|k| Doc::pretty_text(k)).collect())),
        ("pred", Doc::pretty_text(&predicate.render())),
      ],
    ),
    Guard::KeySetRef(name) => Doc::Cat(vec![Doc::text("'"), Doc::pretty_text(&name.to_string())]),
    Guard::User(u) => record(
      "UserGuard",
      vec![
        ("fun", qualified(&u.function)),
        ("args", Doc::list(u.args.iter().map(arg).collect())),
      ],
    ),
    Guard::Capability(c) => record(
      "CapabilityGuard",
      vec![
        ("name", qualified(&c.name)),
        ("args", Doc::list(c.args.iter().map(arg).collect())),
        (
          "pactId",
          c.pact_id.as_ref().map_or(Doc::Empty, |p| Doc::pretty_text(&p.0)),
        ),
      ],
    ),
    Guard::Module(m) => record(
      "ModuleGuard",
      vec![
        ("module", Doc::pretty_text(&m.module.to_string())),
        ("name", Doc::pretty_text(&m.name)),
      ],
    ),
    Guard::DefPact(d) => record(
      "PactGuard",
      vec![
        ("pactId", Doc::pretty_text(&d.pact_id.0)),
        ("name", Doc::pretty_text(&d.name)),
      ],
    ),
  }
}

fn abbrev_doc(v: &PactValue) -> Doc {
  stacker::maybe_grow(RED_ZONE, STACK_SEGMENT, || abbrev_doc_inner(v))
}

fn abbrev_doc_inner(v: &PactValue) -> Doc {
  match v {
    PactValue::String(s) if s.chars().count() < 15 => quoted(s),
    PactValue::String(s) => quoted(&format!("{}...", s.chars().take(12).collect::<String>())),
    PactValue::Integer(i) => abbreviate(&i.to_string(), 15),
    PactValue::Decimal(d) if d.round_to(0) == *d => Doc::text(d.to_pact_string()),
    PactValue::Decimal(d) => abbreviate(&d.to_string(), 15),
    PactValue::Bool(_) | PactValue::Unit | PactValue::ModRef(_) => doc_inner(v),
    PactValue::Time(t) => Doc::pretty_text(&t.format("%Y-%m-%d %H:%M:%S%Q %Z")),
    PactValue::List(items) => {
      let mut parts = Vec::new();
      for (i, item) in items.iter().take(10).enumerate() {
        if i > 0 {
          parts.push(Doc::text(" "));
        }
        parts.push(abbrev_doc(item));
      }
      Doc::Cat(vec![
        Doc::text("["),
        abbreviate(&Doc::Cat(parts).render(), 15),
        Doc::text("]"),
      ])
    },
    PactValue::Object(o) => {
      let mut parts = Vec::new();
      for (i, (k, v)) in o.iter().enumerate() {
        if i > 0 {
          parts.push(Doc::text(","));
        }
        parts.extend([quoted(&k.0), Doc::text(": "), doc(v)]);
      }
      Doc::Cat(vec![
        Doc::text("{"),
        abbreviate(&Doc::Cat(parts).render(), 15),
        Doc::text("}"),
      ])
    },
    PactValue::Guard(g) => guard_doc(g, abbrev_doc),
    PactValue::CapToken(c) => {
      let mut parts = vec![Doc::text("("), fully_qualified(&c.name)];
      for arg in &c.args {
        parts.extend([Doc::text(" "), abbrev_doc(arg)]);
      }
      parts.push(Doc::text(")"));
      Doc::Cat(parts)
    },
    PactValue::Table(_) => abbreviate(&doc_inner(v).render(), 20),
  }
}

/// `prettyAbbrevText`: text longer than `limit - 3` characters is cut to
/// that many and marked with `...`.
fn abbreviate(text: &str, limit: usize) -> Doc {
  let keep = limit - 3;
  if text.chars().count() <= keep {
    Doc::pretty_text(text)
  } else {
    Doc::pretty_text(&format!("{}...", text.chars().take(keep).collect::<String>()))
  }
}

fn show_list<'a>(out: &mut String, items: impl IntoIterator<Item = &'a PactValue>) {
  out.push('[');
  for (i, item) in items.into_iter().enumerate() {
    if i > 0 {
      out.push_str(", ");
    }
    show_into(out, item);
  }
  out.push(']');
}

fn show_record(out: &mut String, name: &str, fields: &[Member<'_>]) {
  out.push_str(name);
  out.push_str(" {");
  for (i, (k, v)) in fields.iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    out.push_str(k);
    out.push_str(": ");
    v(out);
  }
  out.push('}');
}

fn show_into(out: &mut String, v: &PactValue) {
  stacker::maybe_grow(RED_ZONE, STACK_SEGMENT, || show_into_inner(out, v));
}

fn show_into_inner(out: &mut String, v: &PactValue) {
  match v {
    PactValue::String(s) => {
      out.push('"');
      out.push_str(s);
      out.push('"');
    },
    PactValue::Integer(i) => out.push_str(&i.to_string()),
    PactValue::Decimal(d) if d.places() == 0 => {
      out.push_str(&d.to_string());
      out.push_str(".0");
    },
    PactValue::Decimal(d) => out.push_str(&d.to_string()),
    PactValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
    PactValue::Unit => out.push_str("()"),
    PactValue::Time(t) => {
      out.push('"');
      out.push_str(&t.to_iso_string());
      out.push('"');
    },
    PactValue::List(items) => show_list(out, items.iter()),
    PactValue::Object(o) => {
      out.push('{');
      for (i, (k, v)) in o.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        out.push('"');
        out.push_str(&k.0);
        out.push_str("\": ");
        show_into(out, v);
      }
      out.push('}');
    },
    PactValue::Guard(g) => show_guard(out, g),
    PactValue::ModRef(m) => out.push_str(&m.module.to_string()),
    PactValue::CapToken(c) => {
      out.push_str("CapToken(");
      out.push_str(&c.name.to_string());
      for arg in &c.args {
        out.push(' ');
        show_into(out, arg);
      }
      out.push(')');
    },
    PactValue::Table(t) => {
      out.push_str(&t.name.module.to_string());
      out.push('_');
      out.push_str(&t.name.name);
    },
  }
}

fn show_guard(out: &mut String, g: &Guard) {
  match g {
    Guard::KeySet(ks) => show_record(
      out,
      "KeySet",
      &[
        ("keys", &|out: &mut String| {
          out.push('[');
          for (i, k) in ks.keys.iter().enumerate() {
            if i > 0 {
              out.push_str(", ");
            }
            out.push_str(k);
          }
          out.push(']');
        }),
        ("pred", &|out: &mut String| out.push_str(&ks.predicate.render())),
      ],
    ),
    Guard::KeySetRef(name) => {
      out.push('\'');
      out.push_str(&name.to_string());
    },
    Guard::User(u) => show_record(
      out,
      "UserGuard",
      &[
        ("fun", &|out: &mut String| out.push_str(&u.function.to_string())),
        ("args", &|out: &mut String| show_list(out, &u.args)),
      ],
    ),
    Guard::Capability(c) => show_record(
      out,
      "CapabilityGuard",
      &[
        ("name", &|out: &mut String| out.push_str(&c.name.to_string())),
        ("args", &|out: &mut String| show_list(out, &c.args)),
        ("pactId", &|out: &mut String| {
          if let Some(p) = &c.pact_id {
            out.push_str(&p.0);
          }
        }),
      ],
    ),
    Guard::Module(m) => show_record(
      out,
      "ModuleGuard",
      &[
        ("module", &|out: &mut String| out.push_str(&m.module.to_string())),
        ("name", &|out: &mut String| out.push_str(&m.name)),
      ],
    ),
    Guard::DefPact(d) => show_record(
      out,
      "PactGuard",
      &[
        ("pactId", &|out: &mut String| out.push_str(&d.pact_id.0)),
        ("name", &|out: &mut String| out.push_str(&d.name)),
      ],
    ),
  }
}

#[cfg(test)]
pub(crate) mod tests {
  use std::collections::BTreeSet;
  use std::sync::Arc;

  use kda_pact_num::{Decimal, Integer};

  use crate::names::{
    DefPactId, Field, FullyQualifiedName, Hash, ModuleHash, ModuleName, NamespaceName, QualifiedName, TableName,
  };
  use crate::types::Schema;
  use crate::value::{CapabilityGuard, Guard, KeySet, KeySetPredicate, Object, PactValue, TableValue, UserGuard};

  pub(crate) const K1: &str = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca";
  pub(crate) const K2: &str = "6be2f485a7af75fedb4b7f153a903f7e6000ca4aa501179c91a2450b777bd2a7";

  pub(crate) fn int(i: i64) -> PactValue {
    PactValue::Integer(Integer::from(i))
  }

  pub(crate) fn dec(s: &str) -> PactValue {
    PactValue::Decimal(Decimal::parse(s).unwrap())
  }

  pub(crate) fn string(s: &str) -> PactValue {
    PactValue::String(s.into())
  }

  pub(crate) fn list(items: Vec<PactValue>) -> PactValue {
    PactValue::List(items.into())
  }

  pub(crate) fn obj(fields: Vec<(&str, PactValue)>) -> PactValue {
    PactValue::Object(Arc::new(Object::from_fields(
      fields.into_iter().map(|(k, v)| (Field(k.into()), v)),
    )))
  }

  pub(crate) fn qn(s: &str) -> QualifiedName {
    QualifiedName::parse(s).unwrap()
  }

  pub(crate) fn keyset(keys: &[&str], predicate: KeySetPredicate) -> PactValue {
    PactValue::Guard(Arc::new(Guard::KeySet(KeySet {
      keys: keys.iter().map(|k| (*k).into()).collect::<BTreeSet<_>>(),
      predicate,
    })))
  }

  pub(crate) fn user_guard(f: &str, args: Vec<PactValue>) -> PactValue {
    PactValue::Guard(Arc::new(Guard::User(UserGuard { function: qn(f), args })))
  }

  pub(crate) fn cap_guard(f: &str, args: Vec<PactValue>, pact_id: Option<&str>) -> PactValue {
    PactValue::Guard(Arc::new(Guard::Capability(CapabilityGuard {
      name: qn(f),
      args,
      pact_id: pact_id.map(|p| DefPactId(p.into())),
    })))
  }

  // Checked against pact 5.4.1 (REPL output and `show`).
  #[test]
  fn guards_wrap_like_the_reference() {
    let ks = keyset(&[K1, K2], KeySetPredicate::KeysAny);
    let wrapped = format!("KeySet {{keys: [ {K1}\n              , {K2} ]\n,pred: keys-any}}");
    assert_eq!(ks.to_string(), wrapped);
    assert_eq!(
      ks.render_show(),
      format!("KeySet {{keys: [{K1}, {K2}],pred: keys-any}}")
    );
    assert_eq!(
      keyset(&["abc"], KeySetPredicate::KeysAll).to_string(),
      "KeySet {keys: [abc],pred: keys-all}"
    );
    assert_eq!(
      keyset(&[], KeySetPredicate::KeysAll).to_string(),
      "KeySet {keys: [],pred: keys-all}"
    );
    let custom = keyset(&["b", "a"], KeySetPredicate::Custom(qn("m.p")));
    assert_eq!(custom.to_string(), "KeySet {keys: [a, b],pred: m.p}");
    assert_eq!(custom.render_show(), "KeySet {keys: [a, b],pred: m.p}");
    let bare = keyset(&["a"], KeySetPredicate::CustomBare("my-pred".into()));
    assert_eq!(bare.to_string(), "KeySet {keys: [a],pred: my-pred}");

    assert_eq!(
      user_guard("m.ug", vec![int(1)]).to_string(),
      "UserGuard {fun: m.ug,args: [1]}"
    );
    assert_eq!(
      user_guard("m.ug", vec![string("a\nb")]).to_string(),
      "UserGuard {fun: m.ug,args: [\"a b\"]}"
    );
    let a77 = "a".repeat(77);
    assert_eq!(
      user_guard("m.ug", vec![string(&format!("{a77}\n\nbbb"))]).to_string(),
      format!("UserGuard {{fun: m.ug\n,args: [ \"{a77}\n\n       bbb\" ]}}")
    );
    let a84 = "a".repeat(84);
    assert_eq!(
      user_guard("m.ug", vec![list(vec![int(1), int(2), string(&a84)])]).to_string(),
      format!("UserGuard {{fun: m.ug\n,args: [ [1 2 \"{a84}\"] ]}}")
    );
    assert_eq!(
      user_guard("m.ug", vec![list(vec![int(1), int(2), string("x")])]).render_show(),
      "UserGuard {fun: m.ug,args: [[1, 2, \"x\"]]}"
    );
    let cg = cap_guard("m.C", vec![int(1), string("x")], None);
    assert_eq!(cg.to_string(), "CapabilityGuard {name: m.C,args: [1, \"x\"],pactId: }");
    assert_eq!(
      cg.render_show(),
      "CapabilityGuard {name: m.C,args: [1, \"x\"],pactId: }"
    );
    assert_eq!(cg.render_format_arg(), cg.render_show());
  }

  // Checked against pact 5.4.1: a group measures the rest of the line after
  // it, so a guard breaks because a later list element is too wide.
  #[test]
  fn nested_layout_measures_to_the_end_of_the_line() {
    let ks = keyset(&[K1, K2], KeySetPredicate::KeysAny);
    let v = list(vec![user_guard("m.ug", vec![int(1)]), obj(vec![("a", ks.clone())])]);
    let pad = " ".repeat(34);
    assert_eq!(
      v.to_string(),
      format!(
        "[UserGuard {{fun: m.ug\n,args: [ 1 ]}} {{\"a\": KeySet {{keys: [ {K1}\n{pad}, {K2} ]\n,pred: keys-any}}}}]"
      )
    );
    let pad = " ".repeat(20);
    assert_eq!(
      obj(vec![("g", ks)]).to_string(),
      format!("{{\"g\": KeySet {{keys: [ {K1}\n{pad}, {K2} ]\n,pred: keys-any}}}}")
    );
  }

  // Checked against pact 5.4.1.
  #[test]
  fn literals_and_containers() {
    assert_eq!(
      list(vec![obj(vec![("a", string("x\"y\nz")), ("b", int(1))])]).to_string(),
      "[{\"a\": \"x\"y\nz\",\"b\": 1}]"
    );
    assert_eq!(dec("1.00").to_string(), "1.0");
    assert_eq!(dec("1.00").render_show(), "1.00");
    assert_eq!(dec("-0.0").to_string(), "0.0");
    assert_eq!(dec("-0.0").render_show(), "0.0");
    assert_eq!(dec("1.50").to_string(), "1.50");
    assert_eq!(int(100).render_show(), "100");
    let mixed = list(vec![
      int(1),
      string("a"),
      dec("2.50"),
      PactValue::Bool(true),
      PactValue::Unit,
      list(vec![]),
      obj(vec![]),
    ]);
    assert_eq!(mixed.render_show(), "[1, \"a\", 2.50, true, (), [], {}]");
    assert_eq!(mixed.to_string(), "[1 \"a\" 2.50 true () [] {}]");
    let args = [
      string("a"),
      dec("1.00"),
      list(vec![int(1), string("b")]),
      obj(vec![("x", string("y"))]),
    ];
    let formatted: Vec<String> = args.iter().map(PactValue::render_format_arg).collect();
    assert_eq!(formatted.join(" "), "a 1.00 [1, \"b\"] {\"x\": \"y\"}");
    let module = ModuleName::new("m", Some(NamespaceName("ns".into())));
    assert_eq!(module.to_string(), "ns.m");
  }

  // Checked against pact 5.4.1: stack frames of a failing `(m.f a)`.
  #[test]
  fn abbreviated_arguments() {
    let time = |plus: &str| {
      let t = crate::Time::parse(crate::time::ISO_FORMAT, "2020-01-01T00:00:00Z").unwrap();
      PactValue::Time(t.add_seconds(&Decimal::parse(plus).unwrap()))
    };
    let table = PactValue::Table(Arc::new(TableValue {
      name: TableName {
        name: "t".into(),
        module: ModuleName::new("m", None),
      },
      hash: ModuleHash(Hash(Arc::from(Vec::new()))),
      schema: Schema {
        name: qn("m.s"),
        fields: std::collections::BTreeMap::new(),
      },
    }));
    let e14 = "\u{e9}".repeat(14);
    let e15 = "\u{e9}".repeat(15);
    let cases = [
      (string("short"), "\"short\""),
      (string("a string that is long"), "\"a string tha...\""),
      (string(&e14), &format!("\"{e14}\"")),
      (string(&e15), &format!("\"{}...\"", "\u{e9}".repeat(12))),
      (string("abcdefghijk\nlmnopqrstuvwxyz"), "\"abcdefghijk\n...\""),
      (int(123_456_789_012), "123456789012"),
      (int(1_234_567_890_123), "123456789012..."),
      (int(-123_456_789_012), "-12345678901..."),
      (dec("1.5"), "1.5"),
      (dec("123456789.123456"), "123456789.12..."),
      (dec("12345678901234567890.0"), "12345678901234567890.0"),
      (dec("1.00"), "1.0"),
      (dec("12345678901.5"), "12345678901...."),
      (PactValue::Bool(true), "true"),
      (PactValue::Unit, "()"),
      (list(vec![int(1), int(2), int(3)]), "[1 2 3]"),
      (list((1..=12).map(int).collect()), "[1 2 3 4 5 6 ...]"),
      (list(vec![string(&"a".repeat(20)), int(1)]), "[\"aaaaaaaaaaa...]"),
      (
        list(vec![dec("1.5"), string("abc"), PactValue::Bool(true)]),
        "[1.5 \"abc\" tr...]",
      ),
      (
        list(vec![
          list(vec![int(1), int(2)]),
          list(vec![int(3), int(4)]),
          string("x"),
        ]),
        "[[1 2] [3 4] ...]",
      ),
      (
        list(vec![obj(vec![("a", list(vec![int(1), int(2)]))])]),
        "[{\"a\": [1 2]}]",
      ),
      (obj(vec![("a", int(1))]), "{\"a\": 1}"),
      (
        obj(vec![("a", int(1)), ("b", string("ccccccccccccccc"))]),
        "{\"a\": 1,\"b\": ...}",
      ),
      (
        obj(vec![("a", user_guard("m.ug", vec![int(1)]))]),
        "{\"a\": UserGua...}",
      ),
      (
        list(vec![keyset(&[K1, K2], KeySetPredicate::KeysAll)]),
        "[KeySet {keys...]",
      ),
      (
        obj(vec![("g", keyset(&[K1, K2], KeySetPredicate::KeysAll))]),
        "{\"g\": KeySet ...}",
      ),
      (time("0"), "2020-01-01 00:00:00 UTC"),
      (time("0.5"), "2020-01-01 00:00:00.5 UTC"),
      (time("0.000123"), "2020-01-01 00:00:00.000123 UTC"),
      (table, "m_t"),
    ];
    for (v, expected) in cases {
      assert_eq!(v.render_abbrev(), expected, "{v:?}");
    }
  }

  // Checked against pact 5.4.1: a guard argument breaks at the column the
  // whole frame puts it.
  #[test]
  fn stack_frames() {
    const HASH: &str = "5MBzeRvTGG8RFZMcAZoUd15gq1g6fB5x0F1dZ5-tVz0";
    let fqn = |name: &str| FullyQualifiedName::parse(&format!("m.{name}.{{{HASH}}}")).unwrap();
    let frame = |name: &str, args: &[PactValue]| PactValue::render_stack_frame(&fqn(name), args, "c.repl:9:0-9:9");
    let ks = keyset(&[K1, K2], KeySetPredicate::KeysAll);
    assert_eq!(
      frame("f2", &[string("x"), string("y")]),
      format!("  at(m.f2.{{{HASH}}} \"x\" \"y\"):c.repl:9:0-9:9")
    );
    assert_eq!(
      frame("f", &[user_guard("m.ug2", vec![list((1..=12).map(int).collect())])]),
      format!("  at(m.f.{{{HASH}}} UserGuard {{fun: m.ug2\n,args: [[1 2 3 4 5 6 ...]]}}):c.repl:9:0-9:9")
    );
    let pad = " ".repeat(72);
    assert_eq!(
      frame("f2", &[int(1), ks.clone()]),
      format!("  at(m.f2.{{{HASH}}} 1 KeySet {{keys: [ {K1}\n{pad}, {K2} ]\n,pred: keys-all}}):c.repl:9:0-9:9")
    );
    let pad = " ".repeat(70);
    assert_eq!(
      frame("f2", &[ks.clone(), int(2)]),
      format!("  at(m.f2.{{{HASH}}} KeySet {{keys: [ {K1}\n{pad}, {K2} ]\n,pred: keys-all}} 2):c.repl:9:0-9:9")
    );
    assert_eq!(
      frame("f", &[user_guard("m.ug3", vec![ks])]),
      format!(
        "  at(m.f.{{{HASH}}} UserGuard {{fun: m.ug3\n,args: [ KeySet {{keys: [ {K1}\n{}, {K2} ]\n       ,pred: keys-all}} ]}}):c.repl:9:0-9:9",
        " ".repeat(23)
      )
    );
    assert_eq!(
      frame("f", &[cap_guard("m.C", vec![int(1)], None)]),
      format!("  at(m.f.{{{HASH}}} CapabilityGuard {{name: m.C\n,args: [1]\n,pactId: }}):c.repl:9:0-9:9")
    );
  }
}

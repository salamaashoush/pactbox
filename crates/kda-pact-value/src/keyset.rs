//! Keyset names, predicates and keysets read from message data.

use std::collections::BTreeSet;

use kda_pact_crypto::{is_slh_dsa_key_format, is_valid_key_format};

use crate::ident::{ParsedTyName, Tokens, parse_parsed_ty_name};
use crate::names::{KeySetName, NamespaceName, Text};
use crate::value::{Guard, KeySet, KeySetPredicate, PactValue};

impl KeySetName {
  /// The reference's `parseAnyKeysetName`, used by `define-keyset`,
  /// `read-keyset`, `keyset-ref-guard` and module governance. `ns.name`
  /// when both parts are identifiers, otherwise the whole text as a name
  /// without namespace. Only the empty string fails, with
  /// `Invalid keyset name format: <text>`.
  ///
  /// The reference does not require the end of input after `ns.name`: the
  /// identifiers swallow whitespace and anything after it is dropped, so
  /// `"ns.ks extra"` names `ns.ks`.
  #[must_use]
  pub fn parse(s: &str) -> Option<Self> {
    if let Some((name, namespace, _)) = qualified_keyset_name(Tokens::new(s)) {
      return Some(Self {
        name: name.into(),
        namespace: Some(NamespaceName(namespace.into())),
      });
    }
    (!s.is_empty()).then(|| Self {
      name: s.into(),
      namespace: None,
    })
  }
}

/// `ns.name` in the token grammar: the name, the namespace, and the cursor
/// after both.
pub(crate) fn qualified_keyset_name(mut t: Tokens<'_>) -> Option<(&str, &str, Tokens<'_>)> {
  let namespace = t.ident()?;
  if !t.dot() {
    return None;
  }
  let name = t.ident()?;
  Some((name, namespace, t))
}

impl KeySetPredicate {
  /// A predicate name as message data and JSON spell it: `keys-all`,
  /// `keys-any`, `keys-2`, or a bare or qualified function name. `None`
  /// where the reference rejects the name.
  #[must_use]
  pub fn parse(s: &str) -> Option<Self> {
    Some(match s {
      "keys-all" => Self::KeysAll,
      "keys-any" => Self::KeysAny,
      "keys-2" => Self::Keys2,
      _ => match parse_parsed_ty_name(s)? {
        ParsedTyName::Bare(n) => Self::CustomBare(n.into()),
        ParsedTyName::Qualified(q) => Self::Custom(q),
      },
    })
  }
}

impl KeySet {
  /// `read-keyset`'s reading of a message data value: a keyset, an object
  /// with `keys` (strings) and an optional `pred` (a string, default
  /// `keys-all`), or a list of key strings. `None` is `read-keyset
  /// failure`. Key formats are not checked here.
  #[must_use]
  pub fn from_data(v: &PactValue) -> Option<Self> {
    match v {
      PactValue::Guard(g) => match &**g {
        Guard::KeySet(ks) => Some(ks.clone()),
        _ => None,
      },
      PactValue::Object(o) => {
        let keys = key_list(o.get("keys")?)?;
        let predicate = match o.get("pred") {
          None => KeySetPredicate::KeysAll,
          Some(PactValue::String(p)) => KeySetPredicate::parse(p)?,
          Some(_) => return None,
        };
        Some(Self { keys, predicate })
      },
      PactValue::List(_) => Some(Self {
        keys: key_list(v)?,
        predicate: KeySetPredicate::KeysAll,
      }),
      _ => None,
    }
  }

  /// The first key that is neither ed25519 hex nor a WebAuthn key, nor
  /// with `slh_dsa` an SLH-DSA key (`q<hex>`), which `read-keyset` rejects
  /// under `EnforceKeyFormats` with `Invalid keyset format: <keyset>`.
  #[must_use]
  pub fn invalid_key(&self, slh_dsa: bool) -> Option<&Text> {
    self
      .keys
      .iter()
      .find(|k| !(is_valid_key_format(k) || slh_dsa && is_slh_dsa_key_format(k)))
  }
}

fn key_list(v: &PactValue) -> Option<BTreeSet<Text>> {
  let PactValue::List(items) = v else { return None };
  items
    .iter()
    .map(|k| match k {
      PactValue::String(s) => Some(s.clone()),
      _ => None,
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use crate::names::KeySetName;
  use crate::render::tests::{dec, list, obj, string};
  use crate::value::{KeySet, KeySetPredicate};

  fn ksn(s: &str) -> Option<(String, Option<String>)> {
    KeySetName::parse(s).map(|k| (k.name.to_string(), k.namespace.map(|n| n.0.to_string())))
  }

  // Checked against pact 5.4.1: `(keyset-ref-guard s)` names the parsed keyset
  // in its `Cannot find keyset in database` error.
  #[test]
  fn keyset_names() {
    let some = |n: &str, ns: Option<&str>| Some((n.to_owned(), ns.map(str::to_owned)));
    assert_eq!(ksn("ns.ks"), some("ks", Some("ns")));
    assert_eq!(ksn("ns . ks rest"), some("ks", Some("ns")));
    assert_eq!(ksn("ks"), some("ks", None));
    assert_eq!(ksn("a b"), some("a b", None));
    assert_eq!(ksn("true.x"), some("true.x", None));
    assert_eq!(ksn("a.b.c"), some("b", Some("a")));
    assert_eq!(ksn(""), None);
  }

  #[test]
  fn predicates() {
    assert_eq!(KeySetPredicate::parse("keys-2"), Some(KeySetPredicate::Keys2));
    assert_eq!(
      KeySetPredicate::parse("my-pred"),
      Some(KeySetPredicate::CustomBare("my-pred".into()))
    );
    assert!(matches!(
      KeySetPredicate::parse("ns.m.p"),
      Some(KeySetPredicate::Custom(_))
    ));
    assert_eq!(KeySetPredicate::parse("a b"), None);
  }

  // Checked against pact 5.4.1 (`read-keyset` after `env-data`).
  #[test]
  fn from_message_data() {
    let ks = KeySet::from_data(&obj(vec![
      ("keys", list(vec![string("b"), string("a")])),
      ("pred", string("m.p")),
    ]));
    assert_eq!(ks.map(|k| k.keys.len()), Some(2));
    assert!(KeySet::from_data(&list(vec![string("abc")])).is_some());
    assert!(KeySet::from_data(&list(vec![dec("1.0")])).is_none());
    assert!(KeySet::from_data(&obj(vec![("keys", list(vec![])), ("pred", dec("1.0"))])).is_none());
    assert!(KeySet::from_data(&obj(vec![("keys", list(vec![])), ("pred", string("a b"))])).is_none());
    assert!(KeySet::from_data(&string("x")).is_none());
  }
}

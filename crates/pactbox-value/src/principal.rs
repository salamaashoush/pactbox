//! Principals: `create-principal`, `is-principal`, `typeof-principal` and
//! `validate-principal`.
//!
//! With SLH-DSA (pact-5's `post_quantum` branch, unless
//! `DisableSlhDsaSignatures`) there are two more kinds: `q:` for a single
//! SLH-DSA key and `x:` for a keyset of SLH-DSA keys. Every function here
//! takes whether SLH-DSA is on, as `slh_dsa`.

use std::fmt;

use pactbox_crypto::{PactHash, is_ed25519_key_format, is_slh_dsa_key_format};

use crate::ident::Tokens;
use crate::keyset::qualified_keyset_name;
use crate::names::{DefPactId, KeySetName, ModuleName, NamespaceName, Text};
use crate::value::{Guard, KeySetPredicate, PactValue};

/// A principal. Hashes are unpadded base64url Blake2b-256.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Principal {
  /// `k:<key>`: a single ed25519 key under `keys-all`.
  Key(Text),
  /// `q:<hex>`: a single SLH-DSA key under `keys-all`, held as the keyset
  /// holds it, `q<hex>`.
  SlhDsaKey(Text),
  /// `w:<hash of the keys>:<predicate>`: any other keyset.
  Keys { hash: String, predicate: String },
  /// `x:<hash of the keys>:<predicate>`: a keyset of SLH-DSA keys, hashed
  /// as `w:` hashes.
  SlhDsaKeys { hash: String, predicate: String },
  /// `r:<keyset name>`.
  KeySetRef(KeySetName),
  /// `u:<function>:<hash of the arguments>`.
  User { function: String, hash: String },
  /// `m:<module>:<guard name>`.
  Module { module: ModuleName, name: String },
  /// `p:<pact id>:<name>`.
  DefPact { pact_id: DefPactId, name: String },
  /// `c:<hash of the capability and its arguments>`.
  Capability(String),
}

fn hash_text(parts: &[&[u8]]) -> String {
  PactHash::of(&parts.concat()).to_text()
}

impl Principal {
  /// `create-principal`. Argument hashes cover each argument's stable JSON.
  #[must_use]
  pub fn for_guard(g: &Guard, slh_dsa: bool) -> Self {
    match g {
      Guard::KeySet(ks) => {
        if ks.predicate == KeySetPredicate::KeysAll
          && ks.keys.len() == 1
          && let Some(k) = ks.keys.first()
        {
          if is_ed25519_key_format(k) {
            return Self::Key(k.clone());
          }
          if slh_dsa && is_slh_dsa_key_format(k) {
            return Self::SlhDsaKey(k.clone());
          }
        }
        let keys: Vec<&[u8]> = ks.keys.iter().map(|k| k.as_bytes()).collect();
        let hash = hash_text(&keys);
        let predicate = ks.predicate.render();
        // Upstream quirk, reproduced only here: pact-5 asks whether every
        // key is an SLH-DSA key, which an empty keyset satisfies, so with
        // SLH-DSA on the empty keyset's principal is `x:`, not `w:`.
        if slh_dsa && ks.keys.iter().all(|k| is_slh_dsa_key_format(k)) {
          Self::SlhDsaKeys { hash, predicate }
        } else {
          Self::Keys { hash, predicate }
        }
      },
      Guard::KeySetRef(k) => Self::KeySetRef(k.clone()),
      Guard::Module(m) => Self::Module {
        module: m.module.clone(),
        name: m.name.to_string(),
      },
      Guard::User(u) => {
        let args: Vec<String> = u.args.iter().map(PactValue::to_stable_json).collect();
        let parts: Vec<&[u8]> = args.iter().map(String::as_bytes).collect();
        Self::User {
          function: u.function.to_string(),
          hash: hash_text(&parts),
        }
      },
      Guard::Capability(c) => {
        let name = c.name.to_string();
        let args: Vec<String> = c.args.iter().map(PactValue::to_stable_json).collect();
        let mut parts: Vec<&[u8]> = vec![name.as_bytes()];
        parts.extend(args.iter().map(String::as_bytes));
        if let Some(p) = &c.pact_id {
          parts.push(p.0.as_bytes());
        }
        Self::Capability(hash_text(&parts))
      },
      Guard::DefPact(d) => Self::DefPact {
        pact_id: d.pact_id.clone(),
        name: d.name.to_string(),
      },
    }
  }

  /// The reference's principal parser, which `is-principal` and
  /// `typeof-principal` use. Names are token-grammar identifiers, so
  /// whitespace after an identifier is accepted and kept as part of the
  /// name.
  #[must_use]
  pub fn parse(s: &str, slh_dsa: bool) -> Option<Self> {
    let (kind, rest) = s.split_at_checked(2)?;
    let t = Tokens::new(rest);
    let (p, t) = match kind {
      "k:" => {
        let mut t = t;
        let key = t.count(64, |c| c.is_ascii_hexdigit())?;
        (Self::Key(key.into()), t)
      },
      // The longest of 128, 96 and 64 hex digits that the text has; what
      // follows must be the end.
      "q:" if slh_dsa => {
        let (key, t) = [128, 96, 64].into_iter().find_map(|n| {
          let mut t = t;
          t.count(n, |c| c.is_ascii_hexdigit()).map(|k| (k, t))
        })?;
        (Self::SlhDsaKey(format!("q{key}").into()), t)
      },
      "w:" | "x:" if kind == "w:" || slh_dsa => {
        let (hash, t) = hash43(t)?;
        let (predicate, t) = after_colon(t, name_matcher)?;
        let (hash, predicate) = (hash.into(), predicate.into());
        let p = if kind == "w:" {
          Self::Keys { hash, predicate }
        } else {
          Self::SlhDsaKeys { hash, predicate }
        };
        (p, t)
      },
      "r:" => match qualified_keyset_name(t) {
        Some((name, ns, t)) => (
          Self::KeySetRef(KeySetName {
            name: name.into(),
            namespace: Some(NamespaceName(ns.into())),
          }),
          t,
        ),
        None if rest.is_empty() => return None,
        None => (
          Self::KeySetRef(KeySetName {
            name: rest.into(),
            namespace: None,
          }),
          Tokens::new(""),
        ),
      },
      "u:" => {
        let (function, t) = name_matcher(t)?;
        let (hash, t) = after_colon(t, hash43)?;
        (
          Self::User {
            function: function.into(),
            hash: hash.into(),
          },
          t,
        )
      },
      "m:" => {
        let (module, t) = module_name(t)?;
        let (name, t) = after_colon(t, name_matcher)?;
        (
          Self::Module {
            module,
            name: name.into(),
          },
          t,
        )
      },
      "p:" => {
        let (pact_id, t) = hash43(t)?;
        let (name, t) = after_colon(t, name_matcher)?;
        (
          Self::DefPact {
            pact_id: DefPactId(pact_id.into()),
            name: name.into(),
          },
          t,
        )
      },
      "c:" => {
        let (hash, t) = hash43(t)?;
        (Self::Capability(hash.into()), t)
      },
      _ => return None,
    };
    t.at_end().then_some(p)
  }

  /// `typeof-principal`'s answer: `k:`, `q:`, `w:`, `x:`, `r:`, `u:`, `m:`,
  /// `p:` or `c:`.
  #[must_use]
  pub fn kind(&self) -> &'static str {
    match self {
      Self::Key(_) => "k:",
      Self::SlhDsaKey(_) => "q:",
      Self::Keys { .. } => "w:",
      Self::SlhDsaKeys { .. } => "x:",
      Self::KeySetRef(_) => "r:",
      Self::User { .. } => "u:",
      Self::Module { .. } => "m:",
      Self::DefPact { .. } => "p:",
      Self::Capability(_) => "c:",
    }
  }
}

/// `is-principal`.
#[must_use]
pub fn is_principal(s: &str, slh_dsa: bool) -> bool {
  Principal::parse(s, slh_dsa).is_some()
}

/// `typeof-principal`: the kind, or the empty string when `s` is not a
/// principal.
#[must_use]
pub fn typeof_principal(s: &str, slh_dsa: bool) -> &'static str {
  Principal::parse(s, slh_dsa).map_or("", |p| p.kind())
}

/// `validate-principal`.
#[must_use]
pub fn validate_principal(g: &Guard, s: &str, slh_dsa: bool) -> bool {
  Principal::for_guard(g, slh_dsa).to_string() == s
}

fn after_colon<'a, T>(
  mut t: Tokens<'a>,
  p: impl FnOnce(Tokens<'a>) -> Option<(T, Tokens<'a>)>,
) -> Option<(T, Tokens<'a>)> {
  if !t.char(':') {
    return None;
  }
  p(t)
}

fn hash43(mut t: Tokens<'_>) -> Option<(&str, Tokens<'_>)> {
  let h = t.count(43, |c| c.is_ascii_alphanumeric() || c == '-' || c == '_')?;
  Some((h, t))
}

/// `ident ('.' ident ('.' ident)?)?`, returned as the matched text,
/// whitespace included.
fn name_matcher(t: Tokens<'_>) -> Option<(&str, Tokens<'_>)> {
  let start = t.rest();
  let mut t = t;
  t.ident()?;
  let mut qualified = t;
  if qualified.dot() && qualified.ident().is_some() {
    let mut third = qualified;
    if third.dot() && third.ident().is_some() {
      qualified = third;
    }
    t = qualified;
  }
  Some((&start[..start.len() - t.rest().len()], t))
}

/// `ident ('.' ident)?`, the second identifier being the module.
fn module_name(mut t: Tokens<'_>) -> Option<(ModuleName, Tokens<'_>)> {
  let first = t.ident()?;
  let mut second = t;
  if second.dot()
    && let Some(m) = second.ident()
  {
    return Some((ModuleName::new(m, Some(NamespaceName(first.into()))), second));
  }
  Some((ModuleName::new(first, None), t))
}

/// `mkPrincipalIdent`.
impl fmt::Display for Principal {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Key(k) => write!(f, "k:{k}"),
      Self::SlhDsaKey(k) => write!(f, "q:{}", k.strip_prefix('q').unwrap_or(k)),
      Self::Keys { hash, predicate } => write!(f, "w:{hash}:{predicate}"),
      Self::SlhDsaKeys { hash, predicate } => write!(f, "x:{hash}:{predicate}"),
      Self::KeySetRef(k) => write!(f, "r:{k}"),
      Self::User { function, hash } => write!(f, "u:{function}:{hash}"),
      Self::Module { module, name } => write!(f, "m:{module}:{name}"),
      Self::DefPact { pact_id, name } => write!(f, "p:{}:{name}", pact_id.0),
      Self::Capability(hash) => write!(f, "c:{hash}"),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{Principal, is_principal, typeof_principal, validate_principal};
  use crate::names::ModuleName;
  use crate::render::tests::{K1, cap_guard, dec, int, keyset, list, qn, string, user_guard};
  use crate::value::{Guard, KeySetPredicate, ModuleGuard, PactValue};

  fn create(v: &PactValue) -> String {
    let PactValue::Guard(g) = v else { panic!("not a guard") };
    Principal::for_guard(g, false).to_string()
  }

  // Checked against pact 5.4.1 (`create-principal`).
  #[test]
  fn create_principal() {
    let k1 = keyset(&[K1], KeySetPredicate::KeysAll);
    assert_eq!(create(&k1), format!("k:{K1}"));
    assert_eq!(
      create(&keyset(&[K1], KeySetPredicate::KeysAny)),
      "w:oHZdQmjH_x49ljjON71bnp0OFsicCDpgvpvj2ZyFIgA:keys-any"
    );
    assert_eq!(
      create(&keyset(&["b", "a"], KeySetPredicate::KeysAll)),
      "w:9lped_9eJpCtMWt7n8KN2QzFyaN-YXrD7uFAPePPmlU:keys-all"
    );
    assert_eq!(
      create(&keyset(&["a"], KeySetPredicate::Custom(qn("ns.m.p")))),
      "w:iSiq5jyE2H6gmFZNHgOtgT8Qet1HTlau3ShjScDAPqQ:ns.m.p"
    );
    let upper = K1.to_uppercase();
    assert_eq!(
      create(&keyset(&[&upper], KeySetPredicate::KeysAll)),
      "w:Ag1UKFrQjHL2v8ilZugbYPyTzSihEb3NAbwsHspRWlg:keys-all"
    );
    assert_eq!(
      create(&user_guard("m.ug", vec![int(1)])),
      "u:m.ug:A_fIcwIweiXXYXnKU59CNCAUoIXHXwQtB_D8xhEflLY"
    );
    assert_eq!(
      create(&user_guard("m.ug", vec![list(vec![int(1), string("a"), dec("1.5")])])),
      "u:m.ug:OfvAKcpqaIG7whT-3_ZabipB2KPMWOXEqAwJ6PAxJkU"
    );
    assert_eq!(
      create(&cap_guard("m.C", vec![int(1), string("x")], None)),
      "c:otjNMo8oHeRyq0rY5gKxHa3o6Uljhjsxw5pUg7QV3AI"
    );
    let mg = Guard::Module(ModuleGuard {
      module: ModuleName::new("m", None),
      name: "mg".into(),
    });
    assert_eq!(Principal::for_guard(&mg, false).to_string(), "m:m:mg");
    let PactValue::Guard(g) = &k1 else { unreachable!() };
    assert!(validate_principal(g, &format!("k:{K1}"), false));
  }

  // pact-5's `post_quantum` branch: its principal parser takes any hex
  // digit (`isHexDigit`), but a keyset's SLH-DSA key is lower-case only
  // (`slhKeyFormat`), so a `q:` principal in upper case parses and no
  // keyset makes it.
  #[test]
  fn q_principals_in_upper_case_parse_but_no_keyset_makes_them() {
    let hex = "29bedaede830a80e5a600ce7e0293ac3f488f30310cdf59b8874c3abfcd6dd52";
    let upper = hex.to_uppercase();
    for text in [format!("q:{hex}"), format!("q:{upper}")] {
      assert!(is_principal(&text, true), "{text}");
      assert_eq!(typeof_principal(&text, true), "q:");
      assert!(!is_principal(&text, false), "{text}");
    }
    let lower_ks = keyset(&[&format!("q{hex}")], KeySetPredicate::KeysAll);
    let upper_ks = keyset(&[&format!("q{upper}")], KeySetPredicate::KeysAll);
    let (PactValue::Guard(lower), PactValue::Guard(upper_g)) = (&lower_ks, &upper_ks) else {
      panic!("not guards")
    };
    assert_eq!(Principal::for_guard(lower, true).to_string(), format!("q:{hex}"));
    assert!(validate_principal(lower, &format!("q:{hex}"), true));
    assert!(!validate_principal(lower, &format!("q:{upper}"), true));
    let made = Principal::for_guard(upper_g, true);
    assert_eq!(made.kind(), "w:");
    assert!(!validate_principal(upper_g, &format!("q:{upper}"), true));
  }

  // Checked against pact 5.4.1 (`is-principal`, `typeof-principal`).
  #[test]
  fn parse_principals() {
    let h = "A_fIcwIweiXXYXnKU59CNCAUoIXHXwQtB_D8xhEflLY";
    let upper = K1.to_uppercase();
    let cases = [
      (format!("k:{K1}"), true),
      (format!("k:{upper}"), true),
      (format!("k:{K1} "), false),
      ("k:abc".to_owned(), false),
      (format!("w:{h}:keys-all"), true),
      (format!("w:{h}:keys-all "), true),
      (format!("w:{h}:ns.m.p"), true),
      (format!("w:{h}:a.b.c.d"), false),
      (format!("w:{h}:"), false),
      ("r:ns.ks".to_owned(), true),
      ("r:ns.ks x".to_owned(), false),
      ("r:ks x".to_owned(), true),
      ("r:".to_owned(), false),
      ("r:a.b.c".to_owned(), false),
      (format!("u:m.f:{h}"), true),
      (format!("u:m.f :{h}"), true),
      (format!("u:ns.m.f:{h}"), true),
      (format!("u:f:{h}"), true),
      ("m:m:mg".to_owned(), true),
      ("m:ns.m:mg".to_owned(), true),
      ("m:ns.m:mg x".to_owned(), false),
      (format!("p:{h}:n"), true),
      (format!("c:{h}"), true),
      (format!("c:{h}="), false),
      ("x:abc".to_owned(), false),
      (String::new(), false),
      ("k:".to_owned(), false),
      (format!("u:true:{h}"), false),
      ("m:m.:g".to_owned(), false),
    ];
    for (s, want) in cases {
      assert_eq!(is_principal(&s, false), want, "{s:?}");
    }
    let kinds = [
      (format!("k:{K1}"), "k:"),
      (format!("w:{h}:keys-all"), "w:"),
      ("r:a".to_owned(), "r:"),
      (format!("u:m.f:{h}"), "u:"),
      ("m:m:g".to_owned(), "m:"),
      (format!("p:{h}:n"), "p:"),
      (format!("c:{h}"), "c:"),
      ("zz".to_owned(), ""),
    ];
    for (s, want) in kinds {
      assert_eq!(typeof_principal(&s, false), want, "{s:?}");
    }
  }
}

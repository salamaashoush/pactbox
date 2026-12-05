//! The reference's `PrincipalTests`: each kind of principal parses to its
//! parts, renders back to the same text, and reports its kind.

use kda_pact_value::principal::Principal;
use kda_pact_value::{DefPactId, KeySetName, ModuleName, NamespaceName};

fn roundtrips(text: &str, expected: &Principal, kind: &str) {
  for slh_dsa in [false, true] {
    assert_eq!(Principal::parse(text, slh_dsa).as_ref(), Some(expected), "{text}");
    assert_eq!(Principal::parse(text, slh_dsa).map(|p| p.kind()), Some(kind));
  }
  assert_eq!(expected.to_string(), text);
}

/// The kinds pact-5's `post_quantum` branch adds, which parse only with
/// SLH-DSA on.
fn roundtrips_with_slh_dsa(text: &str, expected: &Principal, kind: &str) {
  assert_eq!(Principal::parse(text, true).as_ref(), Some(expected), "{text}");
  assert_eq!(Principal::parse(text, true).map(|p| p.kind()), Some(kind));
  assert_eq!(expected.to_string(), text);
  assert_eq!(Principal::parse(text, false), None, "{text}");
}

#[test]
fn k_principal() {
  let k = "584deb6f81d8efe67767309d1732019cf6ad14f9f0007cff50c730ef62521c68";
  roundtrips(&format!("k:{k}"), &Principal::Key(k.into()), "k:");
}

#[test]
fn w_principal() {
  roundtrips(
    "w:5PhRgNM3oePrkfAKhk9dYmjRqOhEEhbR2eyFz8HU_ew:keys-all",
    &Principal::Keys {
      hash: "5PhRgNM3oePrkfAKhk9dYmjRqOhEEhbR2eyFz8HU_ew".into(),
      predicate: "keys-all".into(),
    },
    "w:",
  );
}

#[test]
fn r_principal() {
  roundtrips(
    "r:ks",
    &Principal::KeySetRef(KeySetName {
      name: "ks".into(),
      namespace: None,
    }),
    "r:",
  );
}

#[test]
fn m_principal() {
  roundtrips(
    "m:test-ns.tester:tester",
    &Principal::Module {
      module: ModuleName::new("tester", Some(NamespaceName("test-ns".into()))),
      name: "tester".into(),
    },
    "m:",
  );
}

#[test]
fn u_principal() {
  roundtrips(
    "u:test-ns.tester.both-guard:aqukm-5Jj6ITLeQfhNYydmtDccinqdJylD9CMlLKQDI",
    &Principal::User {
      function: "test-ns.tester.both-guard".into(),
      hash: "aqukm-5Jj6ITLeQfhNYydmtDccinqdJylD9CMlLKQDI".into(),
    },
    "u:",
  );
}

#[test]
fn p_principal() {
  roundtrips(
    "p:DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g:pact-guard",
    &Principal::DefPact {
      pact_id: DefPactId("DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g".into()),
      name: "pact-guard".into(),
    },
    "p:",
  );
}

#[test]
fn q_principals() {
  for key in [
    "ce46e14af2707dd21b6dc06b1e56cbf676ab222a443b0170075d581a90123c3e",
    "2037a79e494cf0e11a83cf1958610d5c3e382b2499f7bdd3987ebb97b7c6107fb75e9d453ab27f522b29f9d6a985e297",
    "7023cd52cdcb8c36125e613ed47ea2c0602364c5e9f98dfca8d67e041b6efa504492828ddfd23108777c3ba7135e06054a2441a03a9784092be1d5356decc75f",
  ] {
    roundtrips_with_slh_dsa(
      &format!("q:{key}"),
      &Principal::SlhDsaKey(format!("q{key}").into()),
      "q:",
    );
  }
}

#[test]
fn x_principal() {
  roundtrips_with_slh_dsa(
    "x:5PhRgNM3oePrkfAKhk9dYmjRqOhEEhbR2eyFz8HU_ew:keys-all",
    &Principal::SlhDsaKeys {
      hash: "5PhRgNM3oePrkfAKhk9dYmjRqOhEEhbR2eyFz8HU_ew".into(),
      predicate: "keys-all".into(),
    },
    "x:",
  );
}

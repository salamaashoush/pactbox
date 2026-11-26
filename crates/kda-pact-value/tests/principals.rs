//! The reference's `PrincipalTests`: each kind of principal parses to its
//! parts, renders back to the same text, and reports its kind.

use kda_pact_value::principal::Principal;
use kda_pact_value::{DefPactId, KeySetName, ModuleName, NamespaceName};

fn roundtrips(text: &str, expected: &Principal, kind: &str) {
  assert_eq!(Principal::parse(text).as_ref(), Some(expected), "{text}");
  assert_eq!(expected.to_string(), text);
  assert_eq!(Principal::parse(text).map(|p| p.kind()), Some(kind));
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

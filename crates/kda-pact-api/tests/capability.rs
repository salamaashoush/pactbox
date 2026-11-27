//! Capabilities written as Pact source, as signer lists in manifests take
//! them.

use kda_pact_api::SigCapability;

/// The capability's name and its arguments' stable JSON.
fn read(text: &str) -> Result<(String, Vec<String>), String> {
  let cap = SigCapability::parse(text)?;
  Ok((
    cap.name.to_string(),
    cap.args.iter().map(kda_pact_value::PactValue::to_stable_json).collect(),
  ))
}

#[test]
fn literal_arguments_become_values() {
  let decimal = kda_pact_value::PactValue::Decimal(kda_pact_num::Decimal::parse("1.0").unwrap()).to_stable_json();
  assert_eq!(
    read("(coin.TRANSFER \"sender00\" \"k:ab\" 1.0)").unwrap(),
    (
      "coin.TRANSFER".to_owned(),
      vec!["\"sender00\"".to_owned(), "\"k:ab\"".to_owned(), decimal]
    )
  );
  assert_eq!(read("(coin.GAS)").unwrap(), ("coin.GAS".to_owned(), Vec::new()));
  let (name, args) = read("(free.m.CAP 3 true [1 2] {\"a\": \"b\"})").unwrap();
  assert_eq!(name, "free.m.CAP");
  assert_eq!(
    args,
    ["{\"int\":3}", "true", "[{\"int\":1},{\"int\":2}]", "{\"a\":\"b\"}"]
  );
}

#[test]
fn anything_else_is_refused() {
  for (text, error) in [
    ("coin.GAS", "coin.GAS: expected (module.CAPABILITY args...)"),
    (
      "(GAS)",
      "(GAS): a capability is named module.CAPABILITY or ns.module.CAPABILITY",
    ),
    (
      "(coin.TRANSFER (read-msg 'a))",
      "(coin.TRANSFER (read-msg 'a)): `(read-msg 'a)` is not a literal",
    ),
    ("(coin.GAS", "(coin.GAS: not a Pact expression"),
  ] {
    assert_eq!(SigCapability::parse(text).map(|_| ()), Err(error.to_owned()));
  }
}

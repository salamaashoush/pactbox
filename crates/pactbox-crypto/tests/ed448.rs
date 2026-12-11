//! Ed448 against RFC 8032's vectors, Wycheproof's, and edge cases whose
//! verdicts come from libdecaf, the verifier Haskell nodes run.

#[cfg(test)]
mod tests {
  use pactbox_crypto::{decode_base16, ed448_public_key, ed448_sign, verify_ed448};

  fn hex(s: &str) -> Vec<u8> {
    decode_base16(s.as_bytes()).expect("hex")
  }

  fn records(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text
      .lines()
      .filter(|l| !l.starts_with('#') && !l.is_empty())
      .map(|l| l.split('|').collect())
  }

  #[test]
  fn rfc8032_section_7_4() {
    let mut cases = 0;
    for f in records(include_str!("data/ed448-rfc8032.txt")) {
      let secret: [u8; 57] = hex(f[1]).try_into().expect("secret key");
      let public: [u8; 57] = hex(f[2]).try_into().expect("public key");
      let message = hex(f[3]);
      let signature: [u8; 114] = hex(f[4]).try_into().expect("signature");
      assert_eq!(ed448_public_key(&secret), public, "{}", f[0]);
      assert_eq!(ed448_sign(&secret, &message), signature, "{}", f[0]);
      assert!(verify_ed448(&public, &message, &signature), "{}", f[0]);
      let mut other = message.clone();
      other.push(0);
      assert!(!verify_ed448(&public, &other, &signature), "{}", f[0]);
      cases += 1;
    }
    assert_eq!(cases, 8);
  }

  #[test]
  fn small_order_and_mixed_order_points_as_libdecaf_judges_them() {
    let mut cases = 0;
    for f in records(include_str!("data/ed448-libdecaf.txt")) {
      let public: [u8; 57] = hex(f[1]).try_into().expect("public key");
      let signature: [u8; 114] = hex(f[3]).try_into().expect("signature");
      assert_eq!(verify_ed448(&public, &hex(f[2]), &signature), f[4] == "1", "{}", f[0]);
      cases += 1;
    }
    assert_eq!(cases, 28);
  }

  #[test]
  fn wycheproof() {
    let suite: serde_json::Value =
      serde_json::from_str(include_str!("data/wycheproof-ed448.json")).expect("wycheproof json");
    let mut cases = 0;
    for group in suite["testGroups"].as_array().expect("groups") {
      let public = hex(group["publicKey"]["pk"].as_str().expect("pk"));
      for test in group["tests"].as_array().expect("tests") {
        let message = hex(test["msg"].as_str().expect("msg"));
        let signature = hex(test["sig"].as_str().expect("sig"));
        let accepted = match (<[u8; 57]>::try_from(&public[..]), <[u8; 114]>::try_from(&signature[..])) {
          (Ok(public), Ok(signature)) => verify_ed448(&public, &message, &signature),
          _ => false,
        };
        let expected = match test["result"].as_str().expect("result") {
          "valid" => true,
          "invalid" => false,
          other => panic!("unexpected result {other}"),
        };
        assert_eq!(accepted, expected, "tcId {} {}", test["tcId"], test["comment"]);
        cases += 1;
      }
    }
    assert_eq!(cases, suite["numberOfTests"].as_u64().expect("numberOfTests"));
  }
}

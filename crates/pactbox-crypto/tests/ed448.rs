//! Ed448 edge cases whose verdicts come from libdecaf, the verifier Haskell
//! nodes run.

#[cfg(test)]
mod tests {
  use pactbox_crypto::{decode_base16, verify_ed448};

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
}

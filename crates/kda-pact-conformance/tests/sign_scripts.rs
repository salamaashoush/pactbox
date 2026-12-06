//! The signature round trip of the reference's `SignatureSchemeTests.hs`
//! over its `sign-scripts`: unsigned requests, a bare hash signed with a
//! key file, signatures added to signature data, and signature data
//! combined, each against the reference's expected output.

#[cfg(test)]
mod tests {
  use std::path::Path;

  use kda_pact_api::{ApiRequest, KeyFile, SigData, SigningKey, add_sigs, combine_sigs, sign_hash};
  use kda_pact_value::Time;

  fn read(dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
  }

  #[test]
  fn sigs_roundtrip() {
    let Some(tests) = kda_pact_conformance::pact_tests("sigs_roundtrip") else {
      return;
    };
    let dir = tests.join("sign-scripts");
    for name in ["unsigned-exec.yaml", "unsigned-cont.yaml"] {
      let req = ApiRequest::from_yaml(&read(&dir, name)).unwrap();
      req.unsigned_sig_data(&dir, Time::from_posix_micros(0)).unwrap();
    }

    let key = KeyFile::from_yaml(&read(&dir, "key.yaml")).unwrap();
    let signed = sign_hash(
      "i1S2rUgEyfBl393oWEwts3DzuyCvraemXA9A1Bno6sg",
      std::slice::from_ref(&key),
    )
    .unwrap();
    assert_eq!(
      signed,
      "7d0c9ba189927df85c8c54f8b5c8acd76c1d27e923abbf25a957afdf25550804: \
       c72ac57ac1f03cd264b4e0db1ef681894e42b02b5ddcb115ee2f776ba8048c2afd15a4c1e46b20248bb015ba395689a90ac93b5193173f3af6e495b4ce09ce03\n"
    );

    let unsigned = SigData::from_yaml(&read(&dir, "add-sigs.yaml")).unwrap();
    let added = add_sigs(unsigned.clone(), &[SigningKey::Ed25519(key)], false).unwrap();
    assert_eq!(added.trim(), read(&dir, "addSigsExpected.yaml").trim());

    let bare = SigData::from_yaml(&read(&dir, "bare-sig.yaml")).unwrap();
    let combined = combine_sigs(&[unsigned, bare], false).unwrap();
    assert_eq!(combined.trim(), read(&dir, "combineSigsExpected.yaml").trim());
  }
}

//! SLH-DSA in the request API: schemes decode only under
//! `SigSchemes::PostQuantum`, signatures read by their form as pact-5's
//! post-quantum branch reads them, and verification fails with its texts.

use pactbox_api::{Payload, Scheme, SigSchemes, Signer, UserSig, verify_user_sig};
use pactbox_crypto::{PactHash, SlhDsa, SlhDsaRandomness, encode_base64url};

fn payload(scheme: &str) -> String {
  format!(
    r#"{{"networkId":"development","payload":{{"exec":{{"data":{{}},"code":"1"}}}},"signers":[{{"pubKey":"ab","scheme":"{scheme}"}}],"meta":{{"creationTime":0,"ttl":600,"gasLimit":1000,"chainId":"0","gasPrice":1.0e-8,"sender":"s"}},"nonce":"n"}}"#
  )
}

#[test]
fn slh_dsa_schemes_decode_only_post_quantum() {
  for scheme in SlhDsa::ALL {
    let text = payload(scheme.name());
    let classic = Payload::from_json(&text).expect_err("Pact 5.4.1 has no such scheme");
    assert_eq!(classic.to_string(), "Error in $.signers[0].scheme: Invalid PPKScheme");
    // chainweb-node 3.2.1 reads payloads with Pact 4, which says so
    // differently.
    let chainweb = Payload::from_json_with(&text, SigSchemes::Pact4).expect_err("nor has chainweb-node 3.2.1");
    assert_eq!(
      chainweb.to_string(),
      format!(
        "Error in $.signers[0].scheme: Unsupported PPKScheme: \"{}\"",
        scheme.name()
      )
    );
    let pq = Payload::from_json_with(&text, SigSchemes::PostQuantum).expect("decodes");
    assert_eq!(pq.signers[0].scheme, Some(Scheme::SlhDsa(scheme)));
    assert!(pq.to_json().contains(&format!("\"scheme\":\"{}\"", scheme.name())));
  }
  assert!(Payload::from_json_with(payload("SLH-DSA-SHA2-128f"), SigSchemes::PostQuantum).is_err());
  assert_eq!(Scheme::SlhDsa(SlhDsa::Sha192s).haskell_name(), "SlhDsaSha192s");
}

#[test]
fn signatures_read_by_their_form() {
  let hex = "ab".repeat(64);
  assert_eq!(UserSig::parse_post_quantum(&hex), Some(UserSig::Ed25519(hex.clone())));
  assert!(UserSig::parse_post_quantum(&hex.to_uppercase()).is_some());
  assert_eq!(UserSig::parse_post_quantum(&hex[2..]), None);
  for scheme in SlhDsa::ALL {
    let text = encode_base64url(&vec![7u8; scheme.signature_len()]);
    assert_eq!(text.len(), scheme.signature_text_len());
    assert_eq!(UserSig::parse_post_quantum(&text), Some(UserSig::SlhDsa(text.clone())));
    // Padding, and a length that is not a parameter set's, are refused.
    let mut padded = text.clone();
    padded.pop();
    padded.push('=');
    assert_eq!(UserSig::parse_post_quantum(&padded), None);
    assert_eq!(UserSig::parse_post_quantum(&text[1..]), None);
    // 7,856 and 29,792 bytes leave a last character with spare low bits,
    // which must be zero; 16,224 bytes leave none.
    let spare_bits = scheme.signature_len() % 3 != 0;
    assert_eq!(spare_bits, scheme != SlhDsa::Sha192s);
    if spare_bits {
      let noncanonical = with_trailing_bit(&text);
      assert_eq!(UserSig::parse_post_quantum(&noncanonical), None);
    }
  }
  // Pact 5.4.1 reads anything that is not a WebAuthn assertion as ed25519.
  assert_eq!(
    UserSig::parse("not a signature"),
    UserSig::Ed25519("not a signature".to_owned())
  );
  assert_eq!(UserSig::parse_post_quantum("not a signature"), None);
}

/// `text` with the lowest bit of its last base64url character set: the
/// same bytes when decoded leniently, a non-canonical encoding strictly.
fn with_trailing_bit(text: &str) -> String {
  const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
  let last = text.as_bytes()[text.len() - 1];
  let Some(at) = ALPHABET.iter().position(|&c| c == last) else {
    panic!("{text:.20} is not base64url");
  };
  assert_eq!(at & 1, 0, "the spare bits of a canonical encoding are zero");
  format!("{}{}", &text[..text.len() - 1], char::from(ALPHABET[at | 1]))
}

#[test]
fn slh_dsa_signatures_verify_with_upstreams_texts() {
  let hash = PactHash::of(b"a command");
  let key = SlhDsa::Sha128s.keypair_from_seeds(&[3u8; 48], 2);
  let sig = key.sign_chainweb(&hash, SlhDsaRandomness::Hedged).expect("signs");
  let text = encode_base64url(&sig);
  let signer = Signer {
    scheme: Some(Scheme::SlhDsa(SlhDsa::Sha128s)),
    pub_key: key.public_key_hex(),
    address: None,
    clist: Vec::new(),
  };
  let pq = SigSchemes::PostQuantum;
  assert_eq!(
    verify_user_sig(&hash, &UserSig::SlhDsa(text.clone()), &signer, pq),
    Ok(())
  );
  // A command decoded with Pact 5.4.1's reading holds the text as ed25519;
  // the post-quantum check reads it again.
  assert_eq!(
    verify_user_sig(&hash, &UserSig::Ed25519(text.clone()), &signer, pq),
    Ok(())
  );
  let other = PactHash::of(b"another command");
  assert_eq!(
    verify_user_sig(&other, &UserSig::SlhDsa(text.clone()), &signer, pq),
    Err("Signature verification failed".to_owned())
  );
  // Upstream's strict base64 refuses it as it reads the command.
  assert_eq!(
    verify_user_sig(&hash, &UserSig::SlhDsa(with_trailing_bit(&text)), &signer, pq),
    Err("Invalid Signature".to_owned())
  );
  let wrong_set = Signer {
    scheme: Some(Scheme::SlhDsa(SlhDsa::Sha256s)),
    ..signer.clone()
  };
  assert_eq!(
    verify_user_sig(&hash, &UserSig::SlhDsa(text.clone()), &wrong_set, pq),
    Err("Invalid key".to_owned())
  );
  let ed = Signer {
    scheme: None,
    ..signer.clone()
  };
  assert_eq!(
    verify_user_sig(&hash, &UserSig::SlhDsa(text.clone()), &ed, pq),
    Err("scheme of Nothing does not match signature type SLH-DSA".to_owned())
  );
  assert_eq!(
    verify_user_sig(&hash, &UserSig::Ed25519("zz".to_owned()), &signer, pq),
    Err("Invalid Signature".to_owned())
  );
  let bad_key = Signer {
    pub_key: "xyz".to_owned(),
    ..signer
  };
  assert!(
    verify_user_sig(&hash, &UserSig::SlhDsa(text), &bad_key, pq)
      .expect_err("not hex")
      .starts_with("invalid")
  );
}

#[test]
fn ed448_scheme_and_signatures_verify_with_upstreams_texts() {
  let text = payload("ED448");
  let classic = Payload::from_json(&text).expect_err("Pact 5.4.1 has no ED448");
  assert_eq!(classic.to_string(), "Error in $.signers[0].scheme: Invalid PPKScheme");
  let chainweb = Payload::from_json_with(&text, SigSchemes::Pact4).expect_err("nor chainweb-node 3.2.1");
  assert_eq!(
    chainweb.to_string(),
    "Error in $.signers[0].scheme: Unsupported PPKScheme: \"ED448\""
  );
  let pq_payload = Payload::from_json_with(&text, SigSchemes::PostQuantum).expect("decodes");
  assert_eq!(pq_payload.signers[0].scheme, Some(Scheme::Ed448));
  assert!(pq_payload.to_json().contains("\"scheme\":\"ED448\""));
  assert_eq!(Scheme::Ed448.haskell_name(), "ED448");

  let secret = [0x42u8; 57];
  let key = pactbox_api::SigningKey::ed448(secret);
  assert_eq!(key.public_hex().len(), 114);
  assert_eq!(key.keyset_key().len(), 64);
  assert_eq!(key.account(), format!("k:{}", key.keyset_key()));

  // Round-trip via secret hex length auto-detection, YAML, and sealed KeyRecord.
  assert_eq!(
    pactbox_api::SigningKey::from_any_secret_hex(&key.secret_hex()).unwrap(),
    key
  );
  assert_eq!(pactbox_api::SigningKey::from_yaml(&key.to_yaml()).unwrap(), key);
  let kdf = pactbox_crypto::KdfParams {
    memory_kib: 1024,
    passes: 1,
    lanes: 1,
  };
  let record = pactbox_api::KeyRecord::seal("ed448-test", &key, "pass", kdf).unwrap();
  assert_eq!(record.scheme, Scheme::Ed448);
  let parsed_rec = pactbox_api::KeyRecord::parse(&record.encode()).unwrap();
  assert_eq!(parsed_rec.open_key("pass").unwrap(), key);

  let hash = PactHash::of(b"an ed448 command");
  let sig = key.sign(&hash);
  assert_eq!(sig.len(), 228);
  assert_eq!(UserSig::parse_post_quantum(&sig), Some(UserSig::Ed448(sig.clone())));
  assert_eq!(UserSig::parse_post_quantum(&sig[2..]), None);

  let signer = key.signer(Vec::new());
  let pq = SigSchemes::PostQuantum;
  assert_eq!(
    verify_user_sig(&hash, &UserSig::Ed448(sig.clone()), &signer, pq),
    Ok(())
  );
  // Pact 5.4.1 JSON decoding stores hex sigs as Ed25519; PostQuantum verification rereads as Ed448.
  assert_eq!(
    verify_user_sig(&hash, &UserSig::Ed25519(sig.clone()), &signer, pq),
    Ok(())
  );
  let other = PactHash::of(b"different command");
  assert_eq!(
    verify_user_sig(&other, &UserSig::Ed448(sig.clone()), &signer, pq),
    Err("Invalid ED448 Signature".to_owned())
  );
  let as_ed25519 = Signer {
    scheme: None,
    ..signer.clone()
  };
  assert_eq!(
    verify_user_sig(&hash, &UserSig::Ed448(sig.clone()), &as_ed25519, pq),
    Err("scheme of Nothing does not match signature type ED448".to_owned())
  );
  let short_key = Signer {
    pub_key: "ab".repeat(32),
    ..signer
  };
  assert!(
    verify_user_sig(&hash, &UserSig::Ed448(sig), &short_key, pq)
      .expect_err("wrong key length")
      .starts_with("failed to parse ed448 pubkey: Invalid ED448 Public Key:")
  );
}

/// Upstream's `digestEd448PubKey` requires 114 decoded bytes, so it would
/// keep a 228-hex key and drop every real 57-byte Ed448 signer from the
/// signatures a transaction runs with. Here a 57-byte key signs as its
/// digest and a 114-byte one is dropped.
#[test]
fn an_ed448_signer_counts_by_its_57_byte_key_only() {
  let signer = |pub_key: String| Signer {
    scheme: Some(Scheme::Ed448),
    pub_key,
    address: None,
    clist: Vec::new(),
  };
  let flags = pactbox_vm::Flags::default();
  let key = [0x42u8; 57];
  let (signs_as, _) = signer(pactbox_crypto::encode_base16(&key))
    .msg_sig(flags)
    .expect("kept");
  assert_eq!(&*signs_as, pactbox_crypto::ed448_keyset_key_hex(&key));
  assert_eq!(
    signer(pactbox_crypto::encode_base16(&[0x42u8; 114])).msg_sig(flags),
    None
  );
}

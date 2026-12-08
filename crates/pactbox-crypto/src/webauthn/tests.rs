use curve25519_dalek::constants::ED25519_BASEPOINT_POINT;
use curve25519_dalek::scalar::Scalar;
use sha2::Sha512;

use super::*;
use crate::{decode_base16, encode_base16};

const ED_KEY: &str = "a4010103272006215820c18831c6f15306d6271e154842906b68f26c1af79b132dde6f6add79710303bf";
const P256_KEY: &str = "a5010203262001215820025b213619e0cbeadf7a4c62784f865d61c4da9268c724fa133efcf90ca7e002\
                        22582062ab25b410da272d9f2505b509bf599ac04f34888fad7cbb107d368add79edf1";

// Each verdict is what `(read-keyset "k")` gives in pact 5.4.1 under
// `(env-exec-config ["EnforceKeyFormats"])`.
#[test]
fn key_formats_match_reference() {
  let zero_ed = format!("a4010103272006215820{}", "0".repeat(64));
  let accepted = [
    format!("WEBAUTHN-{ED_KEY}"),
    format!("WEBAUTHN-{ED_KEY}00"),
    format!("WEBAUTHN-{ED_KEY}ff"),
    format!("WEBAUTHN-{P256_KEY}"),
    format!("WEBAUTHN-{zero_ed}"),
    "ba54b224d1924dd98403f5c751abdd10de6cd81b0121800bf7bdbdcfaec7388d".to_string(),
  ];
  let rejected = [
    format!("WEBAUTHN-{ED_KEY}0"),
    format!("WEBAUTHN-{}", ED_KEY.to_uppercase()),
    format!("webauthn-{ED_KEY}"),
    ED_KEY.to_string(),
    zero_ed,
    "BA54b224d1924dd98403f5c751abdd10de6cd81b0121800bf7bdbdcfaec7388d".to_string(),
    "ba54b224d1924dd98403f5c751abdd10de6cd81b0121800bf7bdbdcfaec7388".to_string(),
    "WEBAUTHN-a4010103382620062158".to_string(),
  ];
  for key in &accepted {
    assert!(is_valid_key_format(key), "{key}");
  }
  for key in &rejected {
    assert!(!is_valid_key_format(key), "{key}");
  }
}

fn parse(hex: &str) -> Option<WebAuthnPublicKey> {
  parse_webauthn_public_key(&decode_base16(hex.as_bytes()).unwrap())
}

#[test]
fn cose_parsing_follows_cborg_canonical_rules() {
  assert!(matches!(parse(ED_KEY), Some(WebAuthnPublicKey::Ed25519(_))));
  assert!(matches!(parse(P256_KEY), Some(WebAuthnPublicKey::EcdsaSha256(k)) if k.curve() == EcCurve::P256));
  let x = &ED_KEY[20..];
  // A map length or integer in a longer head than needed.
  assert_eq!(parse(&format!("b804010103272006215820{x}")), None);
  assert_eq!(parse(&format!("a418010103272006215820{x}")), None);
  // A byte string length in a longer head than needed.
  assert_eq!(parse(&format!("a401010327200621590020{x}")), None);
  // Wrong map size, key type, curve or key length.
  assert_eq!(parse(&format!("a5010103272006215820{x}")), None);
  assert_eq!(parse(&format!("a4010203272006215820{x}")), None);
  assert_eq!(parse(&format!("a4010103272007215820{x}")), None);
  assert_eq!(parse(&format!("a401010327200621581f{}", &x[2..])), None);
  // EdDSA keys are taken at their length; the point need not decompress.
  assert!(parse(&format!("a4010103272006215820{}", "0".repeat(64))).is_some());
  // ES384 parses in the reference, but Pact rejects the algorithm.
  assert_eq!(parse(&P256_KEY.replacen("0326", "033822", 1)), None);
  // A P-256 point moved off the curve.
  assert_eq!(parse(&P256_KEY.replacen("f1", "f2", 1)), None);
}

fn challenge(client_data: &[u8]) -> Result<String, String> {
  let text = std::str::from_utf8(client_data).map_err(|e| e.to_string())?;
  let start = text.find(r#""challenge":""#).ok_or("no challenge")? + 13;
  let len = text[start..].find('"').ok_or("unterminated")?;
  Ok(text[start..start + len].to_string())
}

// A browser assertion from the reference's SignatureSchemeTests.
const P256_SIGNATURE: WebAuthnSignature<'static> = WebAuthnSignature {
  client_data_json: "eyJ0eXBlIjoid2ViYXV0aG4uZ2V0IiwiY2hhbGxlbmdlIjoiTkFDbG5makJiT2o3R2ZuRTg2YzJOZVZHaTBZUkRKcllidUF0\
                     cmhFUzJiYyIsIm9yaWdpbiI6Imh0dHBzOi8vZ3JlZy10ZXN0aW5nLTIwMjMtMDItMDcuZ2l0aHViLmlvIiwiY3Jvc3NPcmln\
                     aW4iOmZhbHNlfQ",
  authenticator_data: "+cNxurbmvuKrkAKBTgIRX89NPS7FT5KydvqIN951zwoBAAAADQ==",
  signature: "MEYCIQDwQF19+Wjxs0boANssWEKoUFKhwHgiaycIeU5kRlY+RwIhAIAfCOUDVHr5aCrVQ1pbvCEw1xkeF0s4yjD48sDe9uO7",
};

#[test]
fn verifies_reference_p256_assertion() {
  let key = parse(P256_KEY).unwrap();
  let hash = PactHash::parse("NAClnfjBbOj7GfnE86c2NeVGi0YRDJrYbuAtrhES2bc").unwrap();
  assert_eq!(verify_webauthn(&hash, &key, &P256_SIGNATURE, challenge), Ok(()));
  let other = PactHash::parse("P7wJLbk1B1fiq09-6Xkr_NL1IgraWkvGhEh_YMYDQ2k").unwrap();
  assert_eq!(
    verify_webauthn(&other, &key, &P256_SIGNATURE, challenge),
    Err(WebAuthnError::HashMismatch)
  );
  let wrong_key = parse(ED_KEY).unwrap();
  assert_eq!(
    verify_webauthn(&hash, &wrong_key, &P256_SIGNATURE, challenge),
    Err(WebAuthnError::Ed25519SignatureSize)
  );
  let tampered = WebAuthnSignature {
    authenticator_data: "+cNxurbmvuKrkAKBTgIRX89NPS7FT5KydvqIN951zwoBAAAADg==",
    ..P256_SIGNATURE
  };
  assert_eq!(
    verify_webauthn(&hash, &key, &tampered, challenge),
    Err(WebAuthnError::EcdsaInvalid)
  );
  let unpadded = WebAuthnSignature {
    authenticator_data: "+cNxurbmvuKrkAKBTgIRX89NPS7FT5KydvqIN951zwoBAAAADQ",
    ..P256_SIGNATURE
  };
  assert_eq!(
    verify_webauthn(&hash, &key, &unpadded, challenge)
      .unwrap_err()
      .to_string(),
    "authData: Base64-encoded bytestring is unpadded or has invalid padding"
  );
}

#[test]
fn verifies_eddsa_assertion() {
  // Sign by hand: a = 7, A = aB, nonce r = 11.
  let a = Scalar::from(7u8);
  let public = (ED25519_BASEPOINT_POINT * a).compress().to_bytes();
  let mut cose = decode_base16(b"a4010103272006215820").unwrap();
  cose.extend_from_slice(&public);
  let key = parse_webauthn_public_key(&cose).unwrap();
  assert!(is_valid_key_format(&format!("WEBAUTHN-{}", encode_base16(&cose))));

  let hash = PactHash::of(b"(somePactFunction)");
  let client_data = format!(r#"{{"challenge":"{hash}"}}"#);
  let auth_data = b"fake-authdata";
  let mut payload = auth_data.to_vec();
  payload.extend_from_slice(&Sha256::digest(client_data.as_bytes()));
  let r = (ED25519_BASEPOINT_POINT * Scalar::from(11u8)).compress().to_bytes();
  let k = Scalar::from_bytes_mod_order_wide(
    &Sha512::new()
      .chain_update(r)
      .chain_update(public)
      .chain_update(&payload)
      .finalize()
      .into(),
  );
  let s = Scalar::from(11u8) + k * a;
  let mut sig = r.to_vec();
  sig.extend_from_slice(s.as_bytes());

  let std64 = |bytes: &[u8]| {
    let url = crate::encode_base64url(bytes).replace('-', "+").replace('_', "/");
    let pad = (4 - url.len() % 4) % 4;
    url + &"=".repeat(pad)
  };
  let (client, auth, signature) = (
    crate::encode_base64url(client_data.as_bytes()),
    std64(auth_data),
    std64(&sig),
  );
  let assertion = WebAuthnSignature {
    client_data_json: &client,
    authenticator_data: &auth,
    signature: &signature,
  };
  assert_eq!(verify_webauthn(&hash, &key, &assertion, challenge), Ok(()));
  let mut bad = sig.clone();
  bad[0] ^= 1;
  let bad = std64(&bad);
  let forged = WebAuthnSignature {
    signature: &bad,
    ..assertion
  };
  assert_eq!(
    verify_webauthn(&hash, &key, &forged, challenge),
    Err(WebAuthnError::Ed25519Invalid)
  );
}

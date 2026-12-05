//! The reference's `SignatureSchemeTests.hs` and `CommandTests.hs`: key
//! pairs imported from request files, signature checks against a signer's
//! scheme, address and key, command verification, and WebAuthn signatures.

#[cfg(test)]
mod tests {
  use std::path::Path;

  use kda_pact_api::{
    ApiRequest, Command, CommandError, ExecMsg, PactRpc, Payload, PublicMeta, RequestError, Scheme, SigSchemes, Signer,
    UserSig, WebAuthnSig, verify_user_sig,
  };
  use kda_pact_crypto::{
    PactHash, decode_base16, ed25519_sign, encode_base16, encode_webauthn_ed25519_key, generate_ed25519_keypair,
    sign_webauthn_ed25519,
  };
  use kda_pact_value::{PactValue, Time};

  const SOME_PUBLIC: &str = "ba54b224d1924dd98403f5c751abdd10de6cd81b0121800bf7bdbdcfaec7388d";
  const SOME_SECRET: &str = "8693e641ae2bbe9ea802c736f42027b03f86afe63cae315e7169c9c496c17332";
  const ANOTHER_PUBLIC: &str = "6866b33e7935752bb972f363fe0567902616075878392ff7159f5fd4a2672827";
  const ANOTHER_SECRET: &str = "7693e641ae2bbe9ea802c736f42027b03f86afe63cae315e7169c9c496c17331";

  fn secret(hex: &str) -> [u8; 32] {
    decode_base16(hex.as_bytes()).unwrap().try_into().unwrap()
  }

  /// `mkKeyPairs` through a request file: the command a key pair signs, or
  /// the request failure.
  fn import(key_pair: &str) -> Result<Command, RequestError> {
    let yaml = format!("code: \"(somePactFunction)\"\nnonce: \"a-nonce\"\nkeyPairs:\n  - {key_pair}\n");
    ApiRequest::from_yaml(&yaml)?.signed_command(Path::new("."), Time::from_posix_micros(0))
  }

  /// The single signer of a command signed from a request file, after
  /// checking that its signature verifies.
  fn imported_signer(cmd: &Command) -> Signer {
    let verified = cmd.verify().unwrap();
    let [signer] = <[Signer; 1]>::try_from(verified.payload.signers).unwrap();
    signer
  }

  #[test]
  fn imports_an_ed25519_key_pair() {
    let cmd = import(&format!(
      "{{public: {SOME_PUBLIC}, secret: {SOME_SECRET}, scheme: ED25519}}"
    ))
    .unwrap();
    let signer = imported_signer(&cmd);
    assert_eq!(signer.pub_key, SOME_PUBLIC);
    assert_eq!(signer.address, None);
  }

  #[test]
  fn a_key_pair_without_a_scheme_is_ed25519() {
    let cmd = import(&format!("{{public: {SOME_PUBLIC}, secret: {SOME_SECRET}}}")).unwrap();
    let signer = imported_signer(&cmd);
    assert_eq!(signer.pub_key, SOME_PUBLIC);
    assert_eq!(signer.scheme.unwrap_or(Scheme::Ed25519), Scheme::Ed25519);
  }

  #[test]
  fn derives_the_public_key_from_the_secret() {
    let cmd = import(&format!("{{secret: {SOME_SECRET}, scheme: ED25519}}")).unwrap();
    assert_eq!(imported_signer(&cmd).pub_key, SOME_PUBLIC);
  }

  #[test]
  fn rejects_a_public_key_that_is_not_the_derived_one() {
    let fake = "c640e94730fb7b7fce01b11086645741fcb5174d1c634888b9d146613730243a171833259cd7dab9b3435421dcb2816d3efa55033ff0899de6cc8b1e0b20e56c";
    let e = import(&format!("{{public: {fake}, secret: {SOME_SECRET}, scheme: ED25519}}")).unwrap_err();
    assert!(matches!(e, RequestError::Request(_)), "{e:?}");
    let e = import(&format!("{{public: {ANOTHER_PUBLIC}, secret: {SOME_SECRET}}}")).unwrap_err();
    assert!(matches!(e, RequestError::Request(_)), "{e:?}");
  }

  fn ed25519_signer(public: &str) -> Signer {
    Signer {
      scheme: Some(Scheme::Ed25519),
      pub_key: public.to_owned(),
      address: None,
      clist: Vec::new(),
    }
  }

  fn some_sig(hash: &PactHash) -> UserSig {
    UserSig::Ed25519(encode_base16(&ed25519_sign(&secret(SOME_SECRET), hash.as_bytes())))
  }

  #[test]
  fn a_signature_fails_for_a_signer_with_another_address() {
    let hash = PactHash::of(b"(somePactFunction)");
    let sig = some_sig(&hash);
    assert_eq!(
      verify_user_sig(&hash, &sig, &ed25519_signer(SOME_PUBLIC), SigSchemes::Classic),
      Ok(())
    );
    let wrong = Signer {
      address: Some(ANOTHER_PUBLIC.to_owned()),
      ..ed25519_signer(SOME_PUBLIC)
    };
    assert!(verify_user_sig(&hash, &sig, &wrong, SigSchemes::Classic).is_err());
  }

  #[test]
  fn a_signature_fails_for_a_signer_with_another_scheme() {
    let hash = PactHash::of(b"(somePactFunction)");
    let wrong = Signer {
      scheme: Some(Scheme::WebAuthn),
      ..ed25519_signer(SOME_PUBLIC)
    };
    assert!(verify_user_sig(&hash, &some_sig(&hash), &wrong, SigSchemes::Classic).is_err());
  }

  /// `mkCommandWithDynKeys'`: a payload naming `signers`, signed by `keys`.
  fn command(signers: &[&str], keys: &[&str]) -> Command {
    let payload = Payload {
      rpc: PactRpc::Exec(ExecMsg {
        code: "(somePactFunction)".to_owned(),
        data: PactValue::Unit,
      }),
      nonce: "nonce".to_owned(),
      meta: PublicMeta::default(),
      signers: signers.iter().map(|s| ed25519_signer(s)).collect(),
      verifiers: None,
      network_id: None,
    };
    let cmd = payload.to_json();
    let hash = PactHash::of(cmd.as_bytes());
    let sigs = keys
      .iter()
      .map(|k| UserSig::Ed25519(encode_base16(&ed25519_sign(&secret(k), hash.as_bytes()))))
      .collect();
    Command { cmd, hash, sigs }
  }

  #[test]
  fn a_command_signed_by_another_key_fails() {
    assert!(command(&[SOME_PUBLIC], &[SOME_SECRET]).verify().is_ok());
    assert!(matches!(
      command(&[ANOTHER_PUBLIC], &[SOME_SECRET]).verify(),
      Err(CommandError::InvalidSigs(_))
    ));
  }

  #[test]
  fn a_command_with_more_signatures_than_signers_fails() {
    assert_eq!(
      command(&[ANOTHER_PUBLIC], &[ANOTHER_SECRET, SOME_SECRET])
        .verify()
        .map(|_| ()),
      Err(CommandError::SigCountMismatch)
    );
  }

  /// `CommandTests.hs`: a command signed by a fresh key verifies. Its
  /// metadata there is the number 1, decoded at a metadata type of `Int`;
  /// the server decodes metadata as public metadata, so it is that here.
  #[test]
  fn a_freshly_signed_command_verifies() {
    let pair = generate_ed25519_keypair().unwrap();
    let payload = Payload {
      rpc: PactRpc::Exec(ExecMsg {
        code: "(+ 1 2)".to_owned(),
        data: PactValue::Unit,
      }),
      nonce: "nonce".to_owned(),
      meta: PublicMeta::default(),
      signers: vec![ed25519_signer(&encode_base16(&pair.public))],
      verifiers: None,
      network_id: None,
    };
    let cmd = payload.to_json();
    let hash = PactHash::of(cmd.as_bytes());
    let sig = UserSig::Ed25519(encode_base16(&ed25519_sign(&pair.secret, hash.as_bytes())));
    let cmd = Command {
      cmd,
      hash,
      sigs: vec![sig],
    };
    assert!(cmd.verify().is_ok());
  }

  /// A signature from a WebAuthn browser session.
  fn session_sig() -> UserSig {
    UserSig::WebAuthn(WebAuthnSig {
      authenticator_data: "+cNxurbmvuKrkAKBTgIRX89NPS7FT5KydvqIN951zwoBAAAADQ==".to_owned(),
      client_data_json: "eyJ0eXBlIjoid2ViYXV0aG4uZ2V0IiwiY2hhbGxlbmdlIjoiTkFDbG5makJiT2o3R2ZuRTg2YzJOZVZHaTBZUkRKcllidUF0cmhFUzJiYyIsIm9yaWdpbiI6Imh0dHBzOi8vZ3JlZy10ZXN0aW5nLTIwMjMtMDItMDcuZ2l0aHViLmlvIiwiY3Jvc3NPcmlnaW4iOmZhbHNlfQ".to_owned(),
      signature: "MEYCIQDwQF19+Wjxs0boANssWEKoUFKhwHgiaycIeU5kRlY+RwIhAIAfCOUDVHr5aCrVQ1pbvCEw1xkeF0s4yjD48sDe9uO7".to_owned(),
    })
  }

  const SESSION_KEY: &str = "a5010203262001215820025b213619e0cbeadf7a4c62784f865d61c4da9268c724fa133efcf90ca7e00222582062ab25b410da272d9f2505b509bf599ac04f34888fad7cbb107d368add79edf1";
  const SESSION_HASH: &str = "NAClnfjBbOj7GfnE86c2NeVGi0YRDJrYbuAtrhES2bc";

  fn webauthn_signer(scheme: Option<Scheme>, key: &str) -> Signer {
    Signer {
      scheme,
      pub_key: key.to_owned(),
      address: None,
      clist: Vec::new(),
    }
  }

  #[test]
  fn verifies_a_webauthn_signature() {
    let hash = PactHash::parse(SESSION_HASH).unwrap();
    let signer = webauthn_signer(Some(Scheme::WebAuthn), SESSION_KEY);
    assert_eq!(
      verify_user_sig(&hash, &session_sig(), &signer, SigSchemes::Classic),
      Ok(())
    );
  }

  #[test]
  fn a_webauthn_signature_needs_its_key() {
    let hash = PactHash::parse(SESSION_HASH).unwrap();
    let signer = webauthn_signer(Some(Scheme::WebAuthn), SOME_PUBLIC);
    assert!(verify_user_sig(&hash, &session_sig(), &signer, SigSchemes::Classic).is_err());
  }

  #[test]
  fn a_webauthn_signature_needs_its_hash() {
    let hash = PactHash::parse("P7wJLbk1B1fiq09-6Xkr_NL1IgraWkvGhEh_YMYDQ2k").unwrap();
    let signer = webauthn_signer(Some(Scheme::WebAuthn), SESSION_KEY);
    assert!(verify_user_sig(&hash, &session_sig(), &signer, SigSchemes::Classic).is_err());
  }

  #[test]
  fn a_webauthn_signature_needs_the_webauthn_scheme() {
    let hash = PactHash::parse(SESSION_HASH).unwrap();
    let signer = webauthn_signer(None, SESSION_KEY);
    assert!(verify_user_sig(&hash, &session_sig(), &signer, SigSchemes::Classic).is_err());
  }

  #[test]
  fn signs_and_verifies_with_a_webauthn_ed25519_key() {
    let pair = generate_ed25519_keypair().unwrap();
    let hash = PactHash::parse(SESSION_HASH).unwrap();
    let assertion = sign_webauthn_ed25519(&pair.secret, b"fake-authdata", &hash);
    let sig = UserSig::WebAuthn(WebAuthnSig {
      client_data_json: assertion.client_data_json,
      authenticator_data: assertion.authenticator_data,
      signature: assertion.signature,
    });
    let key = encode_base16(&encode_webauthn_ed25519_key(&pair.public));
    let signer = webauthn_signer(Some(Scheme::WebAuthn), &key);
    assert_eq!(verify_user_sig(&hash, &sig, &signer, SigSchemes::Classic), Ok(()));
    let other = PactHash::of(b"fake-data");
    assert!(verify_user_sig(&other, &sig, &signer, SigSchemes::Classic).is_err());
  }

  /// Builds that run Pact verify WebAuthn signatures on P-384 and P-521,
  /// which the JavaScript runtime packages leave out.
  #[test]
  fn builds_with_the_vm_verify_p384_and_p521_webauthn() {
    use kda_pact_crypto::{EcCurve, sign_webauthn_ecdsa};

    let hash = PactHash::of(b"a command");
    for (curve, secret) in [(EcCurve::P384, [5u8; 48].to_vec()), (EcCurve::P521, [1u8; 66].to_vec())] {
      let (cose, assertion) = sign_webauthn_ecdsa(curve, &secret, &[9; 37], &hash).unwrap();
      let signer = Signer {
        scheme: Some(Scheme::WebAuthn),
        pub_key: format!("WEBAUTHN-{}", encode_base16(&cose)),
        address: None,
        clist: Vec::new(),
      };
      let sig = UserSig::WebAuthn(WebAuthnSig {
        client_data_json: assertion.client_data_json.clone(),
        authenticator_data: assertion.authenticator_data.clone(),
        signature: assertion.signature.clone(),
      });
      assert_eq!(
        verify_user_sig(&hash, &sig, &signer, SigSchemes::Classic),
        Ok(()),
        "{}",
        curve.name()
      );
      let other = PactHash::of(b"another command");
      assert!(
        verify_user_sig(&other, &sig, &signer, SigSchemes::Classic).is_err(),
        "{}",
        curve.name()
      );
    }
  }
}

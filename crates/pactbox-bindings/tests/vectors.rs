//! Vectors the runtime packages' contract tests check themselves against,
//! computed here by `pactbox-api` and `pactbox-crypto` directly, not
//! through the bindings (`UPDATE_SNAPSHOTS=1` rewrites them).

#[cfg(test)]
mod vectors {
  use std::path::PathBuf;
  use std::sync::Arc;

  use pactbox_api::{
    ExecMsg, KeyFile, PactRpc, Payload, PublicMeta, Scheme, SigCapability, Signer, SigningKey, WebAuthnSig,
  };
  use pactbox_crypto::{EcCurve, PactHash, SlhDsa, ed25519_public_key, encode_base16, sign_webauthn_ecdsa};
  use pactbox_num::{Decimal, Integer};
  use pactbox_value::json::string;
  use pactbox_value::{Field, Object, PactValue, QualifiedName, Text};

  const SECRET: [u8; 32] = [7; 32];

  fn quoted(s: &str) -> String {
    let mut out = String::new();
    string(&mut out, s);
    out
  }

  /// A command signed by a P-384 WebAuthn key, which the runtime packages
  /// refuse: the key, the command's text and the signature.
  fn p384_vector(payload: &Payload, hash: &PactHash) -> (String, String, String) {
    // The key comes with any signature; the command it signs names the key.
    let (cose, _) = sign_webauthn_ecdsa(EcCurve::P384, &[5; 48], &[9; 37], hash).unwrap();
    let webauthn_key = format!("WEBAUTHN-{}", encode_base16(&cose));
    let webauthn_payload = Payload {
      signers: vec![Signer {
        scheme: Some(Scheme::WebAuthn),
        pub_key: webauthn_key.clone(),
        address: None,
        clist: Vec::new(),
      }],
      ..payload.clone()
    };
    let webauthn_cmd = webauthn_payload.to_client_json().unwrap();
    let (_, assertion) = sign_webauthn_ecdsa(
      EcCurve::P384,
      &[5; 48],
      &[9; 37],
      &PactHash::of(webauthn_cmd.as_bytes()),
    )
    .unwrap();
    let webauthn_sig = WebAuthnSig {
      client_data_json: assertion.client_data_json,
      authenticator_data: assertion.authenticator_data,
      signature: assertion.signature,
    }
    .to_json();
    (webauthn_key, webauthn_cmd, webauthn_sig)
  }

  /// A command signed by an Ed448 key, deterministically (RFC 8032): the
  /// key's secret, its 114-hex public key, its 64-hex keyset digest, the
  /// command's text and the 228-hex signature.
  fn ed448_vector(payload: &Payload) -> (String, String, String, String, String) {
    let key = SigningKey::ed448([9; 57]);
    let signed = Payload {
      signers: vec![key.signer(Vec::new())],
      meta: PublicMeta {
        sender: key.account(),
        ..payload.meta.clone()
      },
      ..payload.clone()
    };
    let cmd = signed.to_client_json().unwrap();
    let sig = key.sign(&PactHash::of(cmd.as_bytes()));
    (
      key.secret_hex().to_string(),
      key.public_hex(),
      key.keyset_key(),
      cmd,
      sig,
    )
  }

  /// A command signed by an SLH-DSA-SHA2-128s key, deterministically: the
  /// key's secret, its keyset key, the command's text and the signature.
  fn slh_dsa_vector(payload: &Payload) -> (String, String, String, String) {
    let pair = SlhDsa::Sha128s.keypair_from_seeds(&[11; 48], 2);
    let key = SigningKey::SlhDsa(pair.clone());
    let signed = Payload {
      signers: vec![key.signer(Vec::new())],
      meta: PublicMeta {
        sender: key.account(),
        ..payload.meta.clone()
      },
      ..payload.clone()
    };
    let cmd = signed.to_client_json().unwrap();
    // Signed deterministically so the recorded vector stays the same from
    // run to run; keys sign hedged.
    let sig = pactbox_crypto::encode_base64url(&pair.sign_chainweb_deterministic(&PactHash::of(cmd.as_bytes())));
    (key.secret_hex().to_string(), key.keyset_key(), cmd, sig)
  }

  #[test]
  fn vectors_are_current() {
    let public = encode_base16(&ed25519_public_key(&SECRET));
    let key = KeyFile {
      public: ed25519_public_key(&SECRET),
      secret: SECRET,
    };
    let decimal = |s: &str| PactValue::Decimal(Decimal::read_haskell(s).unwrap());
    let payload = Payload {
      rpc: PactRpc::Exec(ExecMsg {
        code: "(coin.transfer \"a\" \"b\" (read-decimal \"amount\"))".to_owned(),
        data: PactValue::Object(Arc::new(Object::from_fields(vec![
          (Field(Text::from("amount")), decimal("1.5")),
          (
            Field(Text::from("count")),
            PactValue::Integer(Integer::parse("170141183460469231731687303715884105727").unwrap()),
          ),
          (
            Field(Text::from("note")),
            PactValue::String(Text::from("tab\there \u{8}")),
          ),
        ]))),
      }),
      nonce: "vector".to_owned(),
      meta: PublicMeta {
        chain_id: "1".to_owned(),
        sender: format!("k:{public}"),
        gas_limit: 2_500,
        gas_price: Decimal::read_haskell("0.00000001").unwrap(),
        ttl: Integer::from(900_i64),
        creation_time: Integer::from(1_700_000_000_i64),
      },
      signers: vec![Signer {
        scheme: None,
        pub_key: public.clone(),
        address: None,
        clist: vec![SigCapability {
          name: QualifiedName::parse("coin.TRANSFER").unwrap(),
          args: vec![
            PactValue::String(Text::from("a")),
            PactValue::String(Text::from("b")),
            decimal("1.5"),
          ],
        }],
      }],
      verifiers: None,
      network_id: Some("testnet06".to_owned()),
    };
    let cmd = payload.to_client_json().unwrap();
    let hash = PactHash::of(cmd.as_bytes());
    let (webauthn_key, webauthn_cmd, webauthn_sig) = p384_vector(&payload, &hash);
    let (ed448_secret, ed448_pub, ed448_key, ed448_cmd, ed448_sig) = ed448_vector(&payload);
    let (slh_secret, slh_key, slh_cmd, slh_sig) = slh_dsa_vector(&payload);
    let texts = ["", "pact", "{\"a\":1}"];
    let hashes: Vec<String> = texts
      .iter()
      .map(|t| format!("[{}, {}]", quoted(t), quoted(&PactHash::of(t.as_bytes()).to_text())))
      .collect();
    let text = format!(
      "{{\n  \"secret\": {},\n  \"public\": {},\n  \"hashes\": [{}],\n  \"cmd\": {},\n  \"hash\": {},\n  \"sig\": {},\n  \"p384\": {{ \"publicKey\": {}, \"cmd\": {}, \"sig\": {} }},\n  \"ed448\": {{ \"secret\": {}, \"publicKey\": {}, \"keysetKey\": {}, \"cmd\": {}, \"sig\": {} }},\n  \"slhDsa\": {{ \"secret\": {}, \"keysetKey\": {}, \"cmd\": {}, \"sig\": {} }}\n}}\n",
      quoted(&encode_base16(&SECRET)),
      quoted(&public),
      hashes.join(", "),
      quoted(&cmd),
      quoted(&hash.to_text()),
      quoted(&key.sign(&hash)),
      quoted(&webauthn_key),
      quoted(&webauthn_cmd),
      quoted(&webauthn_sig),
      quoted(&ed448_secret),
      quoted(&ed448_pub),
      quoted(&ed448_key),
      quoted(&ed448_cmd),
      quoted(&ed448_sig),
      quoted(&slh_secret),
      quoted(&slh_key),
      quoted(&slh_cmd),
      quoted(&slh_sig),
    );
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/runtime/test/vectors.json");
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
      std::fs::create_dir_all(path.parent().unwrap()).unwrap();
      std::fs::write(&path, &text).unwrap();
    }
    assert_eq!(
      std::fs::read_to_string(&path).unwrap_or_default(),
      text,
      "{} is out of date",
      path.display()
    );
  }
}

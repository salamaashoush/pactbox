//! Post-quantum signatures on a local network: a `q:` account funded and
//! spent with an SLH-DSA signature through `/send`'s checks, a signature
//! with one bit flipped refused, on a network with `Chainweb33` in force
//! from genesis; and the same commands on `development`, where the fork
//! never comes and everything stays chainweb-node 3.2.1's.

#[cfg(test)]
mod tests {
  use pactbox_api::{CommandResult, PactResult, UserSig};
  use pactbox_chainweb_version::ForkHeight;
  use pactbox_crypto::{SlhDsa, SlhDsaKeypair};
  use pactbox_network::genesis::ACCOUNTS;
  use pactbox_network::{ChainGraph, ChainId, ChainwebVersion, Network, NetworkConfig, Tx, cap};
  use pactbox_num::Decimal;
  use pactbox_value::{Field, Object, PactValue};

  const C0: ChainId = ChainId(0);

  fn network(post_quantum: bool) -> Network {
    let version = ChainwebVersion::development_with(ChainGraph::pair());
    let version = if post_quantum {
      version.with_chainweb33(ForkHeight::Genesis)
    } else {
      version
    };
    Network::new(NetworkConfig {
      version,
      ..NetworkConfig::development()
    })
    .expect("genesis runs")
  }

  fn key(scheme: SlhDsa) -> SlhDsaKeypair {
    let seeds: Vec<u8> = (0u8..).take(3 * scheme.n()).collect();
    scheme.keypair_from_seeds(&seeds, 4)
  }

  fn string(s: &str) -> PactValue {
    PactValue::String(s.into())
  }

  fn decimal(s: &str) -> PactValue {
    PactValue::Decimal(Decimal::parse(s).expect("decimal"))
  }

  fn value(r: &CommandResult) -> Result<&PactValue, String> {
    match &r.result {
      PactResult::Success(v) => Ok(v),
      PactResult::Failure(e) => Err(e.message.clone()),
    }
  }

  /// `sender00` creates `account`, guarded by `key`'s keyset, with 10.0.
  fn fund(net: &mut Network, account: &str, key: &SlhDsaKeypair) -> CommandResult {
    let payer = ACCOUNTS[0];
    let keyset = PactValue::Object(std::sync::Arc::new(Object::from_fields([
      (
        Field("keys".into()),
        PactValue::List(vec![string(&key.keyset_key())].into()),
      ),
      (Field("pred".into()), string("keys-all")),
    ])));
    let data = PactValue::Object(std::sync::Arc::new(Object::from_fields([(Field("ks".into()), keyset)])));
    let tx = Tx::exec(format!(
      "(coin.transfer-create \"{}\" \"{account}\" (read-keyset \"ks\") 10.0)",
      payer.name
    ))
    .data(data)
    .sender(payer.name)
    .signed_by(
      payer.public_key,
      payer.secret_bytes(),
      vec![
        cap("coin.GAS", Vec::new()).expect("cap"),
        cap(
          "coin.TRANSFER",
          vec![string(payer.name), string(account), decimal("10.0")],
        )
        .expect("cap"),
      ],
    );
    net.send(C0, &tx).expect("runs")
  }

  /// `account` pays 1.0 to `sender01`, signed with `key`.
  fn spend(account: &str, key: &SlhDsaKeypair) -> Tx {
    Tx::exec(format!("(coin.transfer \"{account}\" \"sender01\" 1.0)"))
      .sender(account)
      .gas_limit(10_000)
      .signed_by_slh_dsa(
        key,
        vec![
          cap("coin.GAS", Vec::new()).expect("cap"),
          cap(
            "coin.TRANSFER",
            vec![string(account), string("sender01"), decimal("1.0")],
          )
          .expect("cap"),
        ],
      )
  }

  /// Runs `code`, paid for by a development account.
  fn query(net: &mut Network, code: &str) -> CommandResult {
    let payer = ACCOUNTS[9];
    let tx = Tx::exec(code)
      .sender(payer.name)
      .signed_by(payer.public_key, payer.secret_bytes(), Vec::new());
    net.send(C0, &tx).expect("runs")
  }

  fn balance(net: &mut Network, account: &str) -> String {
    let r = query(net, &format!("(coin.get-balance \"{account}\")"));
    match value(&r) {
      Ok(PactValue::Decimal(d)) => d.to_string(),
      other => panic!("{other:?}"),
    }
  }

  #[test]
  fn a_q_account_is_funded_and_spent_with_slh_dsa() {
    for scheme in SlhDsa::ALL {
      let mut net = network(true);
      let key = key(scheme);
      let account = format!("q:{}", key.public_key_hex());
      let funded = fund(&mut net, &account, &key);
      assert_eq!(value(&funded).map(|_| ()), Ok(()), "{}", scheme.name());
      let principal = query(
        &mut net,
        &format!(
          "[(is-principal \"{account}\") (typeof-principal \"{account}\") (validate-principal (at 'guard (coin.details \"{account}\")) \"{account}\")]"
        ),
      );
      assert_eq!(
        value(&principal).map(PactValue::to_stable_json),
        Ok("[true,\"q:\",true]".to_owned())
      );

      let command = net.command(C0, &spend(&account, &key)).expect("chain 0");
      let spent = net.submit(C0, &command).expect("accepted by /send");
      assert_eq!(value(&spent).map(|_| ()), Ok(()), "{}", scheme.name());
      // The initial gas includes the scheme's price per signature.
      let price = match scheme {
        SlhDsa::Sha128s => 816,
        SlhDsa::Sha192s => 1_584,
        SlhDsa::Sha256s => 3_992,
      };
      assert!(spent.gas > price, "{} used {}", scheme.name(), spent.gas);
      let left = balance(&mut net, &account);
      assert!(left.starts_with("8.99"), "{left}");

      let mut flipped = net.command(C0, &spend(&account, &key)).expect("chain 0");
      let Some(UserSig::SlhDsa(sig)) = flipped.sigs.first_mut() else {
        panic!("an SLH-DSA signature");
      };
      let mut bytes = pactbox_crypto::decode_base64url(sig.as_bytes()).expect("base64url");
      bytes[1000] ^= 0x01;
      *sig = pactbox_crypto::encode_base64url(&bytes);
      let refused = net.submit(C0, &flipped).expect_err("refused").to_string();
      assert!(
        refused.ends_with(
          "failed with: Invalid transaction sigs: The signature at position 0 is invalid: Signature verification failed."
        ),
        "{refused}"
      );
    }
  }

  /// Without `Chainweb33`, a `q` key is no keyset key, `q:` is no
  /// principal, and a command naming an SLH-DSA scheme does not decode, as
  /// on chainweb-node 3.2.1.
  #[test]
  fn without_chainweb33_there_are_no_slh_dsa_keys() {
    let mut net = network(false);
    let key = key(SlhDsa::Sha128s);
    let account = format!("q:{}", key.public_key_hex());
    let funded = fund(&mut net, &account, &key);
    let message = value(&funded).expect_err("refused");
    assert!(message.starts_with("Invalid keyset format"), "{message}");
    let principal = query(
      &mut net,
      &format!("[(is-principal \"{account}\") (typeof-principal \"{account}\")]"),
    );
    assert_eq!(
      value(&principal).map(PactValue::to_stable_json),
      Ok("[false,\"\"]".to_owned())
    );
    let command = net.command(C0, &spend(&account, &key)).expect("chain 0");
    let refused = net.submit(C0, &command).expect_err("refused").to_string();
    assert_eq!(
      refused,
      "reading JSON for transaction failed: Error in $.signers[0].scheme: Unsupported PPKScheme: \"SLH-DSA-SHA2-128s\""
    );
  }

  /// Ed448 on `Chainweb33`: its 57-byte public key hashes with Blake2b-256 into
  /// a standard 64-hex keyset key and `k:` principal, passes `/send` signature
  /// verification, and rejects bit-flipped signatures; without `Chainweb33`,
  /// `ED448` is rejected at decode time just like on chainweb-node 3.2.1.
  #[test]
  fn an_ed448_account_is_funded_and_spent_with_ed448() {
    let secret = [0x33u8; 57];
    let key = pactbox_api::SigningKey::ed448(secret);
    let account = key.account();
    assert!(account.starts_with("k:") && account.len() == 66, "{account}");

    let fund_ed448 = |net: &mut Network| -> CommandResult {
      let payer = ACCOUNTS[0];
      let keyset = PactValue::Object(std::sync::Arc::new(Object::from_fields([
        (
          Field("keys".into()),
          PactValue::List(vec![string(&key.keyset_key())].into()),
        ),
        (Field("pred".into()), string("keys-all")),
      ])));
      let data = PactValue::Object(std::sync::Arc::new(Object::from_fields([(Field("ks".into()), keyset)])));
      let tx = Tx::exec(format!(
        "(coin.transfer-create \"{}\" \"{account}\" (read-keyset \"ks\") 10.0)",
        payer.name
      ))
      .data(data)
      .sender(payer.name)
      .signed_by(
        payer.public_key,
        payer.secret_bytes(),
        vec![
          cap("coin.GAS", Vec::new()).expect("cap"),
          cap(
            "coin.TRANSFER",
            vec![string(payer.name), string(&account), decimal("10.0")],
          )
          .expect("cap"),
        ],
      );
      net.send(C0, &tx).expect("runs")
    };

    let spend_ed448 = || {
      Tx::exec(format!("(coin.transfer \"{account}\" \"sender01\" 1.0)"))
        .sender(&account)
        .gas_limit(2_500)
        .signed_by_ed448(
          secret,
          vec![
            cap("coin.GAS", Vec::new()).expect("cap"),
            cap(
              "coin.TRANSFER",
              vec![string(&account), string("sender01"), decimal("1.0")],
            )
            .expect("cap"),
          ],
        )
    };

    let mut net = network(true);
    let funded = fund_ed448(&mut net);
    assert_eq!(value(&funded).map(|_| ()), Ok(()));
    let principal = query(
      &mut net,
      &format!(
        "[(is-principal \"{account}\") (typeof-principal \"{account}\") (validate-principal (at 'guard (coin.details \"{account}\")) \"{account}\")]"
      ),
    );
    assert_eq!(
      value(&principal).map(PactValue::to_stable_json),
      Ok("[true,\"k:\",true]".to_owned())
    );

    let command = net.command(C0, &spend_ed448()).expect("chain 0");
    let spent = net.submit(C0, &command).expect("accepted by /send");
    assert_eq!(value(&spent).map(|_| ()), Ok(()));
    assert!(spent.gas > 145, "gas was {}", spent.gas);
    let left = balance(&mut net, &account);
    assert!(left.starts_with("8.99"), "{left}");

    let mut flipped = net.command(C0, &spend_ed448()).expect("chain 0");
    let Some(UserSig::Ed448(sig)) = flipped.sigs.first_mut() else {
      panic!("an ED448 signature");
    };
    let mut bytes = pactbox_crypto::decode_base16(sig.as_bytes()).expect("hex");
    bytes[10] ^= 0x01;
    *sig = pactbox_crypto::encode_base16(&bytes);
    let refused = net.submit(C0, &flipped).expect_err("refused").to_string();
    assert!(
      refused.ends_with(
        "failed with: Invalid transaction sigs: The signature at position 0 is invalid: Invalid ED448 Signature."
      ),
      "{refused}"
    );

    // Without Chainweb33, ED448 commands fail JSON decoding with Pact 4's error.
    let mut classic = network(false);
    let cmd = classic.command(C0, &spend_ed448()).expect("chain 0");
    let refused = classic.submit(C0, &cmd).expect_err("refused").to_string();
    assert_eq!(
      refused,
      "reading JSON for transaction failed: Error in $.signers[0].scheme: Unsupported PPKScheme: \"ED448\""
    );
  }

  /// A hybrid account, one keyset holding an SLH-DSA-SHA2-192s, an Ed448
  /// and an Ed25519 key under `keys-all`: a mixed keyset is a `w:`
  /// principal, and it spends only with all three schemes' signatures.
  #[test]
  fn a_hybrid_keys_all_account_needs_every_scheme() {
    let slh = key(SlhDsa::Sha192s);
    let ed448_secret = [0x44u8; 57];
    let ed448 = pactbox_api::SigningKey::ed448(ed448_secret);
    let ed25519_secret = [0x25u8; 32];
    let ed25519 = pactbox_api::SigningKey::ed25519(ed25519_secret);
    let keyset = PactValue::Object(std::sync::Arc::new(Object::from_fields([
      (
        Field("keys".into()),
        PactValue::List(
          vec![
            string(&slh.keyset_key()),
            string(&ed448.keyset_key()),
            string(&ed25519.keyset_key()),
          ]
          .into(),
        ),
      ),
      (Field("pred".into()), string("keys-all")),
    ])));
    let data = PactValue::Object(std::sync::Arc::new(Object::from_fields([(Field("ks".into()), keyset)])));

    let mut net = network(true);
    let payer = ACCOUNTS[9];
    let principal = Tx::exec("(create-principal (read-keyset \"ks\"))")
      .data(data.clone())
      .sender(payer.name)
      .signed_by(payer.public_key, payer.secret_bytes(), Vec::new());
    let principal = net.send(C0, &principal).expect("runs");
    let account = match value(&principal) {
      Ok(PactValue::String(s)) => s.to_string(),
      other => panic!("{other:?}"),
    };
    assert!(account.starts_with("w:"), "{account}");

    let payer = ACCOUNTS[0];
    let fund = Tx::exec(format!(
      "(coin.transfer-create \"{}\" \"{account}\" (read-keyset \"ks\") 10.0)",
      payer.name
    ))
    .data(data)
    .sender(payer.name)
    .signed_by(
      payer.public_key,
      payer.secret_bytes(),
      vec![
        cap("coin.GAS", Vec::new()).expect("cap"),
        cap(
          "coin.TRANSFER",
          vec![string(payer.name), string(&account), decimal("10.0")],
        )
        .expect("cap"),
      ],
    );
    let funded = net.send(C0, &fund).expect("runs");
    assert_eq!(value(&funded).map(|_| ()), Ok(()));

    let caps = || {
      vec![
        cap("coin.GAS", Vec::new()).expect("cap"),
        cap(
          "coin.TRANSFER",
          vec![string(&account), string("sender01"), decimal("1.0")],
        )
        .expect("cap"),
      ]
    };
    let transfer = |with_ed448: bool| {
      let tx = Tx::exec(format!("(coin.transfer \"{account}\" \"sender01\" 1.0)"))
        .sender(&account)
        .gas_limit(10_000)
        .signed_by_slh_dsa(&slh, caps())
        .signed_by(ed25519.public_hex(), ed25519_secret, caps());
      if with_ed448 {
        tx.signed_by_ed448(ed448_secret, caps())
      } else {
        tx
      }
    };

    let missing = net.command(C0, &transfer(false)).expect("chain 0");
    let refused = net.submit(C0, &missing).expect_err("refused").to_string();
    assert!(
      refused.contains("Failed to buy gas: Keyset failure ( keys-all ):"),
      "{refused}"
    );
    assert_eq!(balance(&mut net, &account), "10.0");

    let command = net.command(C0, &transfer(true)).expect("chain 0");
    let spent = net.submit(C0, &command).expect("accepted by /send");
    assert_eq!(value(&spent).map(|_| ()), Ok(()));
    assert!(spent.gas > 1_584 + 145 + 21, "gas was {}", spent.gas);
    let left = balance(&mut net, &account);
    assert!(left.starts_with("8.9"), "{left}");
  }
}

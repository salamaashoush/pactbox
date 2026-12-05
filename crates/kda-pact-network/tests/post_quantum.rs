//! Post-quantum signatures on a local network: a `q:` account funded and
//! spent with an SLH-DSA signature through `/send`'s checks, a signature
//! with one bit flipped refused, on a network with `Chainweb33` in force
//! from genesis; and the same commands on `development`, where the fork
//! never comes and everything stays chainweb-node 3.2.1's.

#[cfg(test)]
mod tests {
  use kda_chainweb_version::ForkHeight;
  use kda_pact_api::{CommandResult, PactResult, UserSig};
  use kda_pact_crypto::{SlhDsa, SlhDsaKeypair};
  use kda_pact_network::genesis::ACCOUNTS;
  use kda_pact_network::{ChainGraph, ChainId, ChainwebVersion, Network, NetworkConfig, Tx, cap};
  use kda_pact_num::Decimal;
  use kda_pact_value::{Field, Object, PactValue};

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
      let mut bytes = kda_pact_crypto::decode_base64url(sig.as_bytes()).expect("base64url");
      bytes[1000] ^= 0x01;
      *sig = kda_pact_crypto::encode_base64url(&bytes);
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
}

//! The prelude: mainnet's well-known modules beyond Chainweb's genesis,
//! installed in the first block after it.

#[cfg(test)]
mod tests {
  use kda_chainweb_version::TESTNET06_FAUCET;
  use kda_pact_api::LocalOptions;
  use kda_pact_api::{CommandResult, PactResult};
  use kda_pact_network::genesis::ACCOUNTS;
  use kda_pact_network::{
    ChainGraph, ChainId, ChainwebVersion, LocalPackage, LocalResult, Network, NetworkConfig, NetworkError,
    SeededAccount, Tx, cap, prelude,
  };
  use kda_pact_num::{Decimal, Integer};
  use kda_pact_value::PactValue;

  fn with_prelude() -> Network {
    Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(ChainGraph::petersen()),
      packages: prelude(),
      ..NetworkConfig::development()
    })
    .unwrap_or_else(|e| panic!("{e}"))
  }

  fn local(net: &mut Network, chain: ChainId, code: &str) -> PactValue {
    let command = net.command(chain, &Tx::exec(code)).unwrap_or_else(|e| panic!("{e}"));
    match net.local(chain, &command, LocalOptions::default()) {
      Ok(LocalResult::Legacy(CommandResult {
        result: PactResult::Success(v),
        ..
      })) => v,
      other => panic!("{code}: {other:?}"),
    }
  }

  fn source(path: &str) -> String {
    std::fs::read_to_string(format!("{}/../../packages/{path}", env!("CARGO_MANIFEST_DIR")))
      .unwrap_or_else(|e| panic!("{path}: {e}"))
  }

  #[test]
  fn every_chain_has_mainnets_code_after_the_first_block() {
    let mut net = with_prelude();
    for chain in net.chains() {
      assert_eq!(chain.height(), 1, "chain {}", chain.id());
      // kip and util (a namespace and their files), then the faucet (its
      // admin keyset and namespace, its module, and the transfer that funds
      // it).
      assert_eq!(chain.block(1).map(|b| b.transactions.transactions.len()), Some(9));
    }
    let chains: Vec<ChainId> = net.chains().iter().map(kda_pact_network::Chain::id).collect();
    for chain in chains {
      for (module, path) in [
        ("kip.account-protocols-v1", "kip/account-protocols-v1.pact"),
        ("util.fungible-util", "util/fungible-util.pact"),
        ("util.guards", "util/guards.pact"),
        ("util.guards1", "util/guards1.pact"),
      ] {
        let code = local(&mut net, chain, &format!("(at 'code (describe-module \"{module}\"))"));
        // A module's stored code is its form, without the newline after it.
        let PactValue::String(code) = &code else {
          panic!("{module}: {code:?}")
        };
        assert_eq!(&**code, source(path).trim_end(), "{module} on chain {chain}");
      }
    }
  }

  #[test]
  fn util_ns_admin_is_the_operators_keyset_so_guards1_upgrades_locally() {
    let mut net = with_prelude();
    let operator = ACCOUNTS[0];
    let keyset = local(&mut net, ChainId(3), "(describe-keyset \"util-ns-admin\")");
    assert_eq!(
      keyset.to_stable_json(),
      format!("{{\"pred\":\"keys-all\",\"keys\":[\"{}\"]}}", operator.public_key)
    );
    let upgrade = Tx::exec(format!("(namespace \"util\")\n{}", source("util/guards1.pact")))
      .sender(operator.name)
      .signer(operator.public_key, Vec::new());
    let r = net.send(ChainId(3), &upgrade).unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(r.result, PactResult::Success(_)), "{:?}", r.result);
    let stranger = Tx::exec(format!("(namespace \"util\")\n{}", source("util/guards1.pact")))
      .sender(ACCOUNTS[1].name)
      .signer(ACCOUNTS[1].public_key, Vec::new());
    let r = net.send(ChainId(3), &stranger).unwrap_or_else(|e| panic!("{e}"));
    match &r.result {
      PactResult::Failure(e) => assert!(e.message.starts_with("Keyset failure"), "{}", e.message),
      PactResult::Success(v) => panic!("a stranger upgraded guards1: {v:?}"),
    }
  }

  #[test]
  fn the_faucet_is_testnet06s_and_funds_an_account_through_its_gas_station() {
    let mut net = with_prelude();
    let faucet_account = TESTNET06_FAUCET.account;
    let module = TESTNET06_FAUCET.qualified();
    let code = local(
      &mut net,
      ChainId(0),
      &format!("(at 'code (describe-module \"{module}\"))"),
    );
    let PactValue::String(code) = &code else {
      panic!("{code:?}")
    };
    assert_eq!(&**code, source("faucet/coin-faucet-v1.pact").trim_end());
    // The same module in the same namespace: the same account as testnet06's.
    assert_eq!(
      local(&mut net, ChainId(0), &format!("{module}.FAUCET_ACCOUNT")).render_show(),
      format!("\"{faucet_account}\"")
    );
    // Governed as testnet06's bootstrap governs it: the namespace and the
    // module by a reference to `user.faucet-admin`, here the operator's.
    let operator = ACCOUNTS[0];
    assert_eq!(
      local(&mut net, ChainId(7), "(describe-keyset \"user.faucet-admin\")").to_stable_json(),
      format!("{{\"pred\":\"keys-all\",\"keys\":[\"{}\"]}}", operator.public_key)
    );
    let guarded = local(
      &mut net,
      ChainId(7),
      &format!(
        "(= (at 'admin-guard (describe-namespace \"{}\")) (keyset-ref-guard \"user.faucet-admin\"))",
        TESTNET06_FAUCET.namespace
      ),
    );
    assert_eq!(guarded.render_show(), "true");
    let balance = local(
      &mut net,
      ChainId(5),
      &format!("(coin.get-balance \"{faucet_account}\")"),
    );
    assert_eq!(balance.render_show(), "90000.0");
    // Guarded as the faucet's own `init` opened it.
    let same = local(
      &mut net,
      ChainId(5),
      &format!("(= (at 'guard (coin.details \"{faucet_account}\")) ({module}.create-gas-payer-guard))"),
    );
    assert_eq!(same.render_show(), "true");

    // As Kadena's tools fund an account: a throwaway key signs for the gas
    // station and the transfer; the faucet pays the gas.
    let secret = [5u8; 32];
    let public = kda_pact_crypto::encode_base16(&kda_pact_crypto::ed25519_public_key(&secret));
    let account = format!("k:{public}");
    let amount = PactValue::Decimal(Decimal::from_integer(Integer::from(20)));
    let caps = |account: &str| {
      vec![
        cap(
          &format!("{module}.GAS_PAYER"),
          vec![
            PactValue::String(account.into()),
            PactValue::Integer(Integer::from(1)),
            PactValue::Decimal(Decimal::from_integer(Integer::from(1))),
          ],
        )
        .unwrap(),
        cap(
          "coin.TRANSFER",
          vec![
            PactValue::String(faucet_account.into()),
            PactValue::String(account.into()),
            amount.clone(),
          ],
        )
        .unwrap(),
      ]
    };
    let keyset = PactValue::from_json(
      &kda_pact_value::json::Json::parse(&format!("{{\"keys\":[\"{public}\"],\"pred\":\"keys-all\"}}")).unwrap(),
    )
    .unwrap();
    let data = PactValue::Object(std::sync::Arc::new(kda_pact_value::Object::from_fields([(
      kda_pact_value::Field("ks".into()),
      keyset,
    )])));
    let create = Tx::exec(format!(
      "({module}.create-and-request-coin \"{account}\" (read-keyset 'ks) 20.0)"
    ))
    .data(data)
    .sender(faucet_account)
    .signed_by(public.clone(), secret, caps(&account));
    let r = net.send(ChainId(2), &create).unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(r.result, PactResult::Success(_)), "{:?}", r.result);
    let funded = local(&mut net, ChainId(2), &format!("(coin.get-balance \"{account}\")"));
    assert_eq!(funded.render_show(), "20.0");
    // A second request within the half hour is refused, as on testnet06.
    let again = Tx::exec(format!("({module}.request-coin \"{account}\" 20.0)"))
      .sender(faucet_account)
      .signed_by(public, secret, caps(&account));
    let r = net.send(ChainId(2), &again).unwrap_or_else(|e| panic!("{e}"));
    match &r.result {
      PactResult::Failure(e) => assert!(e.message.contains("every 30 minutes"), "{}", e.message),
      PactResult::Success(v) => panic!("a second request inside the wait succeeded: {v:?}"),
    }
  }

  #[test]
  fn a_package_of_accounts_alone_leaves_its_namespace_as_genesis_has_it() {
    let account = "k:4c31dc9ee7f24177f78b6f518012a208326e2af1f37bb0a2405b5056d0cad628";
    let guard = kda_pact_value::Guard::KeySet(kda_pact_value::KeySet {
      keys: std::collections::BTreeSet::from([account.trim_start_matches("k:").into()]),
      predicate: kda_pact_value::KeySetPredicate::KeysAll,
    });
    let mut net = Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(ChainGraph::petersen()),
      packages: vec![LocalPackage {
        namespace: kda_pact_value::NamespaceName("user".into()),
        admin: None,
        root_keysets: Vec::new(),
        keysets: Vec::new(),
        files: Vec::new(),
        transfers: Vec::new(),
        accounts: vec![SeededAccount {
          name: account.to_owned(),
          guard,
          balance: Decimal::from_integer(Integer::from(1000i64)),
        }],
      }],
      ..NetworkConfig::development()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let balance = local(&mut net, ChainId(0), &format!("(coin.get-balance \"{account}\")"));
    assert_eq!(balance.render_show(), "1000.0");
  }

  #[test]
  fn packages_need_the_genesis_they_install_over() {
    let e = Network::new(NetworkConfig {
      genesis: false,
      packages: prelude(),
      ..NetworkConfig::development()
    })
    .err();
    assert!(matches!(e, Some(NetworkError::PackagesWithoutGenesis)), "{e:?}");
  }

  #[test]
  fn a_network_without_packages_seals_nothing_after_genesis() {
    let net = Network::new(NetworkConfig {
      version: ChainwebVersion::development_with(ChainGraph::petersen()),
      ..NetworkConfig::development()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(net.chains().iter().all(|c| c.height() == 0));
  }
}

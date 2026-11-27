//! The prelude: mainnet's well-known modules beyond Chainweb's genesis,
//! installed in the first block after it.

#[cfg(test)]
mod tests {
  use kda_pact_api::LocalOptions;
  use kda_pact_api::{CommandResult, PactResult};
  use kda_pact_network::genesis::ACCOUNTS;
  use kda_pact_network::{
    ChainGraph, ChainId, ChainwebVersion, LocalResult, Network, NetworkConfig, NetworkError, Tx, prelude,
  };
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
      assert_eq!(chain.block(1).map(|b| b.transactions.transactions.len()), Some(6));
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

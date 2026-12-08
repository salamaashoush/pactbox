//! The development genesis against chainweb-node's generated payloads
//! (`src/Chainweb/BlockHeader/Genesis/Development*Payload.hs` at the
//! revision `genesis/development/README.md` names): every chain's payload
//! hash, which covers each command's bytes and each result with its
//! transaction-log hash, and the hashes of the modules it installs.

#[cfg(test)]
mod tests {
  use pactbox_api::LocalOptions;
  use pactbox_api::PactResult;
  use pactbox_network::genesis::ACCOUNTS;
  use pactbox_network::{ChainId, LocalResult, Network, NetworkConfig, Tx};
  use pactbox_value::PactValue;

  /// `expectedHash` of `Development0Payload.hs`.
  const CHAIN_0_PAYLOAD: &str = "GB8YsdVgd50IaJ_shYGN3pnzOohPi-gE3YaP2pvhw0w";
  /// `expectedHash` of `Development1to19Payload.hs`.
  const CHAINS_1_TO_19_PAYLOAD: &str = "tL8Um8Zql3uKtYX5yo9-YoW_cKGf_BFBONzVD5JDd5k";

  #[test]
  fn every_chains_genesis_payload_is_chainwebs() {
    let net = Network::new(NetworkConfig::development()).expect("genesis runs");
    assert_eq!(net.chains().len(), 20);
    for chain in net.chains() {
      let genesis = chain.block(0).expect("genesis block");
      let (payload, transactions, outputs) = if chain.id() == ChainId(0) {
        (
          CHAIN_0_PAYLOAD,
          "X8vhiFnzaWdDq-a8T4Kxk2lTen_MOKIFNNy9_1W8Nzc",
          "W_ICGYDlylN83Uot8lp8PhUJBsxsBzd8CJurdAo24AM",
        )
      } else {
        (
          CHAINS_1_TO_19_PAYLOAD,
          "-2tZD9rmNeWNd-P49jXX3Klb7GOrvFHwF0zjtyNScKo",
          "OCNjlIlat_rOLaVdZc5uXzPC8er6GZCee22FG1DXVQc",
        )
      };
      let id = chain.id();
      assert_eq!(genesis.payload.hash.to_string(), payload, "chain {id}");
      assert_eq!(
        genesis.payload.transactions_hash.to_string(),
        transactions,
        "chain {id}"
      );
      assert_eq!(genesis.payload.outputs_hash.to_string(), outputs, "chain {id}");
      assert_eq!(genesis.transactions.transactions.len(), 9, "chain {id}");
    }
  }

  /// Byte for byte: every command and every output of every chain's
  /// genesis block is the one chainweb-node recorded in its generated
  /// development payload modules (`pactbox-chainweb-genesis`).
  #[test]
  fn every_chains_genesis_block_is_chainwebs_recorded_payload() {
    let net = Network::new(NetworkConfig::development()).expect("genesis runs");
    let version = net.version().clone();
    for chain in net.chains() {
      let recorded = pactbox_chainweb_genesis::genesis_payload(&version, chain.id())
        .expect("a recorded payload")
        .expect("it hashes to its recorded hash");
      let genesis = chain.block(0).expect("genesis block");
      assert_eq!(genesis.transactions, recorded.transactions, "chain {}", chain.id());
      assert_eq!(genesis.outputs, recorded.outputs, "chain {}", chain.id());
      assert_eq!(genesis.payload, recorded.payload, "chain {}", chain.id());
    }
  }

  #[test]
  fn genesis_installs_chainwebs_module_hashes() {
    let mut net = Network::new(NetworkConfig::development()).expect("genesis runs");
    for (module, hash) in [
      ("fungible-v1", "NmdRtszCwacjHGyyE9N_flQMRRBhcHVFP4OjhiPej1E"),
      ("fungible-xchain-v1", "h89ic3ghz23Rjk0pHNKtFOwrvSs7mbmuqloVXOhl2GI"),
      ("fungible-v2", "YxE-KgC6JmKmCcgKTJmlEn_I58I4EXmhfrvzX7berYk"),
      ("coin", "3iIBQdJnst44Z2ZgXoHPkAauybJ0h85l_en_SGHNibE"),
      ("gas-payer-v1", "iIWAP1oen_kpXjFbnQM87AJRZIgtsfZcAwYrEy21RWQ"),
    ] {
      let tx = Tx::exec(format!("(at 'hash (describe-module \"{module}\"))"));
      for chain in [ChainId(0), ChainId(7)] {
        let command = net.command(chain, &tx).expect("chain exists");
        let r = match net.local(chain, &command, LocalOptions::default()) {
          Ok(LocalResult::Legacy(r)) => r,
          other => panic!("{module}: {other:?}"),
        };
        match &r.result {
          PactResult::Success(PactValue::String(h)) => assert_eq!(&**h, hash, "{module} on chain {chain}"),
          other => panic!("{module}: {other:?}"),
        }
      }
    }
  }

  #[test]
  fn genesis_funds_chainwebs_development_accounts() {
    let mut net = Network::new(NetworkConfig::development()).expect("genesis runs");
    let payer = ACCOUNTS[0];
    let balances = |net: &mut Network, chain: ChainId, accounts: &[&str]| -> Vec<String> {
      let code = accounts
        .iter()
        .map(|a| format!("(coin.get-balance \"{a}\")"))
        .collect::<Vec<_>>()
        .join(" ");
      let tx = Tx::exec(format!("[{code}]"))
        .sender(payer.name)
        .signer(payer.public_key, Vec::new());
      match &net.send(chain, &tx).expect("chain exists").result {
        PactResult::Success(PactValue::List(l)) => l.iter().map(PactValue::to_stable_json).collect(),
        other => panic!("{other:?}"),
      }
    };
    let on_every_chain = [
      "sender01",
      "sender09",
      "multi-00-01",
      "multi-02-03-04-any",
      "e7f7634e925541f368b827ad5c72421905100f6205285a78c19d7b4a38711805",
    ];
    let expected = ["110000000", "190000000", "101000000", "123400000", "150"];
    assert_eq!(balances(&mut net, ChainId(0), &on_every_chain), expected);
    assert_eq!(balances(&mut net, ChainId(5), &on_every_chain), expected);
    assert_eq!(
      balances(&mut net, ChainId(0), &["allocation00", "allocation02"]),
      ["100000", "100000"]
    );
    assert_eq!(
      balances(&mut net, ChainId(5), &["allocation00", "allocation-test01"]),
      ["0", "0"]
    );
    let tx = Tx::exec("(at 'guard (coin.details \"multi-02-03-04-any\"))")
      .sender(payer.name)
      .signer(payer.public_key, Vec::new());
    match &net.send(ChainId(0), &tx).expect("chain").result {
      PactResult::Success(PactValue::Guard(g)) => {
        let json = PactValue::Guard(g.clone()).to_stable_json();
        assert!(json.contains("keys-any"), "{json}");
      },
      other => panic!("{other:?}"),
    }
  }
}

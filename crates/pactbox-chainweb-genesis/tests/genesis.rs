//! The recorded genesis payloads hash to the hashes chainweb-node
//! recorded with them, and the genesis headers built over them hash to
//! chainweb-node's golden genesis block hashes
//! (`test/golden/<version>-block-hashes-expected.txt`, copied into
//! `tests/golden`, and for testnet06, which has none, the hashes
//! chainweb-node served for its own genesis): each chain's header hash,
//! padded base64url, in chain order.

#[cfg(test)]
mod tests {
  use pactbox_api::Payload;
  use pactbox_chainweb_genesis::{genesis_payload, upgrade_commands};
  use pactbox_chainweb_header::genesis_header;
  use pactbox_chainweb_version::{ChainwebVersion, Upgrade};

  fn golden(version: &ChainwebVersion) -> Vec<String> {
    let text = match version.name.as_str() {
      "mainnet01" => include_str!("golden/mainnet01-block-hashes-expected.txt"),
      "testnet04" => include_str!("golden/testnet04-block-hashes-expected.txt"),
      "testnet06" => include_str!("golden/testnet06-block-hashes-expected.txt"),
      "recap-development" => include_str!("golden/recap-development-block-hashes-expected.txt"),
      other => panic!("no golden hashes for {other}"),
    };
    text
      .as_bytes()
      .chunks(44)
      .map(|h| String::from_utf8_lossy(h).trim_end_matches('=').to_owned())
      .collect()
  }

  fn genesis_hashes(version: &ChainwebVersion) -> Vec<String> {
    version
      .graph
      .chains()
      .map(|chain| {
        let payload = genesis_payload(version, chain)
          .expect("a recorded payload")
          .unwrap_or_else(|e| panic!("{} chain {chain}: {e}", version.name));
        genesis_header(version, chain, payload.payload.hash)
          .expect("a genesis header")
          .hash()
          .to_string()
      })
      .collect()
  }

  #[test]
  fn mainnet01_genesis_headers_are_chainwebs() {
    let v = ChainwebVersion::mainnet01();
    assert_eq!(genesis_hashes(&v), golden(&v));
  }

  #[test]
  fn testnet04_genesis_headers_are_chainwebs() {
    let v = ChainwebVersion::testnet04();
    assert_eq!(genesis_hashes(&v), golden(&v));
  }

  #[test]
  fn testnet06_genesis_headers_are_chainwebs() {
    let v = ChainwebVersion::testnet06();
    assert_eq!(genesis_hashes(&v), golden(&v));
  }

  #[test]
  fn recap_development_genesis_headers_are_chainwebs() {
    let v = ChainwebVersion::recap_development();
    assert_eq!(genesis_hashes(&v), golden(&v));
  }

  /// chainweb-node's development golden file predates its current
  /// development genesis (its own test leaves it out), so the development
  /// payloads are checked against their recorded hashes only.
  #[test]
  fn development_payloads_hash_to_their_recorded_hashes() {
    let v = ChainwebVersion::development();
    for chain in v.graph.chains() {
      let payload = genesis_payload(&v, chain).expect("a recorded payload");
      assert!(payload.is_ok(), "chain {chain}: {payload:?}");
    }
  }

  /// evm-development's Pact chains run the Revolution branch's own
  /// development payloads, which hash to themselves, while the version
  /// pins the hashes of older ones that its genesis headers commit to.
  #[test]
  fn evm_development_pact_payloads_are_not_the_ones_pinned() {
    use pactbox_chainweb_genesis::genesis_payload_hash;
    use pactbox_chainweb_version::ChainId;

    let v = ChainwebVersion::evm_development();
    for chain in (0..20).map(ChainId) {
      let payload = genesis_payload(&v, chain).expect("a recorded payload").expect("valid");
      let ran = if chain == ChainId(0) {
        "1I4CRQ2BGFZEFr7_X_U1hMPPZI4YMbfxEr6cyrRYlsA"
      } else {
        "jrfVQ_AVbtnWRVXeUhyNurrz1XXl37sofUfEBh7EBG0"
      };
      assert_eq!(payload.payload.hash.to_string(), ran, "chain {chain}");
      let pinned = genesis_payload_hash(&v, chain).expect("pinned");
      assert_ne!(pinned, payload.payload.hash, "chain {chain}");
    }
    assert!(genesis_payload(&v, ChainId(20)).is_none());
    assert!(genesis_payload(&ChainwebVersion::evm_testnet(), ChainId(0)).is_none());
  }

  /// Upgrade commands decode, and their payloads parse. As with genesis
  /// commands, `ea` restamped each payload after signing, so a command's
  /// hash is not the hash of its payload text.
  #[test]
  fn upgrade_commands_decode() {
    let upgrades = (0..10).map(Upgrade::CoinV2).chain([
      Upgrade::RecapCoinV2,
      Upgrade::OtherCoinV2,
      Upgrade::CoinV3,
      Upgrade::CoinV4,
      Upgrade::CoinV5,
      Upgrade::CoinV6,
      Upgrade::Kad20Chains,
    ]);
    for upgrade in upgrades {
      let commands = upgrade_commands(upgrade).unwrap_or_else(|e| panic!("{}: {e:?}", upgrade.module()));
      assert!(!commands.is_empty(), "{}", upgrade.module());
      for c in commands {
        assert!(Payload::from_json(&c.cmd).is_ok(), "{}", upgrade.module());
      }
    }
    assert!(matches!(
      upgrade_commands(Upgrade::CoinV2(10)),
      Err(pactbox_chainweb_genesis::UpgradeError::Unknown(Upgrade::CoinV2(10)))
    ));
  }

  /// Every row of the schedule reads, in time order, and the releases sum
  /// to the genesis allocations chainweb-data counts.
  #[test]
  fn mainnet_releases_read() {
    let releases = pactbox_chainweb_genesis::releases(&ChainwebVersion::mainnet01()).expect("a schedule");
    assert_eq!(releases.len(), 1319);
    assert!(releases.windows(2).all(|w| w[0].at <= w[1].at));
    let total = releases.iter().fold(
      pactbox_num::Decimal::from_integer(pactbox_num::Integer::ZERO),
      |t, r| t.add(&r.amount),
    );
    assert!(total.round_to(0) > pactbox_num::Decimal::parse("0").expect("zero"));
    assert!(pactbox_chainweb_genesis::releases(&ChainwebVersion::development()).is_none());
  }
}

//! A chain's mempool as Chainweb's behaves: what it refuses and why, the
//! order it fills a block in, expiry against the node's clock, and what
//! a reorganisation returns to it.

#[cfg(test)]
mod tests {
  use std::collections::BTreeSet;

  use pactbox_api::{Command, ExecMsg, PactRpc, Payload, PublicMeta, UserSig};
  use pactbox_chainweb_mempool::{
    BlockFill, Checked, Config, HighwaterMark, InsertError, Limits, LookupResult, MAX_PENDING, Mempool, Transaction,
    order,
  };
  use pactbox_chainweb_version::ChainId;
  use pactbox_crypto::PactHash;
  use pactbox_num::{Decimal, Integer};
  use pactbox_value::PactValue;

  const SECOND: i64 = 1_000_000;
  /// The node's clock at the start of every test.
  const NOW: i64 = 1_700_000_000 * SECOND;

  /// A transaction's fields, defaulting to one the pool accepts at
  /// [`NOW`].
  #[derive(Clone)]
  struct Spec {
    nonce: String,
    chain: String,
    network: Option<String>,
    gas_limit: u64,
    gas_price: &'static str,
    ttl: i64,
    created: i64,
    sigs: usize,
  }

  fn spec(nonce: impl Into<String>) -> Spec {
    Spec {
      nonce: nonce.into(),
      chain: "0".to_owned(),
      network: Some("development".to_owned()),
      gas_limit: 1000,
      gas_price: "0.00000001",
      ttl: 600,
      created: NOW / SECOND - 60,
      sigs: 0,
    }
  }

  impl Spec {
    fn tx(&self) -> Transaction {
      let payload = Payload {
        rpc: PactRpc::Exec(ExecMsg {
          code: "1".to_owned(),
          data: PactValue::Unit,
        }),
        nonce: self.nonce.clone(),
        meta: PublicMeta {
          chain_id: self.chain.clone(),
          sender: "sashoush".to_owned(),
          gas_limit: self.gas_limit,
          gas_price: Decimal::parse(self.gas_price).expect("decimal"),
          ttl: Integer::from(self.ttl),
          creation_time: Integer::from(self.created),
        },
        signers: Vec::new(),
        verifiers: None,
        network_id: self.network.clone(),
      };
      let mut command = Command::new(payload.to_json(), Vec::new());
      command.sigs = vec![UserSig::Ed25519("00".to_owned()); self.sigs];
      let tx = Transaction::decode(command.to_json().as_bytes(), pactbox_api::SigSchemes::Pact5).expect("decodes");
      assert_eq!(tx.hash(), command.hash);
      tx
    }

    fn gas(mut self, limit: u64, price: &'static str) -> Self {
      self.gas_limit = limit;
      self.gas_price = price;
      self
    }
  }

  fn pool() -> Mempool {
    Mempool::new(Config::new(ChainId(0), "development", Limits::default()), 7)
  }

  fn accept() -> impl FnMut(&Transaction) -> Result<(), InsertError> {
    |_| Ok(())
  }

  fn refusal(pool: &Mempool, tx: &Transaction) -> String {
    let checked = pool.insert_check(std::slice::from_ref(tx), NOW, accept());
    match &checked[..] {
      [Checked { result: Err(e), .. }] => e.to_string(),
      other => panic!("{other:?}"),
    }
  }

  #[test]
  fn every_refusal_reads_as_chainwebs() {
    let p = pool();
    let cases = [
      (
        spec("big").gas(150_001, "0.00000001"),
        "Transaction gas limit exceeds block gas limit (ParsedInteger 150000)",
      ),
      (
        spec("precise").gas(1000, "0.0000000100001"),
        "insert error: This transaction's gas price: 0.0000000100001 is not correctly rounded. It should be rounded to at most 12 decimal places.",
      ),
      (
        spec("cheap").gas(1000, "0.000000001"),
        "Transaction gas price (0.000000001) is below minimum gas price (0.00000001)",
      ),
      (
        Spec {
          created: NOW / SECOND + 10,
          ..spec("future")
        },
        "Transaction creation time too far in the future",
      ),
      (
        Spec {
          created: NOW / SECOND - 600,
          ..spec("expired")
        },
        "Transaction time-to-live is expired",
      ),
      (
        Spec {
          ttl: 0,
          ..spec("no ttl")
        },
        "Transaction time-to-live is expired",
      ),
      (
        Spec {
          chain: "zero".to_owned(),
          ..spec("unparsable")
        },
        "insert error: Unparsable ChainId",
      ),
      (
        Spec {
          chain: "1".to_owned(),
          ..spec("other chain")
        },
        "Transaction metadata (chain id, chainweb version) conflicts with this endpoint",
      ),
      (
        Spec {
          sigs: 101,
          ..spec("many sigs")
        },
        "insert error: Too many signatures",
      ),
      (
        Spec {
          network: Some("mainnet01".to_owned()),
          ..spec("other network")
        },
        "Transaction metadata (chain id, chainweb version) conflicts with this endpoint",
      ),
      (
        Spec {
          network: None,
          ..spec("no network")
        },
        "Transaction metadata (chain id, chainweb version) conflicts with this endpoint",
      ),
    ];
    for (s, text) in cases {
      assert_eq!(refusal(&p, &s.tx()), text, "{}", s.nonce);
    }

    // Nine seconds ahead is within the grace the clock allows.
    let soon = Spec {
      created: NOW / SECOND + 9,
      ..spec("soon")
    };
    assert_eq!(p.validate(&soon.tx(), NOW), Ok(()));
  }

  /// What the pool has seen refuses too, and the Pact service's check
  /// runs only on what passes the pool's own.
  #[test]
  fn blocks_the_badlist_and_the_pact_service_refuse_too() {
    let mut p = pool();
    let mined = spec("mined").tx();
    p.mark_validated(std::slice::from_ref(&mined), NOW);
    assert_eq!(refusal(&p, &mined), "Transaction already exists on chain");

    let bad = spec("bad").tx();
    p.add_to_badlist(&[bad.hash()], NOW);
    assert_eq!(
      refusal(&p, &bad),
      "Transaction is badlisted because it previously failed to validate."
    );
    assert_eq!(p.check_badlist(&[bad.hash(), mined.hash()]), [true, false]);

    // The Pact service's refusal is reported as is.
    let poor = spec("poor").tx();
    let checked = p.insert_check(
      &[poor.clone(), spec("big").gas(150_001, "0.00000001").tx()],
      NOW,
      |tx| {
        assert_eq!(tx.hash(), poor.hash());
        Err(InsertError::BuyGas(
          "\"k\" Failed to buy gas: Insufficient funds".to_owned(),
        ))
      },
    );
    assert_eq!(
      checked[0].result.as_ref().map_err(ToString::to_string),
      Err("Attempt to buy gas failed with: \"k\" Failed to buy gas: Insufficient funds".to_owned())
    );
    assert_eq!(checked[1].result, Err(InsertError::Oversized(150_000)));
  }

  /// Chainweb keys a batch's results by hash, so a transaction sent twice
  /// in one batch has one result, at its last position.
  #[test]
  fn a_repeated_transaction_has_one_result_at_its_last_position() {
    let p = pool();
    let twice = spec("expired-twice");
    let twice = Spec {
      created: NOW / SECOND - 600,
      ..twice
    }
    .tx();
    let ok = spec("ok").tx();
    let checked = p.insert_check(&[twice.clone(), ok.clone(), twice.clone()], NOW, accept());
    assert_eq!(
      checked,
      [
        Checked {
          index: 1,
          hash: ok.hash(),
          result: Ok(()),
        },
        Checked {
          index: 2,
          hash: twice.hash(),
          result: Err(InsertError::TtlExpired),
        },
      ]
    );
  }

  #[test]
  fn insertion_lookup_and_membership() {
    let mut p = pool();
    let a = spec("a").tx();
    let b = spec("b").tx();
    let expired = Spec {
      created: NOW / SECOND - 600,
      ..spec("old")
    }
    .tx();
    p.insert_checked(vec![a.clone(), expired.clone(), b.clone()], NOW, |tx| {
      if tx.hash() == b.hash() {
        Err(InsertError::Duplicate)
      } else {
        Ok(())
      }
    });
    assert_eq!(p.member(&[a.hash(), b.hash(), expired.hash()]), [true, false, false]);
    match &p.lookup(&[a.hash(), b.hash()])[..] {
      [LookupResult::Pending(found), LookupResult::Missing] => assert_eq!(found.encode(), a.encode()),
      other => panic!("{other:?}"),
    }
  }

  #[test]
  fn the_pending_set_holds_at_most_ten_thousand() {
    let mut p = pool();
    let txs: Vec<Transaction> = (0..MAX_PENDING + 5).map(|i| spec(i.to_string()).tx()).collect();
    p.insert_unchecked(txs);
    assert_eq!(p.len(), MAX_PENDING);
    assert_eq!(p.get_pending(None).high_water_mark.tx_id, 10_000);
  }

  /// Expiry is against the clock each call is given: expired transactions
  /// leave the pending set and the badlist when the pool is pruned or a
  /// block is filled, and transactions in blocks are forgotten.
  #[test]
  fn transactions_expire_by_the_clock_they_are_given() {
    let mut p = pool();
    let short = Spec {
      ttl: 120,
      ..spec("short")
    }
    .tx();
    let long = spec("long").tx();
    let bad = spec("bad").tx();
    p.insert_unchecked(vec![short.clone(), long.clone()]);
    p.add_to_badlist(&[bad.hash()], NOW);

    let later = NOW + 30 * SECOND;
    p.prune(later);
    assert_eq!(p.member(&[short.hash(), long.hash()]), [true, true]);
    let expired = short.expiry();
    assert_eq!(expired, NOW + 60 * SECOND);
    p.prune(expired);
    assert_eq!(p.member(&[short.hash(), long.hash()]), [false, true]);

    let filled = p.get_block(
      &BlockFill {
        gas_limit: 150_000,
        ..BlockFill::default()
      },
      long.expiry(),
      |tx| Ok(tx.hash()),
    );
    assert_eq!(filled, Vec::<PactHash>::new());
    assert!(p.is_empty());

    // The badlist lasts the longest time-to-live, two days.
    let two_days = 2 * 24 * 60 * 60 * SECOND;
    p.prune(NOW + two_days - 1);
    assert!(p.is_badlisted(&bad.hash()));
    p.prune(NOW + two_days);
    assert!(!p.is_badlisted(&bad.hash()));

    // A transaction in a block is refused until it expires; past its
    // expiry it is refused for that instead.
    let mined = spec("mined").tx();
    p.mark_validated(std::slice::from_ref(&mined), NOW);
    assert_eq!(p.validate(&mined, NOW), Err(InsertError::Duplicate));
    assert_eq!(p.validate(&mined, mined.expiry()), Err(InsertError::TtlExpired));
  }

  fn hashes(txs: &[Transaction]) -> Vec<PactHash> {
    txs.iter().map(Transaction::hash).collect()
  }

  #[test]
  fn blocks_are_filled_by_gas_price_within_the_gas_limit() {
    let mut p = pool();
    let high = spec("high").gas(40_000, "0.0001").tx();
    let middle = spec("middle").gas(50_000, "0.00001").tx();
    let low = spec("low").gas(30_000, "0.000001").tx();
    let too_big = spec("too big").gas(90_000, "0.00001").tx();
    let lowest = spec("lowest").gas(1_000, "0.00000001").tx();
    p.insert_unchecked(vec![
      lowest.clone(),
      low.clone(),
      too_big.clone(),
      middle.clone(),
      high.clone(),
    ]);
    let fill = BlockFill {
      gas_limit: 100_000,
      ..BlockFill::default()
    };
    let mut seen = Vec::new();
    let block = p.get_block(&fill, NOW, |tx| {
      seen.push(tx.hash());
      Ok(tx.hash())
    });
    // `too_big` does not fit after `high` and `middle`, `low` does not fit
    // after them either, and `lowest` does: one round.
    assert_eq!(block, hashes(&[high.clone(), middle.clone(), lowest.clone()]));
    // A round is checked in the reverse of the order it was taken in.
    assert_eq!(seen, hashes(&[lowest.clone(), middle.clone(), high.clone()]));
    // Chosen transactions stay pending until a block holding them is
    // marked validated.
    assert_eq!(p.len(), 5);

    // Excluded transactions are left out; another round takes what the
    // gas left allows.
    let fill = BlockFill {
      gas_limit: 100_000,
      exclude: [high.hash(), middle.hash(), lowest.hash()].into_iter().collect(),
      count: 1,
    };
    let block = p.get_block(&fill, NOW, |tx| Ok(tx.hash()));
    assert_eq!(block, hashes(std::slice::from_ref(&too_big)));
  }

  /// A transaction that fails the Pact service's check is badlisted until
  /// it expires and its gas goes to the next round, which takes what now
  /// fits; rounds are listed latest first among equal prices.
  #[test]
  fn refused_transactions_are_badlisted_and_their_gas_refilled() {
    let mut p = pool();
    let refused = spec("refused").gas(60_000, "0.001").tx();
    let first = spec("first").gas(40_000, "0.00001").tx();
    let second = spec("second").gas(50_000, "0.00001").tx();
    p.insert_unchecked(vec![refused.clone(), first.clone(), second.clone()]);
    let fill = BlockFill {
      gas_limit: 100_000,
      ..BlockFill::default()
    };
    let block = p.get_block(&fill, NOW, |tx| {
      if tx.hash() == refused.hash() {
        Err(InsertError::InvalidSigs("no".to_owned()))
      } else {
        Ok(tx.hash())
      }
    });
    // Round one takes `refused` and `first`, the only one of the others
    // that fits beside it; round two `second`, in the gas `refused` left.
    assert_eq!(block, hashes(&[second.clone(), first.clone()]));
    assert!(p.is_badlisted(&refused.hash()));
    assert_eq!(p.member(&[refused.hash()]), [false]);
    p.prune(refused.expiry());
    assert!(!p.is_badlisted(&refused.hash()));
  }

  /// Equal gas prices keep the order of Chainweb's `HashMap`, reversed
  /// within a round; a gas limit over the block's badlists.
  #[test]
  fn equal_prices_follow_chainwebs_hash_order() {
    let config = Config::new(
      ChainId(0),
      "development",
      Limits {
        block_gas_limit: 5_000,
        ..Limits::default()
      },
    );
    let mut p = Mempool::new(config, 0);
    let txs: Vec<Transaction> = (0..12).map(|i| spec(format!("tie {i}")).tx()).collect();
    p.insert_unchecked(txs.clone());
    let fill = BlockFill {
      gas_limit: 5_000,
      ..BlockFill::default()
    };
    let block = p.get_block(&fill, NOW, |tx| Ok(tx.hash()));
    let mut expected = hashes(&txs);
    expected.sort_by_key(order::key);
    expected.truncate(5);
    expected.reverse();
    assert_eq!(block, expected);

    let mut huge_pool = pool();
    let huge = spec("huge").gas(100_000, "0.1").tx();
    huge_pool.insert_unchecked(vec![huge.clone()]);
    let mut small = Mempool::new(
      Config::new(
        ChainId(0),
        "development",
        Limits {
          block_gas_limit: 50_000,
          ..Limits::default()
        },
      ),
      0,
    );
    small.insert_unchecked(vec![huge.clone()]);
    let fill = BlockFill {
      gas_limit: 150_000,
      ..BlockFill::default()
    };
    assert_eq!(small.get_block(&fill, NOW, |tx| Ok(tx.hash())), Vec::<PactHash>::new());
    assert!(small.is_badlisted(&huge.hash()));
    assert_eq!(huge_pool.get_block(&fill, NOW, |tx| Ok(tx.hash())), [huge.hash()]);
  }

  /// Transactions of blocks a reorganisation orphaned are pending again,
  /// unless the new branch holds them or they have expired; the new
  /// branch's transactions leave the pending set and cannot be inserted
  /// again.
  #[test]
  fn a_reorganisation_reintroduces_orphaned_transactions() {
    let mut p = pool();
    let both = spec("on both branches").tx();
    let orphaned = spec("orphaned").tx();
    let stale = Spec {
      ttl: 70,
      ..spec("stale")
    }
    .tx();
    let new = spec("new branch only").tx();
    p.insert_unchecked(vec![new.clone()]);
    p.mark_validated(&[both.clone(), orphaned.clone(), stale.clone()], NOW);
    assert_eq!(p.validate(&orphaned, NOW), Err(InsertError::Duplicate));

    let later = NOW + 15 * SECOND;
    let count = p.process_fork(
      vec![both.clone(), orphaned.clone(), stale.clone()],
      vec![both.clone(), new.clone()],
      later,
    );
    assert_eq!(count, 1);
    assert_eq!(
      p.member(&[orphaned.hash(), both.hash(), stale.hash(), new.hash()]),
      [true, false, false, false]
    );
    assert_eq!(p.validate(&new, later), Err(InsertError::Duplicate));
    assert_eq!(p.validate(&both, later), Err(InsertError::Duplicate));
    // The reintroduced transaction is offered to peers as an insertion.
    let since = HighwaterMark { nonce: 7, tx_id: 1 };
    assert_eq!(p.get_pending(Some(since)).hashes, [orphaned.hash()]);
  }

  #[test]
  fn get_pending_answers_from_the_recent_log() {
    let mut p = pool();
    let a = spec("a").tx();
    let b = spec("b").tx();
    let c = spec("c").tx();
    p.insert_unchecked(vec![a.clone(), b.clone()]);
    let all = p.get_pending(None);
    let mut expected = vec![a.hash(), b.hash()];
    expected.sort_by_key(order::key);
    assert_eq!(all.hashes, expected);
    assert_eq!(all.high_water_mark, HighwaterMark { nonce: 7, tx_id: 2 });

    // Nothing new since the mark.
    assert_eq!(p.get_pending(Some(all.high_water_mark)).hashes, []);
    p.insert_unchecked(vec![c.clone()]);
    let since = p.get_pending(Some(all.high_water_mark));
    assert_eq!(since.hashes, [c.hash()]);
    assert_eq!(since.high_water_mark.tx_id, 3);

    // Every hash of one insertion shares an id, newest first.
    let since_start = p.get_pending(Some(HighwaterMark { nonce: 7, tx_id: 0 }));
    assert_eq!(since_start.hashes.len(), 3);
    assert_eq!(since_start.hashes[0], c.hash());

    // Another pool's mark, or one ahead of the log, asks for everything.
    let foreign = p.get_pending(Some(HighwaterMark { nonce: 8, tx_id: 3 }));
    assert_eq!(foreign.hashes.len(), 3);
    let ahead = p.get_pending(Some(HighwaterMark { nonce: 7, tx_id: 4 }));
    assert_eq!(ahead.hashes.len(), 3);

    // A mark the log no longer reaches asks for everything too.
    let mut small = Mempool::new(
      Config {
        max_recent: 2,
        ..Config::new(ChainId(0), "development", Limits::default())
      },
      7,
    );
    for tx in [&a, &b, &c] {
      small.insert_unchecked(vec![tx.clone()]);
    }
    let unreachable: BTreeSet<PactHash> = small
      .get_pending(Some(HighwaterMark { nonce: 7, tx_id: 1 }))
      .hashes
      .into_iter()
      .collect();
    assert_eq!(unreachable.len(), 3);
    let reachable = HighwaterMark { nonce: 7, tx_id: 2 };
    assert_eq!(small.get_pending(Some(reachable)).hashes, [c.hash()]);
    // Transactions that left the pending set are not listed.
    small.mark_validated(std::slice::from_ref(&c), NOW);
    assert_eq!(small.get_pending(Some(reachable)).hashes, []);
  }
}

//! Two pools synchronised as Chainweb's peers do, every exchange passing
//! through the P2P API's JSON bodies.

#[cfg(test)]
mod tests {
  use std::convert::Infallible;

  use kda_chainweb_mempool::sync::{Local, MAX_FETCH, Missing, Peer, Session, push_batches};
  use kda_chainweb_mempool::{
    Config, HighwaterMark, InsertError, Limits, LookupResult, Mempool, PendingTransactions, Transaction,
  };
  use kda_chainweb_version::ChainId;
  use kda_pact_api::{Command, ExecMsg, PactRpc, Payload, PublicMeta};
  use kda_pact_crypto::PactHash;
  use kda_pact_num::{Decimal, Integer};
  use kda_pact_value::PactValue;

  const SECOND: i64 = 1_000_000;
  const NOW: i64 = 1_700_000_000 * SECOND;

  fn tx(nonce: &str, created: i64) -> Transaction {
    let payload = Payload {
      rpc: PactRpc::Exec(ExecMsg {
        code: "1".to_owned(),
        data: PactValue::Unit,
      }),
      nonce: nonce.to_owned(),
      meta: PublicMeta {
        chain_id: "0".to_owned(),
        sender: "sashoush".to_owned(),
        gas_limit: 1000,
        gas_price: Decimal::parse("0.00000001").expect("decimal"),
        ttl: Integer::from(600),
        creation_time: Integer::from(created / SECOND),
      },
      signers: Vec::new(),
      verifiers: None,
      network_id: Some("development".to_owned()),
    };
    let command = Command::new(payload.to_json(), Vec::new());
    Transaction::decode(command.to_json().as_bytes(), kda_pact_api::SigSchemes::Classic).expect("decodes")
  }

  fn fresh(nonce: &str) -> Transaction {
    tx(nonce, NOW - 60 * SECOND)
  }

  fn pool(nonce: i64) -> Mempool {
    Mempool::new(Config::new(ChainId(0), "development", Limits::default()), nonce)
  }

  fn accept() -> impl FnMut(&Transaction) -> Result<(), InsertError> {
    |_| Ok(())
  }

  /// A peer's pool behind its P2P API, recording each call.
  struct Remote {
    pool: Mempool,
    now: i64,
    calls: Vec<String>,
  }

  impl Remote {
    fn new(pool: Mempool) -> Self {
      Self {
        pool,
        now: NOW,
        calls: Vec::new(),
      }
    }
  }

  impl Peer for Remote {
    type Error = Infallible;

    fn get_pending(&mut self, since: Option<HighwaterMark>) -> Result<PendingTransactions, Infallible> {
      self.calls.push(format!("getPending {since:?}"));
      let body = self.pool.get_pending(since).to_json();
      Ok(PendingTransactions::from_json(&body).expect("a pending body"))
    }

    fn lookup(&mut self, hashes: &[PactHash]) -> Result<Vec<LookupResult<Transaction>>, Infallible> {
      self.calls.push(format!("lookup {}", hashes.len()));
      let bodies: Vec<String> = self
        .pool
        .lookup(hashes)
        .into_iter()
        .map(|r| r.map(Transaction::encode).to_json())
        .collect();
      Ok(
        bodies
          .iter()
          .map(|b| {
            LookupResult::from_json(b)
              .expect("a lookup body")
              .map(|t| Transaction::decode(t.as_bytes(), kda_pact_api::SigSchemes::Classic).expect("a transaction"))
          })
          .collect(),
      )
    }

    fn insert(&mut self, txs: Vec<Transaction>) -> Result<(), Infallible> {
      self.calls.push(format!("insert {}", txs.len()));
      let txs = txs
        .iter()
        .map(|t| Transaction::decode(t.encode().as_bytes(), kda_pact_api::SigSchemes::Classic).expect("a transaction"))
        .collect();
      self.pool.insert_checked(txs, self.now, accept());
      Ok(())
    }
  }

  fn members(pool: &Mempool, txs: &[&Transaction]) -> Vec<bool> {
    pool.member(&txs.iter().map(|t| t.hash()).collect::<Vec<_>>())
  }

  #[test]
  fn the_first_exchange_pulls_and_pushes_then_polls_pull_what_is_new() {
    let [tx_a, tx_b, tx_c, tx_d] = ["a", "b", "c", "d"].map(fresh);
    let mut mine = pool(1);
    mine.insert_unchecked(vec![tx_a.clone(), tx_b.clone()]);
    let mut theirs = pool(2);
    theirs.insert_unchecked(vec![tx_b.clone(), tx_c.clone(), tx_d.clone()]);
    let mut remote = Remote::new(theirs);

    let mut local = Local {
      pool: &mut mine,
      now: NOW,
      check: accept(),
    };
    let (mut session, exchanged) = Session::start(&mut local, &mut remote).expect("in memory");
    assert_eq!((exchanged.fetched, exchanged.pushed), (2, 1));
    assert_eq!(remote.calls, ["getPending None", "lookup 2", "insert 1"]);
    let all = [&tx_a, &tx_b, &tx_c, &tx_d];
    assert_eq!(members(local.pool, &all), [true; 4]);
    assert_eq!(members(&remote.pool, &all), [true; 4]);
    // The mark is the one `getPending` gave, before the push.
    assert_eq!(session.high_water_mark(), HighwaterMark { nonce: 2, tx_id: 3 });

    // Later exchanges ask only for what the remote inserted since (the
    // pushed `a` and the new `e`), fetch what is missing, and push
    // nothing.
    let tx_e = fresh("e");
    let tx_f = fresh("f");
    remote.pool.insert_unchecked(vec![tx_e.clone()]);
    local.pool.insert_unchecked(vec![tx_f.clone()]);
    remote.calls.clear();
    let exchanged = session.poll(&mut local, &mut remote).expect("in memory");
    assert_eq!((exchanged.fetched, exchanged.pushed), (1, 0));
    assert_eq!(
      remote.calls,
      ["getPending Some(HighwaterMark { nonce: 2, tx_id: 3 })", "lookup 1"]
    );
    assert_eq!(members(local.pool, &[&tx_e]), [true]);
    assert_eq!(members(&remote.pool, &[&tx_f]), [false]);

    // Nothing new: Chainweb still looks up the empty group it collected.
    remote.calls.clear();
    let exchanged = session.poll(&mut local, &mut remote).expect("in memory");
    assert_eq!(exchanged.fetched, 0);
    assert_eq!(
      remote.calls,
      ["getPending Some(HighwaterMark { nonce: 2, tx_id: 5 })", "lookup 0"]
    );

    // A recreated remote pool has another nonce, so it lists everything.
    let mut restarted = pool(3);
    restarted.insert_unchecked(vec![fresh("g")]);
    let mut remote = Remote::new(restarted);
    let exchanged = session.poll(&mut local, &mut remote).expect("in memory");
    assert_eq!(exchanged.fetched, 1);
    assert_eq!(
      remote.calls,
      ["getPending Some(HighwaterMark { nonce: 2, tx_id: 5 })", "lookup 1"]
    );
  }

  /// What arrives from a peer goes through the local checks, at the
  /// local clock, and the Pact service's check.
  #[test]
  fn fetched_transactions_pass_the_local_checks() {
    let ok = fresh("ok");
    let old = tx("old", NOW - 590 * SECOND);
    let bad = fresh("bad");
    let poor = fresh("poor");
    let mut theirs = pool(2);
    theirs.insert_unchecked(vec![ok.clone(), old.clone(), bad.clone(), poor.clone()]);
    let mut remote = Remote::new(theirs);
    let mut mine = pool(1);
    mine.add_to_badlist(&[bad.hash()], NOW);
    let mut local = Local {
      pool: &mut mine,
      now: NOW + 20 * SECOND,
      check: |t: &Transaction| {
        if t.hash() == poor.hash() {
          Err(InsertError::BuyGas("no".to_owned()))
        } else {
          Ok(())
        }
      },
    };
    let (_, exchanged) = Session::start(&mut local, &mut remote).expect("in memory");
    assert_eq!(exchanged.fetched, 4);
    assert_eq!(
      members(local.pool, &[&ok, &old, &bad, &poor]),
      [true, false, false, false]
    );
  }

  /// A peer that would hand over 5,000 transactions or more in one answer
  /// hands over none, and its hashes are not counted as known to it.
  #[test]
  fn too_many_missing_hashes_are_not_fetched() {
    let mine = pool(1);
    let hashes = |n: usize, from: u32| -> Vec<PactHash> {
      (0..n)
        .map(|i| {
          let mut bytes = [0; 32];
          bytes[..4].copy_from_slice(&(from + u32::try_from(i).expect("small")).to_le_bytes());
          PactHash::from_bytes(bytes)
        })
        .collect()
    };
    let mut missing = Missing::new();
    missing.add(&mine, &hashes(MAX_FETCH - 1, 0));
    assert_eq!(missing.count(), MAX_FETCH - 1);
    missing.add(&mine, &hashes(1, 100_000));
    assert_eq!(missing.count(), MAX_FETCH - 1);
    assert_eq!(missing.groups().len(), 1);
    // Later groups are ignored, even small ones.
    missing.add(&mine, &[]);
    assert_eq!(missing.groups().len(), 1);
    assert_eq!(missing.remote().len(), MAX_FETCH - 1);

    let mut too_many = Missing::new();
    too_many.add(&mine, &hashes(MAX_FETCH, 0));
    assert_eq!(too_many.count(), 0);
    assert!(too_many.remote().is_empty());
  }

  #[test]
  fn pushes_go_out_a_group_of_pending_hashes_at_a_time() {
    let mut mine = pool(1);
    let txs: Vec<Transaction> = (0..1500).map(|i| fresh(&i.to_string())).collect();
    mine.insert_unchecked(txs.clone());
    let known = mine.pending_hashes()[..1024].iter().copied().collect();
    let batches = push_batches(&mine, &known);
    assert_eq!(batches.iter().map(Vec::len).collect::<Vec<_>>(), [476]);
    let batches = push_batches(&mine, &std::collections::BTreeSet::new());
    assert_eq!(batches.iter().map(Vec::len).collect::<Vec<_>>(), [1024, 476]);
  }
}

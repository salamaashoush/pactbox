//! The queries over an index of the recorded development network: blocks,
//! transactions, events with `parametersFilter`, transfers with the
//! cross-chain pair, accounts and modules, and paging through each.

use pactbox_chainweb_indexer::query::{self, EventFilter, TransferFilter, TxFilter};
use pactbox_chainweb_indexer::{Key, Reader, Window};
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::PactHash;

use crate::support::indexed_development;

const SENDER00_KEY: &str = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca";

fn reader(name: &str) -> Reader {
  Reader::open(&indexed_development(name)).expect("a reader")
}

#[test]
fn blocks() {
  let r = reader("q-blocks");
  r.read(|c| {
    let chains = query::chains(c)?;
    assert_eq!(chains.len(), 20);
    let last = query::last_height(c)?.expect("a height");
    assert_eq!(last, chains.iter().filter_map(|s| s.head).max().expect("a head"));
    assert_eq!(query::lowest_height(c)?, Some(0));
    let b = query::block_at(c, ChainId(0), 7)?.expect("chain 0 at 7");
    assert_eq!(b.header.height(), 7);
    let again = query::block(c, &b.hash)?.expect("by hash");
    assert_eq!(again.id, b.id);
    assert_eq!(b.transactions, 1);
    let parent = query::block(c, &b.header.parent())?.expect("its parent");
    assert_eq!(parent.header.height(), 6);
    // Heights 5 and 6 of chains 0 and 1, paged two at a time.
    let chains01 = [ChainId(0), ChainId(1)];
    let first = query::blocks_between(c, Some(&chains01), 5, Some(6), &Window::first(2))?;
    let keys: Vec<Key> = first.rows.iter().map(|(k, _)| *k).collect();
    assert_eq!(keys, [Key(6, 1), Key(6, 0)]);
    assert!(first.has_next && !first.has_previous);
    let next = query::blocks_between(
      c,
      Some(&chains01),
      5,
      Some(6),
      &Window {
        first: Some(2),
        after: Some(Key(6, 0)),
        ..Window::default()
      },
    )?;
    let keys: Vec<Key> = next.rows.iter().map(|(k, _)| *k).collect();
    assert_eq!(keys, [Key(5, 1), Key(5, 0)]);
    assert!(!next.has_next && next.has_previous);
    assert_eq!(query::count_blocks_between(c, Some(&chains01), 5, Some(6))?, 4);
    let back = query::blocks_between(
      c,
      Some(&chains01),
      5,
      Some(6),
      &Window {
        last: Some(1),
        before: Some(Key(5, 1)),
        ..Window::default()
      },
    )?;
    assert_eq!(back.rows.iter().map(|(k, _)| *k).collect::<Vec<_>>(), [Key(6, 0)]);
    assert!(back.has_next && back.has_previous);
    // Every chain reaches 25, so the three highest complete heights are 23 to 25.
    let all: Vec<ChainId> = (0..20).map(ChainId).collect();
    let done = query::completed_heights(c, &all, true, 3, &Window::first(100))?;
    assert_eq!(done.rows.len(), 60);
    assert!(done.rows.iter().all(|(k, _)| (23..=25).contains(&k.0)));
    let any = query::completed_heights(c, &all, false, 1, &Window::first(100))?;
    assert_eq!(any.rows[0].0.0, i64::try_from(last).expect("a height"));
    let (deep, total) = query::blocks_from_depth(c, Some(&[ChainId(0)]), 20, &Window::first(100))?;
    let head0 = chains[0].head.expect("a head");
    assert_eq!(total, head0 - 20 + 1);
    assert!(deep.rows.iter().all(|(_, b)| b.header.height() + 20 <= head0));
    Ok(())
  })
  .expect("read");
}

#[test]
fn transactions() {
  let r = reader("q-txs");
  r.read(|c| {
    let all = query::count_transactions(c, &TxFilter::default())?;
    let by_sender = TxFilter {
      sender: Some("sender00".to_owned()),
      chain: Some(ChainId(0)),
      min_height: Some(1),
      ..TxFilter::default()
    };
    let sent = query::transactions(c, &by_sender, &Window::first(100))?;
    // e1 to i1 and x1.
    assert_eq!(sent.rows.len(), 9);
    assert!(u64::try_from(sent.rows.len()).expect("a count") < all);
    // Newest first, and each key below the one before.
    assert!(sent.rows.windows(2).all(|w| w[0].0 > w[1].0));
    let signed = TxFilter {
      signer: Some(SENDER00_KEY.to_owned()),
      chain: Some(ChainId(0)),
      min_height: Some(1),
      ..TxFilter::default()
    };
    assert_eq!(
      query::count_transactions(c, &signed)?,
      query::count_transactions(c, &by_sender)?
    );
    let coded = TxFilter {
      code: Some("transfer-crosschain".to_owned()),
      min_height: Some(1),
      ..TxFilter::default()
    };
    let x = query::transactions(c, &coded, &Window::first(10))?;
    assert_eq!(x.rows.len(), 1);
    let (_, xchain) = &x.rows[0];
    assert_eq!((xchain.chain, xchain.height), (ChainId(0), 14));
    let pact_id = xchain.pact_id.clone().expect("a defpact");
    let key = PactHash::parse(&pact_id).expect("a request key");
    assert_eq!(xchain.request_key, key.as_bytes().to_vec());
    let by_key = TxFilter {
      request_key: Some(xchain.request_key.clone()),
      ..TxFilter::default()
    };
    assert_eq!(query::count_transactions(c, &by_key)?, 1);
    // Its continuation on chain 1: a failed attempt without a proof, then
    // the redemption.
    let mut redeemed = 0;
    for (_, t) in query::transactions(
      c,
      &TxFilter {
        chain: Some(ChainId(1)),
        ..TxFilter::default()
      },
      &Window::first(100),
    )?
    .rows
    {
      if t.pact_id.as_deref() == Some(pact_id.as_str()) {
        redeemed += 1;
        assert_eq!(t.step, Some(1));
      }
    }
    assert_eq!(redeemed, 2);
    let deep = TxFilter {
      chain: Some(ChainId(0)),
      min_depth: Some(1000),
      ..TxFilter::default()
    };
    assert_eq!(query::count_transactions(c, &deep)?, 0);
    let coin = TxFilter {
      module: Some("free.ev-test".to_owned()),
      ..TxFilter::default()
    };
    assert!(query::count_transactions(c, &coin)? >= 3);
    Ok(())
  })
  .expect("read");
}

#[test]
fn events_and_their_parameters() {
  let r = reader("q-events");
  r.read(|c| {
    let notes = EventFilter {
      qualified: Some("free.ev-test.NOTE".to_owned()),
      ..EventFilter::default()
    };
    let page = query::events(c, &notes, &Window::first(10))?;
    // e3, and h1 and i1 with their decimal of 19 places and 2^256.
    assert_eq!(page.rows.len(), 3);
    let (_, note) = &page.rows[0];
    assert_eq!((note.module.as_str(), note.name.as_str()), ("free.ev-test", "NOTE"));
    assert!(note.request_key.is_some());
    let transfers = |filter: &str| EventFilter {
      qualified: Some("coin.TRANSFER".to_owned()),
      chain: Some(ChainId(0)),
      min_height: Some(1),
      params: Some(filter.to_owned()),
      ..EventFilter::default()
    };
    let to_sender01 = query::count_events(c, &transfers(r#"{"path":["1"],"equals":"sender01"}"#))?;
    assert_eq!(to_sender01, 1);
    let named = query::count_events(c, &transfers(r#"{"array_contains":["sender00","sender01"]}"#))?;
    assert_eq!(named, 1);
    let from_sender00 = query::count_events(c, &transfers(r#"{"array_starts_with":"sender00"}"#))?;
    let all = query::count_events(
      c,
      &EventFilter {
        qualified: Some("coin.TRANSFER".to_owned()),
        chain: Some(ChainId(0)),
        min_height: Some(1),
        ..EventFilter::default()
      },
    )?;
    assert!(from_sender00 > named && from_sender00 < all, "{from_sender00} of {all}");
    let prefix = query::count_events(c, &transfers(r#"{"path":["1"],"string_starts_with":"sender0"}"#))?;
    assert!(prefix >= to_sender01);
    // Coinbase events have no transaction.
    let b = query::block_at(c, ChainId(3), 2)?.expect("a block");
    let (events, n) = query::block_events(c, b.id, &Window::first(10))?;
    assert_eq!(n, 1);
    assert!(events.rows[0].1.tx.is_none());
    Ok(())
  })
  .expect("read");
}

#[test]
fn transfers_and_cross_chain_pairs() {
  let r = reader("q-transfers");
  r.read(|c| {
    let mine = TransferFilter {
      account: Some("sender01".to_owned()),
      module: Some("coin".to_owned()),
      ..TransferFilter::default()
    };
    let got = query::transfers(c, &mine, &Window::first(50))?;
    assert!(
      got
        .rows
        .iter()
        .any(|(_, t)| t.sender == "sender00" && t.amount == "1.0")
    );
    assert!(
      got
        .rows
        .iter()
        .all(|(_, t)| t.sender == "sender01" || t.receiver == "sender01")
    );
    let source = query::transfers(
      c,
      &TransferFilter {
        chain: Some(ChainId(0)),
        account: Some("sender00".to_owned()),
        ..TransferFilter::default()
      },
      &Window::first(200),
    )?
    .rows
    .into_iter()
    .map(|(_, t)| t)
    .find(|t| t.receiver.is_empty() && t.counterpart.is_some())
    .expect("the burn of the cross-chain transfer");
    let target = query::transfer_by_id(c, source.counterpart.expect("a pair"))?.expect("the mint");
    assert_eq!(
      (target.chain, target.height, target.sender.as_str()),
      (ChainId(1), 19, "")
    );
    assert_eq!(target.counterpart, Some(source.id));
    assert_eq!(target.amount, source.amount);
    let nft = TransferFilter {
      nft: Some(true),
      ..TransferFilter::default()
    };
    assert_eq!(query::count_transfers(c, &nft)?, 0);
    Ok(())
  })
  .expect("read");
}

#[test]
fn accounts_and_modules() {
  let r = reader("q-accounts");
  r.read(|c| {
    let sender01 = query::fungible_account(c, "coin", "sender01")?;
    assert!(sender01.iter().any(|a| a.chain == ChainId(0)));
    assert!(sender01.iter().all(|a| a.stale && a.balance.is_none()));
    assert_eq!(query::token_balances(c, "sender01")?, []);
    assert!(
      query::accounts_by_key(c, "coin", SENDER00_KEY, None)?.is_empty(),
      "no guard read yet"
    );
    let deployed = query::module(c, ChainId(0), "free.ev-test")?;
    assert_eq!(deployed.len(), 1);
    assert_eq!(deployed[0].height, 7);
    let all = query::modules(c, None, &Window::first(1000))?;
    assert!(
      all.rows.iter().any(|(_, m)| m.name == "coin"),
      "the genesis deploys coin"
    );
    Ok(())
  })
  .expect("read");
}

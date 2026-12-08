//! Chains Pact does not run: a branch of blocks another provider accepted
//! (or followed alone, for a disabled provider), and the Minimal payloads
//! kept beside the Pact ones.

#[cfg(test)]
mod tests {
  use pactbox_chainweb_genesis::genesis_payload_hash;
  use pactbox_chainweb_header::{BlockHeader, HeaderFields, genesis_header};
  use pactbox_chainweb_payload::{MinimalPayload, PayloadHash};
  use pactbox_chainweb_store::{Store, StoreError};
  use pactbox_chainweb_version::{ChainId, ChainwebVersion};

  const CHAIN: ChainId = ChainId(25);

  fn child(parent: &BlockHeader, nonce: u64) -> BlockHeader {
    let f = parent.fields();
    BlockHeader::new(HeaderFields {
      parent: parent.hash(),
      height: f.height + 1,
      creation_time: f.creation_time + 30_000_000,
      nonce,
      ..f.clone()
    })
  }

  fn started() -> (Store, BlockHeader) {
    let version = ChainwebVersion::evm_development();
    let store = Store::in_memory(version.clone()).expect("a store");
    let pin = genesis_payload_hash(&version, CHAIN).expect("a pin");
    let genesis = genesis_header(&version, CHAIN, pin).expect("a genesis header");
    store.start_synced(&genesis).expect("started");
    (store, genesis)
  }

  #[test]
  fn a_synced_branch_moves_and_reorganises_without_pact_state() {
    let (store, genesis) = started();
    assert_eq!(store.tip(CHAIN).expect("a tip"), Some(genesis.clone()));
    assert_eq!(store.head(CHAIN).expect("no Pact head"), None);
    assert_eq!(store.first_executed(CHAIN).expect("nothing executed"), None);
    assert!(matches!(store.start_synced(&genesis), Err(StoreError::Initialised(_))));

    let a1 = child(&genesis, 0);
    let a2 = child(&a1, 0);
    for h in [&a1, &a2] {
      store.insert_header(h).expect("stored");
    }
    assert_eq!(
      store
        .replace_synced(CHAIN, 0, &[a1.clone(), a2.clone()])
        .expect("extended"),
      Vec::new()
    );
    assert_eq!(store.tip(CHAIN).expect("a tip"), Some(a2.clone()));
    assert_eq!(store.cut().expect("the cut").get(&CHAIN), Some(&a2));

    let b2 = child(&a1, 1);
    let b3 = child(&b2, 1);
    for h in [&b2, &b3] {
      store.insert_header(h).expect("stored");
    }
    assert_eq!(
      store
        .replace_synced(CHAIN, 1, &[b2.clone(), b3.clone()])
        .expect("reorganised"),
      vec![a2]
    );
    assert_eq!(store.on_branch(CHAIN, 2).expect("the branch"), Some(b2.clone()));
    assert_eq!(store.tip(CHAIN).expect("a tip"), Some(b3.clone()));

    assert!(matches!(
      store.replace_synced(CHAIN, 1, std::slice::from_ref(&b3)),
      Err(StoreError::NotTheHead { .. })
    ));
    assert_eq!(store.replace_synced(CHAIN, 1, &[]).expect("rewound").len(), 2);
    assert_eq!(store.tip(CHAIN).expect("a tip"), Some(a1));
  }

  #[test]
  fn minimal_payloads_are_kept_by_their_hash() {
    let (store, _) = started();
    let payload = MinimalPayload::genesis(0x0b, CHAIN, 0);
    assert_eq!(store.minimal_payload(&payload.hash()).expect("read"), None);
    store.insert_minimal_payload(&payload).expect("kept");
    assert_eq!(
      store.minimal_payload(&payload.hash()).expect("read"),
      Some(payload.clone())
    );
    assert_eq!(store.payload(&payload.hash()).expect("not a Pact payload"), None);
    assert_eq!(store.minimal_payload(&PayloadHash([7; 32])).expect("read"), None);
  }
}

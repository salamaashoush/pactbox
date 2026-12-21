#![no_main]

use libfuzzer_sys::fuzz_target;
use pactbox_chainweb_mempool::{PendingTransactions, parse_hashes, parse_lookups, parse_transactions};
use pactbox_chainweb_sync::{CutHashes, parse_header_page, parse_payload_batch, parse_peer_page};

fuzz_target!(|text: &str| {
  let _ = CutHashes::parse(text);
  let _ = parse_header_page(text);
  let _ = parse_payload_batch(text);
  let _ = parse_peer_page(text);
  let _ = PendingTransactions::from_json(text);
  let _ = parse_hashes(text);
  let _ = parse_lookups(text);
  let _ = parse_transactions(text);
});

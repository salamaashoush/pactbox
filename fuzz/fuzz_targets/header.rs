#![no_main]

use libfuzzer_sys::fuzz_target;
use pactbox_chainweb_header::{BlockHeader, WorkHeader};

fuzz_target!(|data: &[u8]| {
  if let Some((header, _)) = BlockHeader::decode(data) {
    let again = BlockHeader::decode(&header.encode());
    assert_eq!(again, Some((header.clone(), header.hash())));
    let _ = header.to_json();
  }
  if let Some(work) = WorkHeader::decode(data) {
    assert_eq!(work.encode(), data);
  }
});

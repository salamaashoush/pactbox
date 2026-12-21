#![no_main]

use libfuzzer_sys::fuzz_target;
use pactbox_value::cbor::decode::{decode_row, decode_stored_keyset};
use pactbox_value::cbor::encode_row;

fuzz_target!(|data: &[u8]| {
  if let Some(row) = decode_row(data) {
    let bytes = encode_row(&row);
    let again = decode_row(&bytes).expect("an encoded row decodes");
    assert_eq!(encode_row(&again), bytes);
  }
  let _ = decode_stored_keyset(data);
});

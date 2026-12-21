#![no_main]

use libfuzzer_sys::fuzz_target;
use pactbox_chainweb_evm::{EvmHeader, EvmPayload};

fuzz_target!(|data: &[u8]| {
  if let Ok(header) = EvmHeader::decode_rlp(data) {
    assert_eq!(header.encode_rlp(), data, "RLP has one encoding");
  }
  if let Ok(payload) = EvmPayload::decode_rlp(data) {
    assert_eq!(payload.encode_rlp(), data, "RLP has one encoding");
  }
  let _ = EvmPayload::decode_batch_rlp(data);
  let Ok(text) = std::str::from_utf8(data) else { return };
  let _ = EvmHeader::from_json(text);
  let _ = EvmPayload::from_json(text);
});

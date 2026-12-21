#![no_main]

use libfuzzer_sys::fuzz_target;
use pactbox_chainweb_payload::{MinimalPayload, PayloadData, PayloadWithOutputs};

fuzz_target!(|data: &[u8]| {
  if let Ok(payload) = MinimalPayload::decode(data) {
    assert_eq!(MinimalPayload::decode(&payload.encode()).ok(), Some(payload));
  }
  let _ = MinimalPayload::decode_batch(data);
  let Ok(text) = std::str::from_utf8(data) else { return };
  let _ = MinimalPayload::from_json(text);
  if let Ok(payload) = PayloadData::parse(text) {
    let _ = payload.to_json();
  }
  if let Ok(payload) = PayloadWithOutputs::parse(text) {
    let json = payload.to_json();
    let again = PayloadWithOutputs::parse(&json).expect("a payload's own JSON parses");
    assert_eq!(again.to_json(), json);
  }
});

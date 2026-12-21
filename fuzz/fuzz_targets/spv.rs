#![no_main]

use libfuzzer_sys::fuzz_target;
use pactbox_chainweb_payload::merkle::{MerkleNode, MerkleProof};
use pactbox_chainweb_spv::OutputProof;
use pactbox_value::json::Json;

fuzz_target!(|data: &[u8]| {
  if let Ok(proof) = MerkleProof::decode(MerkleNode::Input(b"subject".to_vec()), data.to_vec()) {
    let _ = proof.run();
  }
  let Ok(text) = std::str::from_utf8(data) else { return };
  if let Some(proof) = Json::parse(text).as_ref().and_then(OutputProof::from_json) {
    let _ = proof.root();
    let _ = proof.to_base64();
  }
});

#![no_main]

use libfuzzer_sys::fuzz_target;
use pactbox_api::{Command, SigSchemes};
use pactbox_chainweb_mempool::Transaction;

fuzz_target!(|data: &[u8]| {
  if let Ok(command) = Command::from_json(data) {
    for schemes in [SigSchemes::Pact5, SigSchemes::Pact4, SigSchemes::PostQuantum] {
      let _ = command.verify_with(schemes);
    }
  }
  if let Ok(transaction) = Transaction::decode(data, SigSchemes::PostQuantum) {
    let _ = transaction.encode();
  }
});

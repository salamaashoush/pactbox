#![no_main]

use libfuzzer_sys::fuzz_target;
use pactbox_syntax::{Entry, parse};

fuzz_target!(|source: &str| {
  let _ = parse(source, Entry::Program);
  let _ = parse(source, Entry::Repl);
});

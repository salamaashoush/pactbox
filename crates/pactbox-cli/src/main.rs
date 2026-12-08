//! The standalone `pact` binary wrapper around [`pactbox_cli::run_cli`].

use std::process::ExitCode;

// Measured against the system allocator: 5 to 23 per cent faster on
// every workload in `pactbox-bench` (see `docs/performance.md`).
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
  let code = pactbox_cli::run_cli(std::env::args_os());
  ExitCode::from(u8::try_from(code).unwrap_or(1))
}

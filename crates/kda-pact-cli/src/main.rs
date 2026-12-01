//! The standalone `pact` binary wrapper around [`kda_pact_cli::run_cli`].

use std::process::ExitCode;

// Measured against the system allocator: 5 to 23 per cent faster on
// every workload in `kda-pact-bench` (see `docs/performance.md`).
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
  let code = kda_pact_cli::run_cli(std::env::args_os());
  ExitCode::from(u8::try_from(code).unwrap_or(1))
}

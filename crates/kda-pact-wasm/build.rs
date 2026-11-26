//! Gives the WebAssembly module an 8 MiB stack (Rust's default is 1 MiB),
//! so the engine's own call stack, not this one, bounds how deep the
//! toolchain recurses; `kda_pact_syntax::stack` stops well before either.

fn main() {
  if std::env::var("CARGO_CFG_TARGET_FAMILY").is_ok_and(|f| f == "wasm") {
    println!("cargo:rustc-link-arg-cdylib=-zstack-size=8388608");
  }
}

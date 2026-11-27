//! The JavaScript packages' API, defined once (`docs/plans/js-layer.md`
//! sections 2 and 9). Every function and class here takes and returns
//! [`Js`], a JavaScript value as plain Rust data; the wasm adapter
//! (`kda-pact-runtime-wasm`) and the napi adapter (`kda-pact-runtime-node`)
//! only convert [`Js`] to and from their engine's values and turn a
//! [`BindingError`] into a thrown `Error`. Each surface lists its members
//! once, in a `for_each_*!` macro the adapters expand and from which
//! [`dts`] writes the TypeScript declarations both packages ship.
//!
//! [`runtime`] is what applications depend on: commands built, signed and
//! checked, quicksign, values across the boundary, and node calls as
//! state machines a `fetch` loop drives. It never depends on the
//! toolchain.
//!
//! [`toolchain`] (behind the `toolchain` feature) is what tools and the
//! playground depend on: REPL, type checker, formatter, LSP, codegen, the
//! in-process network, the deploy engine, and the development wallet.

pub mod dts;
mod js;
pub mod runtime;
#[cfg(feature = "toolchain")]
pub mod toolchain;
mod values;
pub mod wallet;

pub use js::{BindingError, ErrorTag, IntoBindingResult, Js};

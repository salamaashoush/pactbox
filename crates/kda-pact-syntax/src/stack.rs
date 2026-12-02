//! Every recursive walk over source or values nests as deep as untrusted
//! code makes it, so each level goes through [`grow`].
//!
//! Natively that checks for a red zone of native stack and otherwise
//! continues on a fresh heap segment, so no depth overflows. A browser
//! offers no way to switch stacks and caps the engine's own call stack, so
//! there a level beyond [`DEPTH_LIMIT`] stops the program with a panic,
//! a deliberate trap with a message, before the engine's stack runs out.

/// Free stack below which a level continues on a fresh segment.
pub const RED_ZONE: usize = 64 * 1024;
/// The size of each fresh segment.
pub const SEGMENT: usize = 1024 * 1024;

/// The most levels of nesting a WebAssembly build follows.
#[cfg(target_family = "wasm")]
pub const DEPTH_LIMIT: u32 = 256;

/// Runs `f` with at least [`RED_ZONE`] of stack.
pub fn grow<R>(f: impl FnOnce() -> R) -> R {
  grow_by(RED_ZONE, SEGMENT, f)
}

/// Runs `f` with at least `red_zone` bytes of stack, growing by `segment`.
#[cfg(not(target_family = "wasm"))]
pub fn grow_by<R>(red_zone: usize, segment: usize, f: impl FnOnce() -> R) -> R {
  stacker::maybe_grow(red_zone, segment, f)
}

#[cfg(target_family = "wasm")]
thread_local! {
  static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(target_family = "wasm")]
struct DepthGuard;

#[cfg(target_family = "wasm")]
impl Drop for DepthGuard {
  fn drop(&mut self) {
    DEPTH.set(DEPTH.get().saturating_sub(1));
  }
}

/// Runs `f` one level deeper.
///
/// # Panics
///
/// More than [`DEPTH_LIMIT`] levels deep.
#[cfg(target_family = "wasm")]
pub fn grow_by<R>(_red_zone: usize, _segment: usize, f: impl FnOnce() -> R) -> R {
  let depth = DEPTH.get() + 1;
  assert!(
    depth <= DEPTH_LIMIT,
    "nesting deeper than {DEPTH_LIMIT} levels exceeds the browser's stack"
  );
  DEPTH.set(depth);
  let _guard = DepthGuard;
  f()
}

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

/// Returned by [`try_grow_by`] when WebAssembly nesting exceeds the stack depth
/// ceiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepthLimitExceeded {
  pub limit: u32,
}

/// Runs `f` with at least [`RED_ZONE`] of stack.
pub fn grow<R>(f: impl FnOnce() -> R) -> R {
  grow_by(RED_ZONE, SEGMENT, f)
}

/// Runs `f` with at least `red_zone` bytes of stack, growing by `segment`.
#[cfg(not(target_family = "wasm"))]
pub fn grow_by<R>(red_zone: usize, segment: usize, f: impl FnOnce() -> R) -> R {
  stacker::maybe_grow(red_zone, segment, f)
}

/// Runs `f` with at least `red_zone` bytes of stack, growing by `segment`
/// natively or enforcing `DEPTH_LIMIT` fallibly on WebAssembly.
///
/// # Errors
///
/// On WebAssembly, returns [`DepthLimitExceeded`] if nesting exceeds
/// `DEPTH_LIMIT`. Natively this never fails.
#[cfg(not(target_family = "wasm"))]
#[expect(
  clippy::unnecessary_wraps,
  reason = "the signature is shared with the wasm build of this function, which fails past `DEPTH_LIMIT`; clippy sees only the native cfg"
)]
pub fn try_grow_by<R>(red_zone: usize, segment: usize, f: impl FnOnce() -> R) -> Result<R, DepthLimitExceeded> {
  Ok(stacker::maybe_grow(red_zone, segment, f))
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

/// Runs `f` one level deeper on WebAssembly, returning [`DepthLimitExceeded`]
/// instead of panicking when nesting exceeds [`DEPTH_LIMIT`].
///
/// # Errors
///
/// Returns [`DepthLimitExceeded`] when nesting exceeds [`DEPTH_LIMIT`].
#[cfg(target_family = "wasm")]
pub fn try_grow_by<R>(_red_zone: usize, _segment: usize, f: impl FnOnce() -> R) -> Result<R, DepthLimitExceeded> {
  let depth = DEPTH.get().saturating_add(1);
  if depth > DEPTH_LIMIT {
    return Err(DepthLimitExceeded { limit: DEPTH_LIMIT });
  }
  DEPTH.set(depth);
  let _guard = DepthGuard;
  Ok(f())
}

/// Runs `f` one level deeper.
///
/// # Panics
///
/// More than [`DEPTH_LIMIT`] levels deep.
#[cfg(target_family = "wasm")]
pub fn grow_by<R>(red_zone: usize, segment: usize, f: impl FnOnce() -> R) -> R {
  match try_grow_by(red_zone, segment, f) {
    Ok(r) => r,
    Err(DepthLimitExceeded { limit }) => {
      panic!("nesting deeper than {limit} levels exceeds the browser's stack");
    },
  }
}

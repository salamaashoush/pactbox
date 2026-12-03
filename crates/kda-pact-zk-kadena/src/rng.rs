//! Random number generators bridging `ark-std`'s `rand 0.8` traits onto
//! `kda-pact-crypto`'s `getrandom 0.3` backend (so both native and
//! `wasm32-unknown-unknown` builds work without pulling `getrandom 0.2`) and a
//! deterministic Blake2b-256 counter-mode RNG for reproducible setups and tests.

use core::num::NonZeroU32;

use ark_std::rand::{CryptoRng, Error as RandError, RngCore};
use kda_pact_crypto::{blake2b_256, random_bytes};

/// Domain prefix for [`DeterministicTestRng::from_label`].
const DETERMINISTIC_RNG_DOMAIN: &[u8] = b"kda-pact-zk-kadena-rng-v1:";

/// Cryptographically secure RNG implementing `ark_std::rand::{RngCore, CryptoRng}`
/// backed by [`kda_pact_crypto::random_bytes`] (`getrandom 0.3`).
///
/// Works identically on native targets and `wasm32-unknown-unknown` (via
/// `getrandom`'s `wasm_js` feature enabled in `kda-pact-crypto`) without
/// requiring `getrandom 0.2`.
///
/// **Trusted-setup note**: Using [`Getrandom03Rng`] with [`crate::setup`]
/// performs a **single-party** Groth16 setup (toxic waste exists in local memory
/// during key generation). For production deployments, run a multi-party
/// trusted-setup (MPC) ceremony to generate the verifying and proving keys.
#[derive(Clone, Copy, Debug, Default)]
pub struct Getrandom03Rng;

impl Getrandom03Rng {
  /// Constructs a new OS/browser-backed [`Getrandom03Rng`].
  #[must_use]
  pub const fn new() -> Self {
    Self
  }
}

impl RngCore for Getrandom03Rng {
  fn next_u32(&mut self) -> u32 {
    match random_bytes::<4>() {
      Ok(bytes) => u32::from_le_bytes(bytes),
      Err(err) => panic!("kda_pact_crypto::random_bytes failed: {err}"),
    }
  }

  fn next_u64(&mut self) -> u64 {
    match random_bytes::<8>() {
      Ok(bytes) => u64::from_le_bytes(bytes),
      Err(err) => panic!("kda_pact_crypto::random_bytes failed: {err}"),
    }
  }

  fn fill_bytes(&mut self, dest: &mut [u8]) {
    if let Err(err) = self.try_fill_bytes(dest) {
      panic!("kda_pact_crypto::random_bytes failed: {err}");
    }
  }

  fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), RandError> {
    for chunk in dest.chunks_mut(32) {
      let block = random_bytes::<32>().map_err(|_| RandError::from(NonZeroU32::MIN))?;
      chunk.copy_from_slice(&block[..chunk.len()]);
    }
    Ok(())
  }
}

impl CryptoRng for Getrandom03Rng {}

/// Deterministic Blake2b-256 counter-mode RNG for reproducible Groth16 setups
/// and deterministic tests.
///
/// **Security note**: Never use a fixed or public seed for production Groth16
/// trusted-setup parameters or zero-knowledge proving randomness; use
/// [`Getrandom03Rng`] (or a multi-party ceremony) in production.
#[derive(Clone, Debug)]
pub struct DeterministicTestRng {
  seed: [u8; 32],
  counter: u64,
  buffer: [u8; 32],
  offset: usize,
}

impl DeterministicTestRng {
  /// Creates a deterministic RNG initialized with a 32-byte seed.
  #[must_use]
  pub const fn from_seed(seed: [u8; 32]) -> Self {
    Self {
      seed,
      counter: 0,
      buffer: [0u8; 32],
      offset: 32,
    }
  }

  /// Creates a deterministic RNG seeded by `blake2b_256(DOMAIN || label)`.
  #[must_use]
  pub fn from_label(label: &[u8]) -> Self {
    let mut payload = Vec::with_capacity(DETERMINISTIC_RNG_DOMAIN.len() + label.len());
    payload.extend_from_slice(DETERMINISTIC_RNG_DOMAIN);
    payload.extend_from_slice(label);
    Self::from_seed(blake2b_256(&payload))
  }

  fn refill(&mut self) {
    let mut input = [0u8; 40];
    input[..32].copy_from_slice(&self.seed);
    input[32..].copy_from_slice(&self.counter.to_le_bytes());
    self.counter = self.counter.wrapping_add(1);
    self.buffer = blake2b_256(&input);
    self.offset = 0;
  }
}

impl RngCore for DeterministicTestRng {
  fn next_u32(&mut self) -> u32 {
    let mut bytes = [0u8; 4];
    self.fill_bytes(&mut bytes);
    u32::from_le_bytes(bytes)
  }

  fn next_u64(&mut self) -> u64 {
    let mut bytes = [0u8; 8];
    self.fill_bytes(&mut bytes);
    u64::from_le_bytes(bytes)
  }

  fn fill_bytes(&mut self, dest: &mut [u8]) {
    let mut written = 0;
    while written < dest.len() {
      if self.offset >= self.buffer.len() {
        self.refill();
      }
      let avail = self.buffer.len() - self.offset;
      let take = avail.min(dest.len() - written);
      dest[written..written + take].copy_from_slice(&self.buffer[self.offset..self.offset + take]);
      self.offset += take;
      written += take;
    }
  }

  fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), RandError> {
    self.fill_bytes(dest);
    Ok(())
  }
}

impl CryptoRng for DeterministicTestRng {}

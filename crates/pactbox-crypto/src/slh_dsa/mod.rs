//! SLH-DSA (FIPS 205) over SHA-2 at the three small-signature parameter
//! sets, and Chainweb's use of it (KIP-0041): HashSLH-DSA over a command's
//! Blake2b-256 hash with the context `CHAINWEB`.
//!
//! Keys and signatures are FIPS 205's encodings: a public key is `PK.seed
//! || PK.root` (`2n` bytes), a secret key `SK.seed || SK.prf || PK.seed ||
//! PK.root` (`4n` bytes). In Pact a public key is written in hex: bare in a
//! command's signer, behind a `q` in a keyset (`q<hex>`). A signature
//! travels as unpadded base64url.

mod fips205;
mod hash;
mod sha2;

use std::fmt;
use std::num::NonZeroUsize;
use std::sync::OnceLock;

use zeroize::Zeroizing;

use self::sha2::Sha2;

/// An SLH-DSA parameter set: SHA2 at security category 1, 3 or 5, the
/// small-signature (`s`) variant. Pact's `PPKScheme`s
/// `SLH-DSA-SHA2-128s`, `-192s` and `-256s`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SlhDsa {
  Sha128s,
  Sha192s,
  Sha256s,
}

/// Where a signature's per-message randomness comes from (FIPS 205's
/// `addrnd`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlhDsaRandomness {
  /// Fresh bytes from the operating system for every signature, FIPS 205's
  /// hedged variant.
  Hedged,
  /// `PK.seed`, so that one key signs one message the same way every time.
  Deterministic,
}

/// Why a Chainweb SLH-DSA signature was refused. `Display` is the text of
/// pact-5's `Pact.Crypto.SlhDsa` failures, which reaches a command's
/// signature error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlhDsaError {
  /// A hash neither 32 nor 64 bytes long, for which KIP-0041 names no OID.
  UnsupportedHash,
  /// A public key of the wrong length for the parameter set.
  InvalidKey,
  InvalidSignatureLength,
  VerificationFailed,
}

impl fmt::Display for SlhDsaError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(match self {
      Self::UnsupportedHash => "Unsupported TxHash",
      Self::InvalidKey => "Invalid key",
      Self::InvalidSignatureLength => "Invalid signature length",
      Self::VerificationFailed => "Signature verification failed",
    })
  }
}

impl std::error::Error for SlhDsaError {}

impl SlhDsa {
  pub const ALL: [Self; 3] = [Self::Sha128s, Self::Sha192s, Self::Sha256s];

  /// The parameter set's name, which is also Pact's scheme name.
  #[must_use]
  pub fn name(self) -> &'static str {
    match self {
      Self::Sha128s => "SLH-DSA-SHA2-128s",
      Self::Sha192s => "SLH-DSA-SHA2-192s",
      Self::Sha256s => "SLH-DSA-SHA2-256s",
    }
  }

  #[must_use]
  pub fn from_name(name: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|s| s.name() == name)
  }

  /// `n`, the bytes of every hash.
  #[must_use]
  pub fn n(self) -> usize {
    match self {
      Self::Sha128s => 16,
      Self::Sha192s => 24,
      Self::Sha256s => 32,
    }
  }

  #[must_use]
  pub fn public_key_len(self) -> usize {
    2 * self.n()
  }

  #[must_use]
  pub fn secret_key_len(self) -> usize {
    4 * self.n()
  }

  /// 7,856, 16,224 or 29,792 bytes.
  #[must_use]
  pub fn signature_len(self) -> usize {
    match self {
      Self::Sha128s => fips205::signature_len(16),
      Self::Sha192s => fips205::signature_len(24),
      Self::Sha256s => fips205::signature_len(32),
    }
  }

  /// The length of a signature's unpadded base64url text: 10,475, 21,632 or
  /// 39,723 characters.
  #[must_use]
  pub fn signature_text_len(self) -> usize {
    (self.signature_len() * 4).div_ceil(3)
  }

  /// The parameter set whose public keys are `len` bytes long.
  #[must_use]
  pub fn for_public_key_len(len: usize) -> Option<Self> {
    Self::ALL.into_iter().find(|s| s.public_key_len() == len)
  }

  /// A key pair from fresh randomness (`slh_keygen`).
  ///
  /// # Errors
  ///
  /// When the operating system cannot supply randomness.
  pub fn generate(self) -> Result<SlhDsaKeypair, getrandom::Error> {
    let mut seeds = Zeroizing::new([0u8; 96]);
    let seeds = &mut seeds[..3 * self.n()];
    getrandom::fill(seeds)?;
    Ok(self.keypair_from_seeds(seeds, available_threads()))
  }

  /// [`Self::keypair_from_seeds`] on every core, for a key derived rather
  /// than drawn at random.
  ///
  /// # Panics
  ///
  /// When `seeds` is not `3n` bytes.
  #[must_use]
  pub fn derive_keypair(self, seeds: &[u8]) -> SlhDsaKeypair {
    self.keypair_from_seeds(seeds, available_threads())
  }

  /// `slh_keygen_internal(SK.seed, SK.prf, PK.seed)`, the three seeds
  /// concatenated (`3n` bytes), on up to `threads` threads.
  ///
  /// # Panics
  ///
  /// When `seeds` is not `3n` bytes.
  #[must_use]
  pub fn keypair_from_seeds(self, seeds: &[u8], threads: usize) -> SlhDsaKeypair {
    let n = self.n();
    assert_eq!(
      seeds.len(),
      3 * n,
      "{} keys come from {} bytes of seed",
      self.name(),
      3 * n
    );
    let mut secret = Zeroizing::new([0u8; 128]);
    secret[..3 * n].copy_from_slice(seeds);
    let mut root = [0u8; 32];
    self.pk_root(&secret, threads, &mut root[..n]);
    secret[3 * n..4 * n].copy_from_slice(&root[..n]);
    SlhDsaKeypair { scheme: self, secret }
  }

  /// The `PK.root` that `SK.seed` and `PK.seed`, read from a secret key
  /// encoding, make, written to `out` (`n` bytes).
  fn pk_root(self, secret: &[u8; 128], threads: usize, out: &mut [u8]) {
    let sha = Sha2::detect();
    match self {
      Self::Sha128s => out.copy_from_slice(&fips205::pk_root::<16>(sha, part(secret, 0), part(secret, 2), threads)),
      Self::Sha192s => out.copy_from_slice(&fips205::pk_root::<24>(sha, part(secret, 0), part(secret, 2), threads)),
      Self::Sha256s => out.copy_from_slice(&fips205::pk_root::<32>(sha, part(secret, 0), part(secret, 2), threads)),
    }
  }

  /// `slh_verify_internal(M, SIG, PK)` with `M` given in parts.
  #[must_use]
  pub fn verify_internal(self, public: &[u8], msg: &[&[u8]], sig: &[u8]) -> bool {
    let n = self.n();
    if public.len() != 2 * n || sig.len() != self.signature_len() {
      return false;
    }
    let sha = Sha2::detect();
    let (seed, root) = public.split_at(n);
    match self {
      Self::Sha128s => fips205::verify::<16>(sha, &array(seed), &array(root), msg, sig),
      Self::Sha192s => fips205::verify::<24>(sha, &array(seed), &array(root), msg, sig),
      Self::Sha256s => fips205::verify::<32>(sha, &array(seed), &array(root), msg, sig),
    }
  }

  /// `slh_verify(M, SIG, ctx, PK)`, pure SLH-DSA.
  #[must_use]
  pub fn verify(self, public: &[u8], msg: &[u8], ctx: &[u8], sig: &[u8]) -> bool {
    let Ok(ctx_len) = u8::try_from(ctx.len()) else {
      return false;
    };
    self.verify_internal(public, &[&[0, ctx_len], ctx, msg], sig)
  }

  /// `hash_slh_verify(M, SIG, ctx, PH, PK)` given `PH(M)` and the DER
  /// encoding of `PH`'s OID.
  #[must_use]
  pub fn verify_prehash(self, public: &[u8], digest: &[u8], oid: &[u8], ctx: &[u8], sig: &[u8]) -> bool {
    let Ok(ctx_len) = u8::try_from(ctx.len()) else {
      return false;
    };
    self.verify_internal(public, &[&[1, ctx_len], ctx, oid, digest], sig)
  }
}

fn array<const N: usize>(bytes: &[u8]) -> [u8; N] {
  ::core::array::from_fn(|i| bytes[i])
}

/// The `i`th `N`-byte field of a secret key encoding (`SK.seed`, `SK.prf`,
/// `PK.seed`, `PK.root`), borrowed rather than copied out.
fn part<const N: usize>(secret: &[u8; 128], i: usize) -> &[u8; N] {
  &secret.as_chunks::<N>().0[i]
}

/// The threads signing and key generation spread over: every core the
/// operating system reports.
fn available_threads() -> usize {
  static THREADS: OnceLock<usize> = OnceLock::new();
  *THREADS.get_or_init(|| std::thread::available_parallelism().map_or(1, NonZeroUsize::get))
}

/// Why a secret key encoding was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlhDsaSecretKeyError {
  /// Not `4n` bytes for the parameter set.
  Length,
  /// `PK.root` is not the root `SK.seed` and `PK.seed` make, so every
  /// signature the key made would fail to verify.
  Root,
}

impl fmt::Display for SlhDsaSecretKeyError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(match self {
      Self::Length => "the secret key is not 4n bytes for its parameter set",
      Self::Root => "the secret key's PK.root is not the root its SK.seed and PK.seed make",
    })
  }
}

impl std::error::Error for SlhDsaSecretKeyError {}

/// An SLH-DSA key pair, held as FIPS 205's secret key encoding.
#[derive(Clone, PartialEq, Eq)]
pub struct SlhDsaKeypair {
  scheme: SlhDsa,
  secret: Zeroizing<[u8; 128]>,
}

impl fmt::Debug for SlhDsaKeypair {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("SlhDsaKeypair")
      .field("scheme", &self.scheme)
      .field("public", &crate::encode_base16(self.public_key()))
      .finish_non_exhaustive()
  }
}

impl SlhDsaKeypair {
  /// A key pair from its secret key encoding, `SK.seed || SK.prf ||
  /// PK.seed || PK.root`, with `PK.root` recomputed from the seeds (a key
  /// generation's work) and compared: a key whose root is wrong signs
  /// nothing that verifies.
  ///
  /// # Errors
  ///
  /// A secret of the wrong length, or one whose `PK.root` is not its
  /// seeds' root.
  pub fn from_secret_key(scheme: SlhDsa, secret: &[u8]) -> Result<Self, SlhDsaSecretKeyError> {
    let key = Self::from_authenticated_secret_key(scheme, secret).ok_or(SlhDsaSecretKeyError::Length)?;
    let n = scheme.n();
    let mut root = Zeroizing::new([0u8; 32]);
    scheme.pk_root(&key.secret, available_threads(), &mut root[..n]);
    if root[..n] == key.secret[3 * n..4 * n] {
      Ok(key)
    } else {
      Err(SlhDsaSecretKeyError::Root)
    }
  }

  /// A key pair from a secret key encoding whose `PK.root` the caller
  /// vouches for, such as one a seal authenticated together with its
  /// public key; `None` for the wrong length. Skips the key generation's
  /// work [`Self::from_secret_key`] does.
  #[must_use]
  pub fn from_authenticated_secret_key(scheme: SlhDsa, secret: &[u8]) -> Option<Self> {
    if secret.len() != scheme.secret_key_len() {
      return None;
    }
    let mut bytes = Zeroizing::new([0u8; 128]);
    bytes[..secret.len()].copy_from_slice(secret);
    Some(Self { scheme, secret: bytes })
  }

  #[must_use]
  pub fn scheme(&self) -> SlhDsa {
    self.scheme
  }

  /// The secret key encoding, `4n` bytes, which storage seals.
  #[must_use]
  pub fn secret_key(&self) -> &[u8] {
    &self.secret[..self.scheme.secret_key_len()]
  }

  /// `PK.seed || PK.root`, `2n` bytes.
  #[must_use]
  pub fn public_key(&self) -> &[u8] {
    let n = self.scheme.n();
    &self.secret[2 * n..4 * n]
  }

  /// The public key as a command's signer names it: lower-case hex.
  #[must_use]
  pub fn public_key_hex(&self) -> String {
    crate::encode_base16(self.public_key())
  }

  /// The public key as a keyset holds it: `q` and lower-case hex.
  #[must_use]
  pub fn keyset_key(&self) -> String {
    format!("q{}", self.public_key_hex())
  }

  /// `slh_sign_internal(M, SK, addrnd)` with `M` given in parts, on up to
  /// `threads` threads.
  ///
  /// # Errors
  ///
  /// When hedged randomness is asked for and the operating system cannot
  /// supply it.
  pub fn sign_internal(
    &self,
    msg: &[&[u8]],
    randomness: SlhDsaRandomness,
    threads: usize,
  ) -> Result<Vec<u8>, getrandom::Error> {
    let n = self.scheme.n();
    let mut opt_rand = Zeroizing::new([0u8; 32]);
    match randomness {
      SlhDsaRandomness::Hedged => getrandom::fill(&mut opt_rand[..n])?,
      SlhDsaRandomness::Deterministic => opt_rand[..n].copy_from_slice(&self.secret[2 * n..3 * n]),
    }
    Ok(self.sign_with(msg, &opt_rand, threads))
  }

  /// [`Self::sign_chainweb`] with [`SlhDsaRandomness::Deterministic`],
  /// which needs no randomness and so cannot fail.
  #[must_use]
  pub fn sign_chainweb_deterministic(&self, hash: &crate::PactHash) -> Vec<u8> {
    let n = self.scheme.n();
    let mut opt_rand = Zeroizing::new([0u8; 32]);
    opt_rand[..n].copy_from_slice(&self.secret[2 * n..3 * n]);
    self.sign_with(
      &[
        &[1, CHAINWEB_CONTEXT_LEN],
        CHAINWEB_CONTEXT,
        BLAKE2B_256_OID,
        hash.as_bytes(),
      ],
      &opt_rand,
      available_threads(),
    )
  }

  fn sign_with(&self, msg: &[&[u8]], opt_rand: &[u8; 32], threads: usize) -> Vec<u8> {
    let sha = Sha2::detect();
    let s = &self.secret;
    match self.scheme {
      SlhDsa::Sha128s => sign::<16>(sha, s, msg, opt_rand, threads),
      SlhDsa::Sha192s => sign::<24>(sha, s, msg, opt_rand, threads),
      SlhDsa::Sha256s => sign::<32>(sha, s, msg, opt_rand, threads),
    }
  }

  /// `slh_sign(M, ctx, SK)`, pure SLH-DSA; `None` for a context over 255
  /// bytes.
  ///
  /// # Errors
  ///
  /// As [`Self::sign_internal`].
  pub fn sign(
    &self,
    msg: &[u8],
    ctx: &[u8],
    randomness: SlhDsaRandomness,
  ) -> Result<Option<Vec<u8>>, getrandom::Error> {
    let Ok(ctx_len) = u8::try_from(ctx.len()) else {
      return Ok(None);
    };
    self
      .sign_internal(&[&[0, ctx_len], ctx, msg], randomness, available_threads())
      .map(Some)
  }

  /// `hash_slh_sign(M, ctx, PH, SK)` given `PH(M)` and the DER encoding of
  /// `PH`'s OID; `None` for a context over 255 bytes.
  ///
  /// # Errors
  ///
  /// As [`Self::sign_internal`].
  pub fn sign_prehash(
    &self,
    digest: &[u8],
    oid: &[u8],
    ctx: &[u8],
    randomness: SlhDsaRandomness,
  ) -> Result<Option<Vec<u8>>, getrandom::Error> {
    let Ok(ctx_len) = u8::try_from(ctx.len()) else {
      return Ok(None);
    };
    self
      .sign_internal(&[&[1, ctx_len], ctx, oid, digest], randomness, available_threads())
      .map(Some)
  }

  /// A Chainweb command signature over `hash`, the command's hash
  /// (KIP-0041): HashSLH-DSA with the context `CHAINWEB` and the
  /// Blake2b-256 OID.
  ///
  /// # Errors
  ///
  /// As [`Self::sign_internal`].
  pub fn sign_chainweb(
    &self,
    hash: &crate::PactHash,
    randomness: SlhDsaRandomness,
  ) -> Result<Vec<u8>, getrandom::Error> {
    self.sign_internal(
      &[
        &[1, CHAINWEB_CONTEXT_LEN],
        CHAINWEB_CONTEXT,
        BLAKE2B_256_OID,
        hash.as_bytes(),
      ],
      randomness,
      available_threads(),
    )
  }
}

fn sign<const N: usize>(sha: Sha2, secret: &[u8; 128], msg: &[&[u8]], opt_rand: &[u8; 32], threads: usize) -> Vec<u8> {
  let part = |i: usize| -> [u8; N] { array(&secret[i * N..(i + 1) * N]) };
  let (sk_seed, sk_prf, pk_seed, pk_root) = (Zeroizing::new(part(0)), Zeroizing::new(part(1)), part(2), part(3));
  let key = fips205::SecretKey {
    sk_seed: &sk_seed,
    sk_prf: &sk_prf,
    pk_seed: &pk_seed,
    pk_root: &pk_root,
  };
  fips205::sign::<N>(sha, &key, msg, &array(&opt_rand[..N]), threads)
}

/// The context KIP-0041 signs commands under.
pub const CHAINWEB_CONTEXT: &[u8] = b"CHAINWEB";
const CHAINWEB_CONTEXT_LEN: u8 = 8;

/// DER of the OID `1.3.6.1.4.1.1722.12.2.1.8`, Blake2b-256 (RFC 7693).
pub const BLAKE2B_256_OID: &[u8] = &[
  0x06, 0x0b, 0x2b, 0x06, 0x01, 0x04, 0x01, 0x8d, 0x3a, 0x0c, 0x02, 0x01, 0x08,
];
/// DER of the OID `1.3.6.1.4.1.1722.12.2.1.16`, Blake2b-512.
pub const BLAKE2B_512_OID: &[u8] = &[
  0x06, 0x0b, 0x2b, 0x06, 0x01, 0x04, 0x01, 0x8d, 0x3a, 0x0c, 0x02, 0x01, 0x10,
];

/// pact-5's `ChainwebSlhDsa.verifySig`: `sig` is `public`'s HashSLH-DSA
/// signature of `hash` under the context `CHAINWEB`, the OID chosen by the
/// hash's length (Blake2b-256 for 32 bytes, Blake2b-512 for 64). The checks
/// run in its order, each failing with its text.
///
/// # Errors
///
/// A hash of another length, a key or signature of the wrong length, or a
/// signature that does not verify.
pub fn verify_chainweb_slh_dsa(scheme: SlhDsa, public: &[u8], hash: &[u8], sig: &[u8]) -> Result<(), SlhDsaError> {
  let oid = match hash.len() {
    32 => BLAKE2B_256_OID,
    64 => BLAKE2B_512_OID,
    _ => return Err(SlhDsaError::UnsupportedHash),
  };
  if public.len() != scheme.public_key_len() {
    return Err(SlhDsaError::InvalidKey);
  }
  if sig.len() != scheme.signature_len() {
    return Err(SlhDsaError::InvalidSignatureLength);
  }
  if scheme.verify_prehash(public, hash, oid, CHAINWEB_CONTEXT, sig) {
    Ok(())
  } else {
    Err(SlhDsaError::VerificationFailed)
  }
}

/// pact-5's `slhKeyFormat`: whether `key` is an SLH-DSA public key as a
/// keyset holds it, `q` and 64, 96 or 128 lower-case hex digits.
#[must_use]
pub fn is_slh_dsa_key_format(key: &str) -> bool {
  key.strip_prefix('q').is_some_and(|hex| {
    matches!(hex.len(), 64 | 96 | 128) && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
  })
}

#[cfg(test)]
mod tests;

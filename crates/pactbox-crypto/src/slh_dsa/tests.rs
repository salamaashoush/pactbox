use std::io::Read;

use ::sha2::Digest;
use sha3::digest::{ExtendableOutput, Update, XofReader};

use super::sha2::{LANES, Sha2, Sha256, Sha512, soft_compress256, soft_compress512};
use super::*;
use crate::{PactHash, decode_base16, decode_base64url, encode_base16};

fn hex(s: &str) -> Vec<u8> {
  if s == "-" {
    return Vec::new();
  }
  decode_base16(s.as_bytes()).expect("hex")
}

/// A deterministic byte stream for test inputs.
fn bytes(seed: u64, len: usize) -> Vec<u8> {
  let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
  (0..len)
    .map(|_| {
      x ^= x << 13;
      x ^= x >> 7;
      x ^= x << 17;
      x.to_le_bytes()[0]
    })
    .collect()
}

#[test]
fn every_compression_path_agrees_with_the_portable_one() {
  let hw = Sha2::detect();
  let soft = Sha2::portable();
  for seed in 0..64 {
    let blocks: [[u8; 64]; LANES] = core::array::from_fn(|l| bytes(seed * 8 + l as u64, 64).try_into().expect("64"));
    let wide: [[u8; 128]; LANES] = core::array::from_fn(|l| bytes(seed * 8 + l as u64, 128).try_into().expect("128"));
    let mut expect256 = [super::sha2::IV256; LANES];
    let mut expect512 = [super::sha2::IV512; LANES];
    for l in 0..LANES {
      soft_compress256(&mut expect256[l], &super::sha2::words(&blocks[l]));
      soft_compress512(&mut expect512[l], &wide[l]);
    }
    for sha in [hw, soft] {
      let mut s = [super::sha2::IV256; LANES];
      sha.compress256x4(&mut s, &blocks);
      assert_eq!(s, expect256);
      let mut one = super::sha2::IV256;
      sha.compress256(&mut one, &blocks[0]);
      assert_eq!(one, expect256[0]);
      let mut s = [super::sha2::IV512; LANES];
      sha.compress512x4(&mut s, &wide);
      assert_eq!(s, expect512);
      let mut one = super::sha2::IV512;
      sha.compress512(&mut one, &wide[0]);
      assert_eq!(one, expect512[0]);
    }
  }
}

#[test]
fn streaming_hashes_match_sha2() {
  for len in [0, 1, 55, 56, 63, 64, 65, 111, 112, 127, 128, 129, 1000] {
    let m = bytes(len as u64, len);
    let mut a = Sha256::new(Sha2::detect());
    a.update(&m);
    assert_eq!(a.finalize().as_slice(), &::sha2::Sha256::digest(&m)[..], "{len}");
    let mut b = Sha512::new(Sha2::detect());
    b.update(&m);
    assert_eq!(b.finalize().as_slice(), &::sha2::Sha512::digest(&m)[..], "{len}");
  }
}

fn acvp() -> String {
  let data = include_bytes!("../../tests/data/slh-dsa-acvp.txt.zst");
  let mut text = String::new();
  ruzstd::decoding::StreamingDecoder::new(&data[..])
    .expect("zstd")
    .read_to_string(&mut text)
    .expect("utf-8");
  text
}

/// FIPS 205's pre-hash functions, by ACVP's names: the DER of the OID and
/// the digest.
fn pre_hash(alg: &str, m: &[u8]) -> (Vec<u8>, Vec<u8>) {
  let shake = |mut x: Box<dyn XofReader>, len: usize| {
    let mut out = vec![0; len];
    x.read(&mut out);
    out
  };
  let (arc, digest): (u8, Vec<u8>) = match alg {
    "SHA2-256" => (1, ::sha2::Sha256::digest(m).to_vec()),
    "SHA2-384" => (2, ::sha2::Sha384::digest(m).to_vec()),
    "SHA2-512" => (3, ::sha2::Sha512::digest(m).to_vec()),
    "SHA2-224" => (4, ::sha2::Sha224::digest(m).to_vec()),
    "SHA2-512/224" => (5, ::sha2::Sha512_224::digest(m).to_vec()),
    "SHA2-512/256" => (6, ::sha2::Sha512_256::digest(m).to_vec()),
    "SHA3-224" => (7, sha3::Sha3_224::digest(m).to_vec()),
    "SHA3-256" => (8, sha3::Sha3_256::digest(m).to_vec()),
    "SHA3-384" => (9, sha3::Sha3_384::digest(m).to_vec()),
    "SHA3-512" => (10, sha3::Sha3_512::digest(m).to_vec()),
    "SHAKE-128" => {
      let mut h = shake::Shake128::default();
      h.update(m);
      (11, shake(Box::new(h.finalize_xof()), 32))
    },
    "SHAKE-256" => {
      let mut h = shake::Shake256::default();
      h.update(m);
      (12, shake(Box::new(h.finalize_xof()), 64))
    },
    _ => panic!("unknown pre-hash {alg}"),
  };
  let oid = vec![0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, arc];
  (oid, digest)
}

#[test]
fn acvp_signature_verification() {
  let mut cases = 0;
  for line in acvp().lines().filter(|l| l.starts_with("ver ")) {
    let f: Vec<&str> = line.split(' ').collect();
    let scheme = SlhDsa::from_name(f[2]).expect("parameter set");
    let (pk, msg, ctx, sig) = (hex(f[7]), hex(f[8]), hex(f[9]), hex(f[10]));
    let passed = f[6] == "1";
    let got = match (f[3], f[4]) {
      ("internal", _) => scheme.verify_internal(&pk, &[&msg], &sig),
      ("external", "pure") => scheme.verify(&pk, &msg, &ctx, &sig),
      _ => {
        let (oid, digest) = pre_hash(f[5], &msg);
        scheme.verify_prehash(&pk, &digest, &oid, &ctx, &sig)
      },
    };
    assert_eq!(got, passed, "tcId {}", f[1]);
    cases += 1;
  }
  assert_eq!(cases, 126);
}

#[test]
fn acvp_signature_generation() {
  let mut cases = 0;
  for line in acvp().lines().filter(|l| l.starts_with("gen ")) {
    let f: Vec<&str> = line.split(' ').collect();
    let scheme = SlhDsa::from_name(f[2]).expect("parameter set");
    let (addrnd, sk, msg, ctx, sig) = (hex(f[6]), hex(f[7]), hex(f[8]), hex(f[9]), hex(f[10]));
    let key = SlhDsaKeypair::from_secret_key(scheme, &sk).expect("secret key");
    let rand: Vec<u8> = if addrnd.is_empty() {
      key.public_key()[..scheme.n()].to_vec()
    } else {
      addrnd
    };
    let ctx_len = u8::try_from(ctx.len()).expect("context");
    let parts: Vec<Vec<u8>> = match (f[3], f[4]) {
      ("internal", _) => vec![msg],
      ("external", "pure") => vec![vec![0, ctx_len], ctx, msg],
      _ => {
        let (oid, digest) = pre_hash(f[5], &msg);
        vec![vec![1, ctx_len], ctx, oid, digest]
      },
    };
    let parts: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    for threads in [1, 4] {
      assert_eq!(sign_with_rand(&key, &parts, &rand, threads), sig, "tcId {}", f[1]);
    }
    assert!(scheme.verify_internal(key.public_key(), &parts, &sig));
    cases += 1;
  }
  assert_eq!(cases, 18);
}

#[test]
fn acvp_key_generation() {
  let text = include_str!("../../tests/data/slh-dsa-acvp-keygen.txt");
  let mut cases = 0;
  for line in text.lines().filter(|l| l.starts_with("key ")) {
    let f: Vec<&str> = line.split(' ').collect();
    let scheme = SlhDsa::from_name(f[2]).expect("parameter set");
    let seeds = [hex(f[3]), hex(f[4]), hex(f[5])].concat();
    let (sk, pk) = (hex(f[6]), hex(f[7]));
    for threads in [1, 4] {
      let key = scheme.keypair_from_seeds(&seeds, threads);
      assert_eq!(key.secret_key(), sk.as_slice(), "tcId {}", f[1]);
      assert_eq!(key.public_key(), pk.as_slice(), "tcId {}", f[1]);
    }
    let read = SlhDsaKeypair::from_secret_key(scheme, &sk).expect("secret key");
    assert_eq!(read.public_key(), pk.as_slice(), "tcId {}", f[1]);
    cases += 1;
  }
  assert_eq!(cases, 30);
}

fn sign_with_rand(key: &SlhDsaKeypair, msg: &[&[u8]], rand: &[u8], threads: usize) -> Vec<u8> {
  let mut opt_rand = [0u8; 32];
  opt_rand[..rand.len()].copy_from_slice(rand);
  let sha = Sha2::detect();
  match key.scheme {
    SlhDsa::Sha128s => sign::<16>(sha, &key.secret, msg, &opt_rand, threads),
    SlhDsa::Sha192s => sign::<24>(sha, &key.secret, msg, &opt_rand, threads),
    SlhDsa::Sha256s => sign::<32>(sha, &key.secret, msg, &opt_rand, threads),
  }
}

/// pact-5's `SlhSignaturesTests` (the `post_quantum` branch): Chainweb
/// signatures over a 32-byte and a 64-byte hash, and the same with the
/// hash's first character changed.
#[test]
fn upstream_chainweb_vectors() {
  let text = include_str!("../../tests/data/slh-dsa-chainweb.txt");
  let mut cases = 0;
  for line in text.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
    let f: Vec<&str> = line.split(' ').collect();
    let scheme = SlhDsa::from_name(f[0]).expect("scheme");
    let key = hex(f[1]);
    let hash = decode_base64url(f[2].as_bytes()).expect("hash");
    let sig = decode_base64url(f[3].as_bytes()).expect("signature");
    let expected = f[4] == "good";
    assert_eq!(
      verify_chainweb_slh_dsa(scheme, &key, &hash, &sig).is_ok(),
      expected,
      "{line:.80}"
    );
    cases += 1;
  }
  assert_eq!(cases, 12);
}

#[test]
fn chainweb_signatures_round_trip_and_fail_when_changed() {
  let hash = PactHash::of(b"a command");
  for scheme in SlhDsa::ALL {
    let key = scheme.keypair_from_seeds(&bytes(scheme.n() as u64, 3 * scheme.n()), 2);
    for randomness in [SlhDsaRandomness::Deterministic, SlhDsaRandomness::Hedged] {
      let sig = key.sign_chainweb(&hash, randomness).expect("signature");
      assert_eq!(sig.len(), scheme.signature_len());
      assert_eq!(crate::encode_base64url(&sig).len(), scheme.signature_text_len());
      assert_eq!(
        verify_chainweb_slh_dsa(scheme, key.public_key(), hash.as_bytes(), &sig),
        Ok(())
      );
      let mut flipped = sig.clone();
      flipped[sig.len() / 2] ^= 1;
      assert_eq!(
        verify_chainweb_slh_dsa(scheme, key.public_key(), hash.as_bytes(), &flipped),
        Err(SlhDsaError::VerificationFailed)
      );
      let other = PactHash::of(b"another command");
      assert_eq!(
        verify_chainweb_slh_dsa(scheme, key.public_key(), other.as_bytes(), &sig),
        Err(SlhDsaError::VerificationFailed)
      );
      assert!(!scheme.verify_prehash(key.public_key(), hash.as_bytes(), BLAKE2B_256_OID, b"OTHER", &sig));
      assert!(!scheme.verify(key.public_key(), hash.as_bytes(), CHAINWEB_CONTEXT, &sig));
      assert_eq!(
        verify_chainweb_slh_dsa(scheme, key.public_key(), &[0; 31], &sig),
        Err(SlhDsaError::UnsupportedHash)
      );
      assert_eq!(
        verify_chainweb_slh_dsa(scheme, &key.public_key()[1..], hash.as_bytes(), &sig),
        Err(SlhDsaError::InvalidKey)
      );
      assert_eq!(
        verify_chainweb_slh_dsa(scheme, key.public_key(), hash.as_bytes(), &sig[1..]),
        Err(SlhDsaError::InvalidSignatureLength)
      );
    }
    let again = key
      .sign_chainweb(&hash, SlhDsaRandomness::Deterministic)
      .expect("signature");
    assert_eq!(
      again,
      key
        .sign_chainweb(&hash, SlhDsaRandomness::Deterministic)
        .expect("signature")
    );
  }
}

/// `RustCrypto`'s `slh-dsa` agrees with ours on keys, deterministic and
/// randomised signatures, and verification, over random seeds and
/// messages.
#[test]
fn agrees_with_rustcrypto() {
  fn case<P: slh_dsa::ParameterSet>(scheme: SlhDsa, seed: u64) {
    let n = scheme.n();
    let seeds = bytes(seed, 3 * n);
    let ours = scheme.keypair_from_seeds(&seeds, 3);
    let theirs = slh_dsa::SigningKey::<P>::slh_keygen_internal(&seeds[..n], &seeds[n..2 * n], &seeds[2 * n..]);
    assert_eq!(ours.secret_key(), theirs.to_bytes().as_slice());
    let at = usize::try_from(seed).expect("seed");
    let msg = bytes(seed + 1, (at * 37) % 200);
    let rand = bytes(seed + 2, n);
    let sig = sign_with_rand(&ours, &[&msg], &rand, 2);
    let theirs_sig = theirs.slh_sign_internal(&[&msg], Some(&rand));
    assert_eq!(sig, theirs_sig.to_bytes().as_slice(), "seed {seed}");
    let vk = theirs.as_ref();
    let mut bad = sig.clone();
    bad[(at * 101) % sig.len()] ^= 0x80;
    assert!(vk.slh_verify_internal(&[&msg], &theirs_sig).is_ok());
    assert!(scheme.verify_internal(ours.public_key(), &[&msg], &sig));
    assert!(!scheme.verify_internal(ours.public_key(), &[&msg], &bad));
    let theirs_bad = slh_dsa::Signature::<P>::try_from(bad.as_slice()).expect("length");
    assert!(vk.slh_verify_internal(&[&msg], &theirs_bad).is_err());
  }
  for seed in 0..4 {
    case::<slh_dsa::Sha2_128s>(SlhDsa::Sha128s, seed);
    case::<slh_dsa::Sha2_192s>(SlhDsa::Sha192s, seed);
    case::<slh_dsa::Sha2_256s>(SlhDsa::Sha256s, seed);
  }
}

/// KIP-0041's signatures against `RustCrypto`'s `slh-dsa`, which has no
/// HashSLH-DSA of its own: the message FIPS 205's `hash_slh_sign` signs,
/// `1 || 8 || CHAINWEB || OID || hash`, is built here from the OID's
/// digits, ours must verify under theirs, and a deterministic signature
/// must be theirs byte for byte.
#[test]
fn chainweb_signatures_agree_with_rustcrypto() {
  fn case<P: slh_dsa::ParameterSet>(scheme: SlhDsa) {
    // 1.3.6.1.4.1.1722.12.2.1.8, Blake2b-256.
    let oid = [
      0x06, 0x0b, 0x2b, 0x06, 0x01, 0x04, 0x01, 0x8d, 0x3a, 0x0c, 0x02, 0x01, 0x08,
    ];
    let n = scheme.n();
    let seeds = bytes(n as u64 * 7, 3 * n);
    let ours = scheme.keypair_from_seeds(&seeds, 2);
    let theirs = slh_dsa::SigningKey::<P>::slh_keygen_internal(&seeds[..n], &seeds[n..2 * n], &seeds[2 * n..]);
    let vk = slh_dsa::VerifyingKey::<P>::try_from(ours.public_key()).expect("public key");
    let hash = PactHash::of(b"a command");
    let signed: [&[u8]; 4] = [&[1, 8], b"CHAINWEB", &oid, hash.as_bytes()];
    let deterministic = ours.sign_chainweb_deterministic(&hash);
    assert_eq!(
      deterministic,
      theirs.slh_sign_internal(&signed, None).to_bytes().as_slice(),
      "{}",
      scheme.name()
    );
    assert_eq!(
      ours
        .sign_chainweb(&hash, SlhDsaRandomness::Deterministic)
        .expect("signature"),
      deterministic
    );
    let hedged = ours.sign_chainweb(&hash, SlhDsaRandomness::Hedged).expect("signature");
    assert_ne!(hedged, deterministic);
    for sig in [deterministic, hedged] {
      let sig = slh_dsa::Signature::<P>::try_from(sig.as_slice()).expect("length");
      assert!(vk.slh_verify_internal(&signed, &sig).is_ok(), "{}", scheme.name());
      assert!(vk.try_verify_with_context(hash.as_bytes(), b"CHAINWEB", &sig).is_err());
    }
  }
  case::<slh_dsa::Sha2_128s>(SlhDsa::Sha128s);
  case::<slh_dsa::Sha2_192s>(SlhDsa::Sha192s);
  case::<slh_dsa::Sha2_256s>(SlhDsa::Sha256s);
}

#[test]
fn secret_keys_from_outside_must_carry_their_seeds_root() {
  for scheme in SlhDsa::ALL {
    let n = scheme.n();
    let key = scheme.keypair_from_seeds(&bytes(n as u64 + 9, 3 * n), 2);
    let read = SlhDsaKeypair::from_secret_key(scheme, key.secret_key()).expect("its own root");
    assert_eq!(read.secret_key(), key.secret_key());
    let mut wrong = key.secret_key().to_vec();
    wrong[4 * n - 1] ^= 1;
    assert_eq!(
      SlhDsaKeypair::from_secret_key(scheme, &wrong).err(),
      Some(SlhDsaSecretKeyError::Root)
    );
    let mut other_seed = key.secret_key().to_vec();
    other_seed[0] ^= 1;
    assert_eq!(
      SlhDsaKeypair::from_secret_key(scheme, &other_seed).err(),
      Some(SlhDsaSecretKeyError::Root)
    );
    assert_eq!(
      SlhDsaKeypair::from_secret_key(scheme, &wrong[1..]).err(),
      Some(SlhDsaSecretKeyError::Length)
    );
    // Taken as written, a wrong root signs what no verifier accepts.
    let trusted = SlhDsaKeypair::from_authenticated_secret_key(scheme, &wrong).expect("length");
    let hash = PactHash::of(b"a command");
    let sig = trusted.sign_chainweb_deterministic(&hash);
    assert_eq!(
      verify_chainweb_slh_dsa(scheme, trusted.public_key(), hash.as_bytes(), &sig),
      Err(SlhDsaError::VerificationFailed)
    );
    assert!(SlhDsaKeypair::from_authenticated_secret_key(scheme, &wrong[1..]).is_none());
  }
}

#[test]
fn keys_have_fips_205_encodings_and_pact_texts() {
  for scheme in SlhDsa::ALL {
    let key = scheme.generate().expect("key");
    assert_eq!(key.secret_key().len(), scheme.secret_key_len());
    assert_eq!(key.public_key().len(), scheme.public_key_len());
    assert_eq!(SlhDsa::for_public_key_len(key.public_key().len()), Some(scheme));
    let again = SlhDsaKeypair::from_secret_key(scheme, key.secret_key()).expect("secret");
    assert_eq!((again.scheme(), again.secret_key()), (key.scheme(), key.secret_key()));
    assert_eq!(key.public_key_hex(), encode_base16(key.public_key()));
    assert!(is_slh_dsa_key_format(&key.keyset_key()));
    assert_eq!(SlhDsa::from_name(scheme.name()), Some(scheme));
  }
  assert_eq!(
    [SlhDsa::Sha128s, SlhDsa::Sha192s, SlhDsa::Sha256s].map(SlhDsa::signature_text_len),
    [10_475, 21_632, 39_723]
  );
  let k = "q29bedaede830a80e5a600ce7e0293ac3f488f30310cdf59b8874c3abfcd6dd52";
  assert!(is_slh_dsa_key_format(k));
  assert!(!is_slh_dsa_key_format(&k[..k.len() - 1]));
  assert!(!is_slh_dsa_key_format(&k.to_uppercase()));
  assert!(!is_slh_dsa_key_format(&k[1..]));
  assert!(!is_slh_dsa_key_format(&format!("{k}00")));
}

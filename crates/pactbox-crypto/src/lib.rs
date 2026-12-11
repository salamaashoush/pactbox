//! Pact's cryptography with the reference's encodings and acceptance rules:
//! hashing (and Chainweb's SHA-512/256 and Blake2s proof of work),
//! base64url and hex, Keccak, Poseidon, BN254 points and pairings, and the
//! ed25519, WebAuthn and SLH-DSA signature schemes. No I/O apart from the random
//! seed of a generated key pair.

mod base16;
mod base64;
mod blake2s;
mod bn254;
mod ed25519;
mod ed448;
mod hash;
mod keccak;
mod poseidon;
mod seal;
mod secp256k1;
mod sha512t;
mod slh_dsa;
mod webauthn;
#[cfg(feature = "zk-verify")]
pub mod zk_verify;

pub use base16::{Base16Error, decode_base16, encode_base16};
pub use base64::{
  Base64Error, decode_base64, decode_base64url, encode_base64, encode_base64url, encode_base64url_padded,
};
pub use blake2s::{
  Blake2sMidstate, LANES as BLAKE2S_LANES, SIGMA as BLAKE2S_SIGMA, blake2s_256, block_words, digest_bytes,
};
pub use bn254::{CurveError, G1Point, G2Check, G2Point, g1_add, g1_scalar_mul, g2_add, g2_scalar_mul, pairing_check};
pub use ed448::{
  Ed448Keypair, ed448_keyset_key, ed448_keyset_key_hex, ed448_public_key, ed448_sign, generate_ed448_keypair,
  is_ed448_public_key_format, verify_ed448,
};
pub use ed25519::{
  Ed25519Keypair, ed25519_public_key, ed25519_seed_of_keypair, ed25519_sign, generate_ed25519_keypair, verify_ed25519,
};
pub use hash::{PactHash, blake2b_256};
pub use keccak::{hash_keccak256, keccak256, sha3_256};
pub use poseidon::{POSEIDON_MAX_INPUTS, PoseidonArityError, PoseidonParameters, poseidon, poseidon_parameters};
pub use seal::{KdfParams, SealError, argon2id, open, random_bytes, seal, secrets_equal};
pub use secp256k1::{Secp256k1Error, secp256k1_decompress, secp256k1_recover, secp256k1_verify};
pub use sha512t::{hmac_sha256, sha256, sha512_256};
pub use slh_dsa::{
  BLAKE2B_256_OID, BLAKE2B_512_OID, CHAINWEB_CONTEXT, SlhDsa, SlhDsaError, SlhDsaKeypair, SlhDsaRandomness,
  SlhDsaSecretKeyError, is_slh_dsa_key_format, verify_chainweb_slh_dsa,
};
#[cfg(feature = "webauthn-p384-p521")]
pub use webauthn::sign_webauthn_ecdsa;
pub use webauthn::{
  EcCurve, EcdsaKey, WebAuthnAssertion, WebAuthnError, WebAuthnPublicKey, WebAuthnSignature,
  encode_webauthn_ed25519_key, is_ed25519_key_format, is_valid_key_format, parse_webauthn_key_text,
  parse_webauthn_public_key, sign_webauthn_ed25519, verify_webauthn,
};

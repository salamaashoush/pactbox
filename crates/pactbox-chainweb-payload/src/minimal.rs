//! The Minimal provider's block payload: no transactions, only the
//! miner's reward and where it may be redeemed. A chain that runs it
//! carries blocks for the graph without executing anything. Its binary
//! encoding is little endian throughout; its hash is the root of a tree
//! with that encoding as its one leaf.

use pactbox_chainweb_version::ChainId;
use pactbox_crypto::{decode_base64url, encode_base64url};
use pactbox_value::json::{Json, string};

use crate::merkle::{MerkleTree, tag, tagged};
use crate::payload::{PayloadError, PayloadHash};

/// The longest redeem account a payload may carry.
pub const MAX_ACCOUNT: usize = 512;

/// A Minimal payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MinimalPayload {
  /// The network's version code.
  pub version: u32,
  pub chain: ChainId,
  pub height: u64,
  /// The block's miner reward in `GStu`.
  pub reward: u64,
  /// The chain the reward is claimed on, and the account there, in that
  /// chain's provider's own format.
  pub redeem_chain: ChainId,
  pub redeem_account: Vec<u8>,
}

impl MinimalPayload {
  /// A chain's genesis payload: no reward, redeemed nowhere but the chain
  /// itself, by no account.
  #[must_use]
  pub fn genesis(version: u32, chain: ChainId, height: u64) -> Self {
    Self {
      version,
      chain,
      height,
      reward: 0,
      redeem_chain: chain,
      redeem_account: Vec::new(),
    }
  }

  /// The binary encoding peers exchange.
  #[must_use]
  pub fn encode(&self) -> Vec<u8> {
    let mut out = Vec::with_capacity(30 + self.redeem_account.len());
    out.extend_from_slice(&self.version.to_le_bytes());
    out.extend_from_slice(&self.chain.0.to_le_bytes());
    out.extend_from_slice(&self.height.to_le_bytes());
    out.extend_from_slice(&self.reward.to_le_bytes());
    out.extend_from_slice(&self.redeem_chain.0.to_le_bytes());
    let len = u16::try_from(self.redeem_account.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&self.redeem_account);
    out
  }

  /// Reads [`MinimalPayload::encode`]'s bytes.
  ///
  /// # Errors
  ///
  /// Too few or too many bytes, or an account longer than
  /// [`MAX_ACCOUNT`].
  pub fn decode(bytes: &[u8]) -> Result<Self, PayloadError> {
    let mut r = bytes;
    let payload = Self::read(&mut r)?;
    if !r.is_empty() {
      return Err(PayloadError::Malformed("pending bytes"));
    }
    Ok(payload)
  }

  /// Reads one payload's encoding off the front of `r`.
  fn read(r: &mut &[u8]) -> Result<Self, PayloadError> {
    let mut take = |n: usize| -> Result<&[u8], PayloadError> {
      let (head, rest) = r
        .split_at_checked(n)
        .ok_or(PayloadError::Malformed("not enough bytes"))?;
      *r = rest;
      Ok(head)
    };
    let u32_at = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap_or([0; 4]));
    let u64_at = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap_or([0; 8]));
    let version = u32_at(take(4)?);
    let chain = ChainId(u32_at(take(4)?));
    let height = u64_at(take(8)?);
    let reward = u64_at(take(8)?);
    let redeem_chain = ChainId(u32_at(take(4)?));
    let len = usize::from(u16::from_le_bytes(take(2)?.try_into().unwrap_or([0; 2])));
    let redeem_account = take(len)?.to_vec();
    if redeem_account.len() > MAX_ACCOUNT {
      return Err(PayloadError::Malformed("an account longer than 512 bytes"));
    }
    Ok(Self {
      version,
      chain,
      height,
      reward,
      redeem_chain,
      redeem_account,
    })
  }

  /// A batch's binary encoding, as the payload batch route answers it:
  /// the count, a little-endian `u32`, then each payload's encoding.
  #[must_use]
  pub fn encode_batch(payloads: &[Self]) -> Vec<u8> {
    let count = u32::try_from(payloads.len()).unwrap_or(u32::MAX);
    let mut out = count.to_le_bytes().to_vec();
    for p in payloads {
      out.extend(p.encode());
    }
    out
  }

  /// Reads [`MinimalPayload::encode_batch`]'s bytes.
  ///
  /// # Errors
  ///
  /// Bytes that are not a batch of payloads.
  pub fn decode_batch(bytes: &[u8]) -> Result<Vec<Self>, PayloadError> {
    let (count, mut r) = bytes
      .split_at_checked(4)
      .ok_or(PayloadError::Malformed("not enough bytes"))?;
    let count = u32::from_le_bytes(count.try_into().unwrap_or([0; 4]));
    let mut payloads = Vec::new();
    for _ in 0..count {
      payloads.push(Self::read(&mut r)?);
    }
    if !r.is_empty() {
      return Err(PayloadError::Malformed("pending bytes"));
    }
    Ok(payloads)
  }

  /// The hash a block header commits to: a tree whose one leaf is the
  /// encoding, tagged as a Minimal payload.
  #[must_use]
  pub fn hash(&self) -> PayloadHash {
    PayloadHash(MerkleTree::new(&[tagged(tag::MINIMAL_PAYLOAD, &self.encode())]).root())
  }

  /// Chainweb's JSON, the hash last.
  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = format!(
      "{{\"chainwebVersion\":{},\"chainId\":{},\"blockHeight\":{},\"minerReward\":\"{}\",\"redeemChain\":{},\"redeemAccount\":",
      self.version, self.chain, self.height, self.reward, self.redeem_chain
    );
    string(&mut out, &encode_base64url(&self.redeem_account));
    out.push_str(",\"hash\":");
    string(&mut out, &self.hash().to_string());
    out.push('}');
    out
  }

  /// Reads [`MinimalPayload::to_json`]'s JSON. The hash it carries is
  /// ignored: Chainweb computes it again.
  ///
  /// # Errors
  ///
  /// Not JSON, a field missing or of the wrong type, or an account longer
  /// than [`MAX_ACCOUNT`].
  pub fn from_json(text: &str) -> Result<Self, PayloadError> {
    let json = Json::parse(text).ok_or(PayloadError::Malformed("not JSON"))?;
    let number = |key: &'static str| -> Result<u64, PayloadError> {
      match json.get(key) {
        Some(Json::Number(n)) => n.parse().map_err(|_| PayloadError::Malformed(key)),
        _ => Err(PayloadError::Malformed(key)),
      }
    };
    let chain = |key: &'static str| -> Result<ChainId, PayloadError> {
      u32::try_from(number(key)?)
        .map(ChainId)
        .map_err(|_| PayloadError::Malformed(key))
    };
    let reward = json
      .get("minerReward")
      .and_then(Json::as_str)
      .and_then(|r| r.parse().ok())
      .ok_or(PayloadError::Malformed("minerReward"))?;
    let redeem_account = json
      .get("redeemAccount")
      .and_then(Json::as_str)
      .and_then(|a| decode_base64url(a.as_bytes()).ok())
      .ok_or(PayloadError::Malformed("redeemAccount"))?;
    if redeem_account.len() > MAX_ACCOUNT {
      return Err(PayloadError::Malformed("an account longer than 512 bytes"));
    }
    Ok(Self {
      version: u32::try_from(number("chainwebVersion")?).map_err(|_| PayloadError::Malformed("chainwebVersion"))?,
      chain: chain("chainId")?,
      height: number("blockHeight")?,
      reward,
      redeem_chain: chain("redeemChain")?,
      redeem_account,
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// evm-development's chain 25 at height 1, as the Revolution branch
  /// served it.
  #[test]
  fn a_recorded_payload_round_trips() {
    let bytes = decode_base64url(
      b"CwAAABkAAAABAAAAAAAAANAvBA4AAAAAAAAAACoAMHhkNDJkNzFjZGMyQTBhNzhmRTdmQkU3MjM2YzE5OTI1ZjYyQzQ0MmJB",
    )
    .expect("base64url");
    let p = MinimalPayload::decode(&bytes).expect("a payload");
    assert_eq!(p.version, 11);
    assert_eq!(p.chain, ChainId(25));
    assert_eq!(p.height, 1);
    assert_eq!(p.reward, 235_155_408);
    assert_eq!(p.redeem_chain, ChainId(0));
    assert_eq!(p.redeem_account, b"0xd42d71cdc2A0a78fE7fBE7236c19925f62C442bA");
    assert_eq!(p.encode(), bytes);
    assert_eq!(MinimalPayload::from_json(&p.to_json()), Ok(p));
  }

  /// The genesis payload evm-development's provider stores for chain 25
  /// (version code `0x0b`), and the one the version pins, which hashes
  /// `0x0a`.
  #[test]
  fn genesis_payload_hashes() {
    let genesis = |code| MinimalPayload::genesis(code, ChainId(25), 0).hash().to_string();
    assert_eq!(genesis(0x0b), "vRp1MoYsk84VgFC9sCx0LfvcMYO5UfP_cUC5MrpAqwQ");
    assert_eq!(genesis(0x0a), "Gt116uJVwjUEM0f07u_x8-SUFHgGpoH1xf3sfPoe0ZY");
  }

  #[test]
  fn malformed_payloads_are_refused() {
    let p = MinimalPayload::genesis(11, ChainId(30), 0);
    let bytes = p.encode();
    assert!(MinimalPayload::decode(&bytes[..bytes.len() - 1]).is_err());
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(MinimalPayload::decode(&longer).is_err());
    let big = MinimalPayload {
      redeem_account: vec![7; MAX_ACCOUNT + 1],
      ..p
    };
    assert!(MinimalPayload::decode(&big.encode()).is_err());
  }

  /// evm-development's chain 25 batch of its genesis payload, which the
  /// branch keeps under another hash and so leaves out, and its block 1.
  #[test]
  fn a_recorded_batch_round_trips() {
    let bytes = decode_base64url(
      b"AQAAAAsAAAAZAAAAAQAAAAAAAADQLwQOAAAAAAAAAAAqADB4ZDQyZDcxY2RjMkEwYTc4ZkU3ZkJFNzIzNmMxOTkyNWY2MkM0NDJiQQ",
    )
    .expect("base64url");
    let batch = MinimalPayload::decode_batch(&bytes).expect("a batch");
    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].height, 1);
    assert_eq!(MinimalPayload::encode_batch(&batch), bytes);
    assert!(MinimalPayload::decode_batch(&bytes[..bytes.len() - 1]).is_err());
    assert_eq!(MinimalPayload::decode_batch(&[0, 0, 0, 0]), Ok(Vec::new()));
  }
}

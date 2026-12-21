//! Block headers as Chainweb hashes them: a header's hash is the root of a
//! Merkle tree over its tagged fields followed by the hashes of the
//! adjacent chains' parent headers, so a header commits to its payload, its
//! parent, and its neighbours' parents.

use std::collections::BTreeMap;
use std::fmt;

use pactbox_crypto::{decode_base64url, encode_base64url};
use pactbox_value::json::string;

use pactbox_chainweb_payload::PayloadHash;
use pactbox_chainweb_payload::merkle::{Digest, MerkleNode, MerkleTree, tag, tagged};
use pactbox_chainweb_version::hash_map::chain_order_on;
use pactbox_chainweb_version::{ChainId, ChainwebVersion};

/// The hash of a block header: the root of its Merkle tree, written as
/// unpadded base64url.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockHash(pub Digest);

impl BlockHash {
  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    decode_base64url(text.as_bytes()).ok()?.try_into().ok().map(Self)
  }
}

impl fmt::Display for BlockHash {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&encode_base64url(&self.0))
  }
}

impl fmt::Debug for BlockHash {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "BlockHash({self})")
  }
}

/// Where the fields sit among a header tree's items; the adjacent parent
/// hashes follow them in chain order.
pub const PARENT_POSITION: usize = 2;
pub const PAYLOAD_POSITION: usize = 4;
pub const HEADER_FIELDS: usize = 11;

/// A header's fields. Times are microseconds since the POSIX epoch; the
/// target and weight are 256-bit little-endian integers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderFields {
  pub fork_state: u64,
  pub creation_time: i64,
  pub parent: BlockHash,
  /// The parent header of each adjacent chain, in chain order.
  pub adjacents: Vec<(ChainId, BlockHash)>,
  pub target: [u8; 32],
  pub payload_hash: PayloadHash,
  pub chain: ChainId,
  pub weight: [u8; 32],
  pub height: u64,
  pub version: u32,
  pub epoch_start: i64,
  pub nonce: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockHeader {
  fields: HeaderFields,
  hash: BlockHash,
}

impl BlockHeader {
  #[must_use]
  pub fn new(mut fields: HeaderFields) -> Self {
    fields.adjacents.sort_unstable_by_key(|(c, _)| *c);
    let hash = BlockHash(MerkleTree::new(&items(&fields)).root());
    Self { fields, hash }
  }

  #[must_use]
  pub fn fields(&self) -> &HeaderFields {
    &self.fields
  }

  #[must_use]
  pub fn hash(&self) -> BlockHash {
    self.hash
  }

  #[must_use]
  pub fn height(&self) -> u64 {
    self.fields.height
  }

  #[must_use]
  pub fn chain(&self) -> ChainId {
    self.fields.chain
  }

  #[must_use]
  pub fn creation_time(&self) -> i64 {
    self.fields.creation_time
  }

  #[must_use]
  pub fn parent(&self) -> BlockHash {
    self.fields.parent
  }

  #[must_use]
  pub fn payload_hash(&self) -> PayloadHash {
    self.fields.payload_hash
  }

  #[must_use]
  pub fn version(&self) -> u32 {
    self.fields.version
  }

  #[must_use]
  pub fn target(&self) -> &[u8; 32] {
    &self.fields.target
  }

  #[must_use]
  pub fn weight(&self) -> &[u8; 32] {
    &self.fields.weight
  }

  #[must_use]
  pub fn epoch_start(&self) -> i64 {
    self.fields.epoch_start
  }

  /// The fork number: the low half of the fork state, which the header
  /// format once called its feature flags.
  #[must_use]
  pub fn fork_number(&self) -> u32 {
    fork_number(self.fields.fork_state)
  }

  /// The fork vote count, in thousandths of a vote: the high half of the
  /// fork state.
  #[must_use]
  pub fn fork_votes(&self) -> u32 {
    fork_votes(self.fields.fork_state)
  }

  /// The parent header hash of an adjacent chain.
  #[must_use]
  pub fn adjacent_parent(&self, chain: ChainId) -> Option<BlockHash> {
    self.fields.adjacents.iter().find(|(c, _)| *c == chain).map(|(_, h)| *h)
  }

  /// The position of an adjacent chain's parent hash among the header
  /// tree's items.
  #[must_use]
  pub fn adjacent_position(&self, chain: ChainId) -> Option<usize> {
    self
      .fields
      .adjacents
      .iter()
      .position(|(c, _)| *c == chain)
      .map(|i| HEADER_FIELDS + i)
  }

  #[must_use]
  pub fn tree(&self) -> MerkleTree {
    MerkleTree::new(&items(&self.fields))
  }
}

impl BlockHeader {
  /// Chainweb's binary header, `encodeBlockHeader`: the fields little
  /// endian in hashing order, the adjacent parents as a count and
  /// `(chain, hash)` pairs, then the hash.
  #[must_use]
  pub fn encode(&self) -> Vec<u8> {
    let mut out = self.encode_without_hash();
    out.extend_from_slice(&self.hash.0);
    out
  }

  /// The binary header without its hash, which is also the work of a
  /// header whose adjacent record is not hashed ([`crate::Work::of`]).
  #[must_use]
  pub fn encode_without_hash(&self) -> Vec<u8> {
    let f = &self.fields;
    let mut out = Vec::with_capacity(318);
    out.extend_from_slice(&f.fork_state.to_le_bytes());
    out.extend_from_slice(&f.creation_time.to_le_bytes());
    out.extend_from_slice(&f.parent.0);
    let count = u16::try_from(f.adjacents.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&count.to_le_bytes());
    for (c, h) in &f.adjacents {
      out.extend_from_slice(&c.0.to_le_bytes());
      out.extend_from_slice(&h.0);
    }
    out.extend_from_slice(&f.target);
    out.extend_from_slice(&f.payload_hash.0);
    out.extend_from_slice(&f.chain.0.to_le_bytes());
    out.extend_from_slice(&f.weight);
    out.extend_from_slice(&f.height.to_le_bytes());
    out.extend_from_slice(&f.version.to_le_bytes());
    out.extend_from_slice(&f.epoch_start.to_le_bytes());
    out.extend_from_slice(&f.nonce.to_le_bytes());
    out
  }

  /// The Blake2s-256 proof-of-work hash of the header's work on
  /// `version`.
  #[must_use]
  pub fn pow_hash(&self, version: &ChainwebVersion) -> [u8; 32] {
    crate::work::Work::of(self, version).pow_hash()
  }

  /// Reads [`BlockHeader::encode`]'s bytes, with the hash they carry,
  /// which a well-formed header's fields hash to.
  #[must_use]
  pub fn decode(bytes: &[u8]) -> Option<(Self, BlockHash)> {
    let (fields, rest) = bytes.split_at_checked(bytes.len().checked_sub(32)?)?;
    let header = Self::decode_without_hash(fields)?;
    Some((header, BlockHash(rest.try_into().ok()?)))
  }

  /// Reads [`BlockHeader::encode_without_hash`]'s bytes, which are also
  /// solved work whose adjacent record is not hashed.
  #[must_use]
  pub fn decode_without_hash(bytes: &[u8]) -> Option<Self> {
    let mut r = Reader(bytes);
    let fork_state = u64::from_le_bytes(r.take()?);
    let creation_time = i64::from_le_bytes(r.take()?);
    let parent = BlockHash(r.take()?);
    let count = u16::from_le_bytes(r.take()?);
    // Chainweb reads the record into a map: any order is accepted, and of a
    // chain listed twice the last hash counts.
    let mut adjacents = BTreeMap::new();
    for _ in 0..count {
      adjacents.insert(ChainId(u32::from_le_bytes(r.take()?)), BlockHash(r.take()?));
    }
    let target = r.take()?;
    let payload_hash = PayloadHash(r.take()?);
    let chain = ChainId(u32::from_le_bytes(r.take()?));
    let weight = r.take()?;
    let height = u64::from_le_bytes(r.take()?);
    let version = u32::from_le_bytes(r.take()?);
    let epoch_start = i64::from_le_bytes(r.take()?);
    let nonce = u64::from_le_bytes(r.take()?);
    if !r.0.is_empty() {
      return None;
    }
    Some(Self::new(HeaderFields {
      fork_state,
      creation_time,
      parent,
      adjacents: adjacents.into_iter().collect(),
      target,
      payload_hash,
      chain,
      weight,
      height,
      version,
      epoch_start,
      nonce,
    }))
  }

  /// The header as Chainweb's API sends it by default: a JSON string of
  /// the binary header in unpadded base64url.
  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::new();
    string(&mut out, &encode_base64url(&self.encode()));
    out
  }

  /// `ObjectEncoded BlockHeader`, what `Accept:
  /// application/json;blockheader-encoding=object` asks for. `version` is
  /// the network's name, which the object carries in place of the code.
  /// The adjacent parents are a Haskell `HashMap`, written in the order
  /// the network's nodes write it.
  #[must_use]
  pub fn to_object_json(&self, version: &str) -> String {
    let f = &self.fields;
    let hash = |out: &mut String, h: &BlockHash| string(out, &h.to_string());
    let mut out = String::from("{\"nonce\":");
    string(&mut out, &f.nonce.to_string());
    out.push_str(",\"creationTime\":");
    out.push_str(&f.creation_time.to_string());
    out.push_str(",\"parent\":");
    hash(&mut out, &f.parent);
    out.push_str(",\"adjacents\":{");
    let mut adjacents: Vec<&(ChainId, BlockHash)> = f.adjacents.iter().collect();
    adjacents.sort_by_key(|(c, _)| chain_order_on(version, *c));
    for (i, (c, h)) in adjacents.into_iter().enumerate() {
      if i > 0 {
        out.push(',');
      }
      string(&mut out, &c.to_string());
      out.push(':');
      hash(&mut out, h);
    }
    out.push_str("},\"target\":");
    string(&mut out, &encode_base64url(&f.target));
    out.push_str(",\"payloadHash\":");
    string(&mut out, &f.payload_hash.to_string());
    out.push_str(",\"chainId\":");
    out.push_str(&f.chain.to_string());
    out.push_str(",\"weight\":");
    string(&mut out, &encode_base64url(&f.weight));
    out.push_str(",\"height\":");
    out.push_str(&f.height.to_string());
    out.push_str(",\"chainwebVersion\":");
    string(&mut out, version);
    out.push_str(",\"epochStart\":");
    out.push_str(&f.epoch_start.to_string());
    out.push_str(",\"featureFlags\":");
    out.push_str(&f.fork_state.to_string());
    out.push_str(",\"hash\":");
    hash(&mut out, &self.hash);
    out.push('}');
    out
  }
}

/// The fork number a fork state carries.
#[must_use]
pub fn fork_number(state: u64) -> u32 {
  u32::try_from(state & 0xffff_ffff).unwrap_or(u32::MAX)
}

/// The fork vote count a fork state carries.
#[must_use]
pub fn fork_votes(state: u64) -> u32 {
  u32::try_from(state >> 32).unwrap_or(u32::MAX)
}

/// The fork state of a fork number and vote count.
#[must_use]
pub fn fork_state(number: u32, votes: u32) -> u64 {
  (u64::from(votes) << 32) | u64::from(number)
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
  fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
    let (head, rest) = self.0.split_first_chunk::<N>()?;
    self.0 = rest;
    Some(*head)
  }
}

fn items(f: &HeaderFields) -> Vec<MerkleNode> {
  let mut items = Vec::with_capacity(HEADER_FIELDS + f.adjacents.len());
  items.extend([
    tagged(tag::FORK_STATE, &f.fork_state.to_le_bytes()),
    tagged(tag::BLOCK_CREATION_TIME, &f.creation_time.to_le_bytes()),
    MerkleNode::Tree(f.parent.0),
    tagged(tag::HASH_TARGET, &f.target),
    MerkleNode::Tree(f.payload_hash.0),
    tagged(tag::CHAIN_ID, &f.chain.0.to_le_bytes()),
    tagged(tag::BLOCK_WEIGHT, &f.weight),
    tagged(tag::BLOCK_HEIGHT, &f.height.to_le_bytes()),
    tagged(tag::CHAINWEB_VERSION, &f.version.to_le_bytes()),
    tagged(tag::EPOCH_START_TIME, &f.epoch_start.to_le_bytes()),
    tagged(tag::BLOCK_NONCE, &f.nonce.to_le_bytes()),
  ]);
  items.extend(f.adjacents.iter().map(|(_, h)| MerkleNode::Tree(h.0)));
  items
}

#[cfg(test)]
mod tests {
  use super::*;

  fn hash(text: &str) -> BlockHash {
    BlockHash::parse(text).expect("32-byte base64url")
  }

  fn u256(text: &str) -> [u8; 32] {
    hash(text).0
  }

  /// Mainnet chain 0 at height 1,000,000, from Chainweb's API
  /// documentation.
  #[test]
  fn mainnet_header_hash() {
    let header = BlockHeader::new(HeaderFields {
      fork_state: 0,
      creation_time: 1_602_382_624_629_329,
      parent: hash("HaXABq1PKSKlhncJk0_Mt75_lL7NS3wI627QfXZ_85k"),
      adjacents: vec![
        (ChainId(15), hash("MItdqgHZxf7j6l0oE8X-G9-VyMbnQmZrtSniuRe_EJ8")),
        (ChainId(5), hash("Mpic85rur2MYf3zli8s8bHxTFjriFoMPTr6ZPs8sjxM")),
        (ChainId(10), hash("VBKuhU_hQmuvKlx88A5o-FH0rzNo59NsdxmOGNBQ-yc")),
      ],
      target: u256("QrcsbEm-3WjyCGAGlzIEhLEN3ZMWORoyYy8AAAAAAAA"),
      payload_hash: PayloadHash::parse("GpaWbHkHrCjRhY8hKE0qZ1WsBBaG3Y_zkFLV2sYumQA").expect("hash"),
      chain: ChainId(0),
      weight: u256("NQn4BGftuWAeAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
      height: 1_000_000,
      version: 5,
      epoch_start: 1_602_381_443_331_834,
      nonce: 13_095_611_958_898_437,
    });
    assert_eq!(header.hash().to_string(), "k0an0qEORusqQg9ZjKrxa-0Bo0-hQVYLXqWi5LHxg3k");
    assert_eq!(header.adjacent_position(ChainId(10)), Some(HEADER_FIELDS + 1));
  }

  /// Mainnet chain 0 at height 1,000,001, as Chainweb's `OpenAPI`
  /// specification shows it object-encoded (its key order is the
  /// encoder's, not the example's).
  #[test]
  fn object_encoding() {
    let header = BlockHeader::new(HeaderFields {
      fork_state: 0,
      creation_time: 1_602_382_678_045_236,
      parent: hash("k0an0qEORusqQg9ZjKrxa-0Bo0-hQVYLXqWi5LHxg3k"),
      adjacents: vec![
        (ChainId(15), hash("Kv0sz_rTANjoiJwMrdZFCJNFwdH0U_M5ouwMr3BXBfo")),
        (ChainId(5), hash("ALcxv1ZiwwQ_QX9eOBZMbzIop6n7XtveS1FqOFwyvGM")),
        (ChainId(10), hash("C76ElC60qXSJQCHePpzzJxsCYvvrqvmkoHPyZnex-4Q")),
      ],
      target: u256("QrcsbEm-3WjyCGAGlzIEhLEN3ZMWORoyYy8AAAAAAAA"),
      payload_hash: PayloadHash::parse("smUiDW9jfD_0vrdt4-fXKT_lqC90RsgEGObdp3FznFY").expect("hash"),
      chain: ChainId(0),
      weight: u256("bOkHN2JUv2AeAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
      height: 1_000_001,
      version: 5,
      epoch_start: 1_602_381_443_331_834,
      nonce: 110_239_794_631_051_275,
    });
    assert_eq!(header.hash().to_string(), "vhVa6Deh10RXLRf3L-MSQTYqaL-_IY_mi-v58MjP9R8");
    assert_eq!(
      header.to_object_json("mainnet01"),
      concat!(
        r#"{"nonce":"110239794631051275","creationTime":1602382678045236,"#,
        r#""parent":"k0an0qEORusqQg9ZjKrxa-0Bo0-hQVYLXqWi5LHxg3k","#,
        r#""adjacents":{"10":"C76ElC60qXSJQCHePpzzJxsCYvvrqvmkoHPyZnex-4Q","#,
        r#""5":"ALcxv1ZiwwQ_QX9eOBZMbzIop6n7XtveS1FqOFwyvGM","#,
        r#""15":"Kv0sz_rTANjoiJwMrdZFCJNFwdH0U_M5ouwMr3BXBfo"},"#,
        r#""target":"QrcsbEm-3WjyCGAGlzIEhLEN3ZMWORoyYy8AAAAAAAA","#,
        r#""payloadHash":"smUiDW9jfD_0vrdt4-fXKT_lqC90RsgEGObdp3FznFY","chainId":0,"#,
        r#""weight":"bOkHN2JUv2AeAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","height":1000001,"#,
        r#""chainwebVersion":"mainnet01","epochStart":1602381443331834,"featureFlags":0,"#,
        r#""hash":"vhVa6Deh10RXLRf3L-MSQTYqaL-_IY_mi-v58MjP9R8"}"#
      )
    );
  }

  const OPENAPI_HEADER: &str = "AAAAAAAAAADX5AyHgcAFAEQpcrsmQGnMLz6Zi1ym08KyEV1nlEo4jYSVT9nrB_CjAwAFAAAA4BMlW68KbggSREOGDeH_oFFoUrpZ0zX0hM0TTdYrEAYKAAAARoxLy8ECsIIWebtW8zZsH1xfRGu4NOuSlgH4cAJLFcwPAAAAsHRn1laXo2DK2_85nOH7apQyC6Vr_gEctSElqdrCC03a4wKcHiVawSuP3DULW8CnWwdh36wAF_eSBwAAAAAAAA3PRGZVm8h4aY9cMgXAQf3QbYSNDUnFxjZnr8FwcknXAAAAAIopfw9LdjBqowAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA3LgXAAAAAAAFAAAAavQWLYHABQAOBvq0L1PrvEMRggM-QGNWONZ4dclrYKoSoWfaT4j0WoBXSCjagR--";

  /// A binary header from the base64 header page in Chainweb's `OpenAPI`
  /// specification: it decodes, hashes to the hash it carries, and
  /// encodes back to the same bytes.
  #[test]
  fn binary_encoding() {
    let text = OPENAPI_HEADER;
    let bytes = decode_base64url(text.as_bytes()).expect("base64url");
    let (header, carried) = BlockHeader::decode(&bytes).expect("a header");
    assert_eq!(header.hash(), carried);
    assert_eq!(header.encode(), bytes);
    assert_eq!(header.to_json(), format!("\"{text}\""));
    assert_eq!(header.fields().adjacents.len(), 3);
    assert_eq!(bytes.len(), 318);
  }

  /// `decodeBlockHashRecord` reads the adjacent parents into a map: their
  /// order does not matter, and a chain listed again replaces its hash.
  #[test]
  fn adjacents_decode_as_a_map() {
    let bytes = decode_base64url(OPENAPI_HEADER.as_bytes()).expect("base64url");
    let decoded = BlockHeader::decode(&bytes);
    let pairs: Vec<&[u8]> = bytes[50..158].chunks(36).collect();
    let mut replaced = pairs[1].to_vec();
    replaced[4..].fill(0);
    let mut shuffled = bytes[..48].to_vec();
    shuffled.extend_from_slice(&4u16.to_le_bytes());
    for pair in [pairs[2], &replaced, pairs[1], pairs[0]] {
      shuffled.extend_from_slice(pair);
    }
    shuffled.extend_from_slice(&bytes[158..]);
    assert_eq!(BlockHeader::decode(&shuffled), decoded);
  }
}

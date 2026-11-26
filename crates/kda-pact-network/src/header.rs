//! Block headers as Chainweb hashes them: a header's hash is the root of a
//! Merkle tree over its tagged fields followed by the hashes of the
//! adjacent chains' parent headers, so a header commits to its payload, its
//! parent, and its neighbours' parents.

use std::fmt;

use kda_pact_crypto::{decode_base64url, encode_base64url};
use kda_pact_value::json::string;

use crate::graph::ChainId;
use crate::merkle::{Digest, MerkleNode, MerkleTree};

/// Chainweb's Merkle universe: the big-endian tag an input leaf starts
/// with, naming the type of what follows.
pub(crate) mod tag {
  pub(crate) const CHAIN_ID: u16 = 0x0002;
  pub(crate) const BLOCK_HEIGHT: u16 = 0x0003;
  pub(crate) const BLOCK_WEIGHT: u16 = 0x0004;
  pub(crate) const FORK_STATE: u16 = 0x0006;
  pub(crate) const BLOCK_CREATION_TIME: u16 = 0x0007;
  pub(crate) const CHAINWEB_VERSION: u16 = 0x0008;
  pub(crate) const HASH_TARGET: u16 = 0x0011;
  pub(crate) const TRANSACTION: u16 = 0x0013;
  pub(crate) const TRANSACTION_OUTPUT: u16 = 0x0014;
  pub(crate) const MINER_DATA: u16 = 0x0017;
  pub(crate) const COINBASE_OUTPUT: u16 = 0x0018;
  pub(crate) const EPOCH_START_TIME: u16 = 0x0019;
  pub(crate) const BLOCK_NONCE: u16 = 0x0020;
}

pub(crate) fn tagged(tag: u16, bytes: &[u8]) -> MerkleNode {
  let mut input = Vec::with_capacity(2 + bytes.len());
  input.extend_from_slice(&tag.to_be_bytes());
  input.extend_from_slice(bytes);
  MerkleNode::Input(input)
}

/// The hash of a block header, or of a payload, a payload's transactions
/// or outputs: a Merkle root, written as unpadded base64url.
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
pub(crate) const PARENT_POSITION: usize = 2;
pub(crate) const PAYLOAD_POSITION: usize = 4;
pub(crate) const HEADER_FIELDS: usize = 11;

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
  pub payload_hash: BlockHash,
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
  pub fn payload_hash(&self) -> BlockHash {
    self.fields.payload_hash
  }

  /// The parent header hash of an adjacent chain.
  #[must_use]
  pub fn adjacent_parent(&self, chain: ChainId) -> Option<BlockHash> {
    self.fields.adjacents.iter().find(|(c, _)| *c == chain).map(|(_, h)| *h)
  }

  /// The position of an adjacent chain's parent hash among the header
  /// tree's items.
  pub(crate) fn adjacent_position(&self, chain: ChainId) -> Option<usize> {
    self
      .fields
      .adjacents
      .iter()
      .position(|(c, _)| *c == chain)
      .map(|i| HEADER_FIELDS + i)
  }

  pub(crate) fn tree(&self) -> MerkleTree {
    MerkleTree::new(&items(&self.fields))
  }
}

impl BlockHeader {
  /// Chainweb's binary header, `encodeBlockHeader`: the fields little
  /// endian in hashing order, the adjacent parents as a count and
  /// `(chain, hash)` pairs, then the hash.
  #[must_use]
  pub fn encode(&self) -> Vec<u8> {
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
    out.extend_from_slice(&self.hash.0);
    out
  }

  /// Reads [`BlockHeader::encode`]'s bytes, with the hash they carry,
  /// which a well-formed header's fields hash to.
  #[must_use]
  pub fn decode(bytes: &[u8]) -> Option<(Self, BlockHash)> {
    let mut r = Reader(bytes);
    let fork_state = u64::from_le_bytes(r.take()?);
    let creation_time = i64::from_le_bytes(r.take()?);
    let parent = BlockHash(r.take()?);
    let count = u16::from_le_bytes(r.take()?);
    let mut adjacents = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
      adjacents.push((ChainId(u32::from_le_bytes(r.take()?)), BlockHash(r.take()?)));
    }
    let target = r.take()?;
    let payload_hash = BlockHash(r.take()?);
    let chain = ChainId(u32::from_le_bytes(r.take()?));
    let weight = r.take()?;
    let height = u64::from_le_bytes(r.take()?);
    let version = u32::from_le_bytes(r.take()?);
    let epoch_start = i64::from_le_bytes(r.take()?);
    let nonce = u64::from_le_bytes(r.take()?);
    let hash = BlockHash(r.take()?);
    if !r.0.is_empty() {
      return None;
    }
    let header = Self::new(HeaderFields {
      fork_state,
      creation_time,
      parent,
      adjacents,
      target,
      payload_hash,
      chain,
      weight,
      height,
      version,
      epoch_start,
      nonce,
    });
    Some((header, hash))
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
    for (i, (c, h)) in f.adjacents.iter().enumerate() {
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
    hash(&mut out, &f.payload_hash);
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

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
  fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
    let (head, rest) = self.0.split_first_chunk::<N>()?;
    self.0 = rest;
    Some(*head)
  }
}

/// The development network's hash target, the largest 256-bit integer
/// divided by 100,000, little endian; a block's difficulty, by which its
/// weight exceeds its parent's, is then 100,000.
#[must_use]
pub fn development_target() -> [u8; 32] {
  let mut target = [0u8; 32];
  let mut rem: u64 = 0;
  for i in (0..32).rev() {
    let cur = (rem << 8) | 0xff;
    target[i] = u8::try_from(cur / 100_000).unwrap_or(u8::MAX);
    rem = cur % 100_000;
  }
  target
}

/// The weight a block adds on the development target.
pub(crate) const DEVELOPMENT_DIFFICULTY: u64 = 100_000;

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

/// The parent hash of a chain's genesis header, which no header has:
/// untagged leaves over a marker, the version code and the chain.
#[must_use]
pub fn genesis_parent_hash(version: u32, chain: ChainId) -> BlockHash {
  BlockHash(
    MerkleTree::new(&[
      MerkleNode::Input(b"CHAINWEB_GENESIS".to_vec()),
      MerkleNode::Input(version.to_le_bytes().to_vec()),
      MerkleNode::Input(chain.0.to_le_bytes().to_vec()),
    ])
    .root(),
  )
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
      payload_hash: hash("GpaWbHkHrCjRhY8hKE0qZ1WsBBaG3Y_zkFLV2sYumQA"),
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
      payload_hash: hash("smUiDW9jfD_0vrdt4-fXKT_lqC90RsgEGObdp3FznFY"),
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
        r#""adjacents":{"5":"ALcxv1ZiwwQ_QX9eOBZMbzIop6n7XtveS1FqOFwyvGM","#,
        r#""10":"C76ElC60qXSJQCHePpzzJxsCYvvrqvmkoHPyZnex-4Q","#,
        r#""15":"Kv0sz_rTANjoiJwMrdZFCJNFwdH0U_M5ouwMr3BXBfo"},"#,
        r#""target":"QrcsbEm-3WjyCGAGlzIEhLEN3ZMWORoyYy8AAAAAAAA","#,
        r#""payloadHash":"smUiDW9jfD_0vrdt4-fXKT_lqC90RsgEGObdp3FznFY","chainId":0,"#,
        r#""weight":"bOkHN2JUv2AeAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","height":1000001,"#,
        r#""chainwebVersion":"mainnet01","epochStart":1602381443331834,"featureFlags":0,"#,
        r#""hash":"vhVa6Deh10RXLRf3L-MSQTYqaL-_IY_mi-v58MjP9R8"}"#
      )
    );
  }

  /// A binary header from the base64 header page in Chainweb's `OpenAPI`
  /// specification: it decodes, hashes to the hash it carries, and
  /// encodes back to the same bytes.
  #[test]
  fn binary_encoding() {
    let text = "AAAAAAAAAADX5AyHgcAFAEQpcrsmQGnMLz6Zi1ym08KyEV1nlEo4jYSVT9nrB_CjAwAFAAAA4BMlW68KbggSREOGDeH_oFFoUrpZ0zX0hM0TTdYrEAYKAAAARoxLy8ECsIIWebtW8zZsH1xfRGu4NOuSlgH4cAJLFcwPAAAAsHRn1laXo2DK2_85nOH7apQyC6Vr_gEctSElqdrCC03a4wKcHiVawSuP3DULW8CnWwdh36wAF_eSBwAAAAAAAA3PRGZVm8h4aY9cMgXAQf3QbYSNDUnFxjZnr8FwcknXAAAAAIopfw9LdjBqowAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA3LgXAAAAAAAFAAAAavQWLYHABQAOBvq0L1PrvEMRggM-QGNWONZ4dclrYKoSoWfaT4j0WoBXSCjagR--";
    let bytes = decode_base64url(text.as_bytes()).expect("base64url");
    let (header, carried) = BlockHeader::decode(&bytes).expect("a header");
    assert_eq!(header.hash(), carried);
    assert_eq!(header.encode(), bytes);
    assert_eq!(header.to_json(), format!("\"{text}\""));
    assert_eq!(header.fields().adjacents.len(), 3);
    assert_eq!(bytes.len(), 318);
  }

  #[test]
  fn development_target_is_a_hundred_thousandth_of_the_maximum() {
    let t = development_target();
    assert_eq!(&t[29..], &[0xa7, 0x00, 0x00][..]);
    assert_eq!(t[0], 0xa0);
  }
}

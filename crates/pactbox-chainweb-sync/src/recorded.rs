//! Blocks recorded from a node's REST API (the `record_blocks` example's
//! format), as a block source for tests and tools that work without the
//! network: `{"version": <name>, "chains": {"<id>": [{"header":
//! <base64url of the binary header>, "payload": <payload with
//! outputs>}, ...]}}`, each chain's blocks ascending.

use std::convert::Infallible;

use pactbox_chainweb_header::BlockHeader;
use pactbox_chainweb_payload::PayloadWithOutputs;
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::decode_base64url;
use pactbox_value::json::Json;

use crate::stream::{BlockSource, SourcedBlock};

pub struct Recorded {
  version: String,
  blocks: Vec<SourcedBlock>,
}

impl Recorded {
  /// Reads a recording, every header checked against the hash it carries
  /// and every payload against its own hashes.
  ///
  /// # Errors
  ///
  /// Text that is not a recording, or a header or payload that does not
  /// check.
  pub fn parse(text: &str) -> Result<Self, String> {
    let json = Json::parse(text).ok_or("not JSON")?;
    let version = json
      .get("version")
      .and_then(Json::as_str)
      .ok_or("no version")?
      .to_owned();
    let Some(Json::Object(chains)) = json.get("chains") else {
      return Err("no chains".to_owned());
    };
    let mut blocks = Vec::new();
    for recorded in chains.values() {
      for b in recorded.as_array().ok_or("a chain's blocks are not a list")? {
        let text = b
          .get("header")
          .and_then(Json::as_str)
          .ok_or("a block without a header")?;
        let bytes = decode_base64url(text.as_bytes()).map_err(|e| e.to_string())?;
        let (header, carried) = BlockHeader::decode(&bytes).ok_or("a header that does not decode")?;
        if header.hash() != carried {
          return Err(format!("header {carried} hashes to {}", header.hash()));
        }
        let payload = PayloadWithOutputs::from_json(b.get("payload").ok_or("a block without a payload")?)
          .map_err(|e| e.to_string())?;
        blocks.push((header, payload));
      }
    }
    Ok(Self { version, blocks })
  }

  #[must_use]
  pub fn version(&self) -> &str {
    &self.version
  }

  /// Every recorded block.
  #[must_use]
  pub fn all(&self) -> &[SourcedBlock] {
    &self.blocks
  }

  /// The recorded header at `height` on `chain`.
  #[must_use]
  pub fn header(&self, chain: ChainId, height: u64) -> Option<&BlockHeader> {
    self
      .blocks
      .iter()
      .map(|(h, _)| h)
      .find(|h| h.chain() == chain && h.height() == height)
  }
}

impl BlockSource for Recorded {
  type Error = Infallible;

  fn blocks(&mut self, chain: ChainId, after: u64, limit: usize) -> Result<Vec<SourcedBlock>, Infallible> {
    Ok(
      self
        .blocks
        .iter()
        .filter(|(h, _)| h.chain() == chain && h.height() > after)
        .take(limit)
        .cloned()
        .collect(),
    )
  }
}

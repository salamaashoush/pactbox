//! Bodies of the request API: `/send`, `/poll`, `/listen` and `/local`,
//! and Chainweb's `/spv` and `/spv2`.

use kda_pact_crypto::{PactHash, decode_base64url, encode_base64url};
use kda_pact_value::json::{Json, decimal_from_number, legacy_key_order};
use kda_pact_value::show;

use crate::command::{Command, decode_hash};
use crate::json::{self, At, DecodeError, Decoded, ObjectWriter, array, fail, string};
use crate::result::CommandResult;

/// The `/send` body: one or more commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmitBatch {
  pub cmds: Vec<Command>,
}

/// The `/send` response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestKeys {
  pub request_keys: Vec<PactHash>,
}

/// `/local`'s query options: how the node runs the command.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalOptions {
  /// Run the whole of `applyCmd`, gas purchase included, after Chainweb's
  /// metadata checks.
  pub preflight: bool,
  /// Skip signature checks.
  pub skip_signatures: bool,
  /// Run against the block this many below the head, as its child would
  /// see the chain; past the genesis block, against the genesis block.
  pub rewind_depth: u64,
}

/// The `/poll` request body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PollRequest {
  pub request_keys: Vec<PactHash>,
}

/// The `/listen` request body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListenRequest {
  pub listen: PactHash,
}

/// Chainweb's `/spv` request body. Both fields stay text: the node
/// answers a malformed key or chain with its own messages, not aeson's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpvRequest {
  pub request_key: String,
  pub target_chain_id: String,
}

/// Chainweb's `/spv2` request body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spv2Request {
  pub subject: SpvSubject,
  /// How many blocks the proof's block must be below the chain's highest;
  /// without it, the chain graph's diameter.
  pub minimal_proof_depth: Option<u64>,
  pub algorithm: SpvAlgorithm,
}

/// What a `/spv2` proof is of: a command's result or its events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpvSubject {
  pub kind: SpvSubjectType,
  pub chain: u32,
  /// The request key's bytes, of whatever length it decoded to.
  pub request_key: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpvSubjectType {
  Result,
  Events,
}

/// The hash a `/spv2` proof's Merkle tree is built with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpvAlgorithm {
  Sha512t256,
  Keccak256,
}

/// The `/poll` response: each known request key's result.
#[derive(Clone, Debug)]
pub struct PollResponse {
  pub results: Vec<CommandResult>,
}

/// aeson's `NonEmpty`.
fn non_empty<T>(at: At<'_>, item: impl FnMut(At<'_>) -> Decoded<T>) -> Decoded<Vec<T>> {
  match at.json {
    Json::Array(a) if a.is_empty() => fail(at.path, "parsing NonEmpty failed, unexpected empty list"),
    Json::Array(_) => at.list(item),
    j => fail(
      at.path,
      format!(
        "parsing NonEmpty failed, expected Array, but encountered {}",
        json::type_name(j)
      ),
    ),
  }
}

fn request_keys_json(keys: &[PactHash]) -> String {
  let mut out = String::new();
  let mut o = ObjectWriter::new(&mut out);
  array(o.key("requestKeys"), keys, |out, k| string(out, &k.to_text()));
  o.finish();
  out
}

impl SubmitBatch {
  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::new();
    let mut o = ObjectWriter::new(&mut out);
    array(o.key("cmds"), &self.cmds, |out, c| c.write_json(out));
    o.finish();
    out
  }

  /// # Errors
  ///
  /// aeson's error for the first field that fails.
  pub fn from_json(text: impl AsRef<[u8]>) -> Result<Self, DecodeError> {
    json::decode(text.as_ref(), |at| {
      let o = at.object("SubmitBatch")?;
      Ok(Self {
        cmds: non_empty(o.required("cmds")?.at(), Command::decode)?,
      })
    })
  }
}

impl RequestKeys {
  #[must_use]
  pub fn to_json(&self) -> String {
    request_keys_json(&self.request_keys)
  }

  /// # Errors
  ///
  /// aeson's error for the first field that fails.
  pub fn from_json(text: impl AsRef<[u8]>) -> Result<Self, DecodeError> {
    json::decode(text.as_ref(), |at| {
      let o = at.object("RequestKeys")?;
      let m = o.required("requestKeys")?;
      let request_keys = m.at().list(decode_hash)?;
      if request_keys.is_empty() {
        return fail(at.path, "Empty requestKeys");
      }
      Ok(Self { request_keys })
    })
  }
}

impl SpvRequest {
  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::new();
    let mut o = ObjectWriter::new(&mut out);
    string(o.key("requestKey"), &self.request_key);
    string(o.key("targetChainId"), &self.target_chain_id);
    o.finish();
    out
  }

  /// # Errors
  ///
  /// aeson's error for the first field that fails.
  pub fn from_json(text: impl AsRef<[u8]>) -> Result<Self, DecodeError> {
    json::decode(text.as_ref(), |at| {
      let o = at.object("SpvRequest")?;
      Ok(Self {
        request_key: o.required("requestKey")?.at().text()?.to_owned(),
        target_chain_id: o.required("targetChainId")?.at().text()?.to_owned(),
      })
    })
  }
}

impl PollRequest {
  #[must_use]
  pub fn to_json(&self) -> String {
    request_keys_json(&self.request_keys)
  }

  /// # Errors
  ///
  /// aeson's error for the first field that fails.
  pub fn from_json(text: impl AsRef<[u8]>) -> Result<Self, DecodeError> {
    json::decode(text.as_ref(), |at| {
      let o = at.object("Poll")?;
      Ok(Self {
        request_keys: non_empty(o.required("requestKeys")?.at(), decode_hash)?,
      })
    })
  }
}

impl ListenRequest {
  #[must_use]
  pub fn to_json(self) -> String {
    let mut out = String::new();
    let mut o = ObjectWriter::new(&mut out);
    string(o.key("listen"), &self.listen.to_text());
    o.finish();
    out
  }

  /// # Errors
  ///
  /// aeson's error for the first field that fails.
  pub fn from_json(text: impl AsRef<[u8]>) -> Result<Self, DecodeError> {
    json::decode(text.as_ref(), |at| {
      let o = at.object("ListenRequest")?;
      Ok(Self {
        listen: decode_hash(o.required("listen")?.at())?,
      })
    })
  }
}

impl PollResponse {
  /// Reads a `/poll` answer, an object from request key to result.
  ///
  /// # Errors
  ///
  /// Text that is not such an object, with aeson's message and path.
  pub fn from_json(text: impl AsRef<[u8]>) -> Result<Self, DecodeError> {
    json::decode(text.as_ref(), |at| match at.json {
      Json::Object(members) => members
        .iter()
        .map(|(key, json)| {
          let path = json::Path::Key(at.path, key);
          CommandResult::decode(At { json, path: &path })
        })
        .collect::<Decoded<Vec<_>>>()
        .map(|results| Self { results }),
      j => fail(
        at.path,
        format!(
          "parsing PollResponse failed, expected Object, but encountered {}",
          json::type_name(j)
        ),
      ),
    })
  }

  /// An object from request key to result, keys in the reference's legacy
  /// hash-map order.
  #[must_use]
  pub fn to_json(&self) -> String {
    let keyed: Vec<(String, &CommandResult)> = self.results.iter().map(|r| (r.req_key.to_text(), r)).collect();
    let mut out = String::new();
    let mut o = ObjectWriter::new(&mut out);
    for (k, r) in legacy_key_order(keyed) {
      r.write_json(o.key(&k));
    }
    o.finish();
    out
  }
}

/// aeson's `Word32`.
fn word32(at: At<'_>) -> Decoded<u32> {
  match at.json {
    Json::Number(n) => {
      let d = decimal_from_number(n);
      let whole = d.as_ref().map(kda_pact_num::Decimal::normalize);
      match whole
        .as_ref()
        .filter(|w| w.places() == 0)
        .and_then(|w| w.mantissa().to_i64())
      {
        Some(i) if let Ok(w) = u32::try_from(i) => Ok(w),
        _ => fail(
          at.path,
          format!(
            "parsing Word32 failed, value is either floating or will cause over or underflow {}",
            d.map(|d| show::scientific(&d)).unwrap_or_default()
          ),
        ),
      }
    },
    j => fail(
      at.path,
      format!(
        "parsing Word32 failed, expected Number, but encountered {}",
        json::type_name(j)
      ),
    ),
  }
}

/// aeson's `Natural`.
fn natural(at: At<'_>) -> Decoded<u64> {
  match at.json {
    Json::Number(n) => {
      let Some(d) = decimal_from_number(n) else {
        return fail(at.path, "parsing Natural failed, number out of range");
      };
      let whole = d.normalize();
      if whole.places() > 0 {
        return fail(
          at.path,
          format!(
            "parsing Natural failed, unexpected floating number {}",
            show::scientific(&d)
          ),
        );
      }
      if whole.mantissa().signum() < 0 {
        return fail(
          at.path,
          format!(
            "parsing Natural failed, unexpected negative number {}",
            whole.mantissa()
          ),
        );
      }
      Ok(
        whole
          .mantissa()
          .to_i64()
          .and_then(|i| u64::try_from(i).ok())
          .unwrap_or(u64::MAX),
      )
    },
    j => fail(
      at.path,
      format!(
        "parsing Natural failed, expected Number, but encountered {}",
        json::type_name(j)
      ),
    ),
  }
}

impl SpvSubjectType {
  fn decode(at: At<'_>) -> Decoded<Self> {
    match at.text_named("SpvType")? {
      "result" => Ok(Self::Result),
      "events" => Ok(Self::Events),
      t => fail(at.path, format!("unrecognized SPV Subject type: {t}")),
    }
  }
}

impl SpvAlgorithm {
  fn decode(at: At<'_>) -> Decoded<Self> {
    match at.text_named("SpvAlgorithm")? {
      "SHA512t_256" => Ok(Self::Sha512t256),
      "Keccak_256" => Ok(Self::Keccak256),
      t => fail(at.path, format!("unrecognized SPV algorithm: {t}")),
    }
  }
}

impl Spv2Request {
  /// # Errors
  ///
  /// aeson's error for the first field that fails.
  pub fn from_json(text: impl AsRef<[u8]>) -> Result<Self, DecodeError> {
    json::decode(text.as_ref(), |at| {
      let o = at.object("Spv2Request")?;
      let subject = {
        let member = o.required("subjectIdentifier")?;
        let s = member.at().object("SpvSubjectIdentifier")?;
        let kind = SpvSubjectType::decode(s.required("type")?.at())?;
        let chain = word32(s.required("chain")?.at())?;
        let key = s.required("requestKey")?;
        let text = key.at().text_named("Hash")?;
        let request_key = match decode_base64url(text.as_bytes()) {
          Ok(bytes) => bytes,
          Err(e) => return fail(&key.path, format!("Base64URL decode failed: {e}")),
        };
        SpvSubject {
          kind,
          chain,
          request_key,
        }
      };
      let minimal_proof_depth = o.optional("minimalProofDepth").map(|m| natural(m.at())).transpose()?;
      let algorithm = SpvAlgorithm::decode(o.required("algorithm")?.at())?;
      Ok(Self {
        subject,
        minimal_proof_depth,
        algorithm,
      })
    })
  }

  /// Haskell's derived `show`, which Chainweb puts in the text refusing an
  /// algorithm.
  #[must_use]
  pub fn show(&self) -> String {
    let mut out = String::new();
    let subject = |out: &mut String| {
      show::record(
        out,
        0,
        "SpvSubjectIdentifier",
        &[
          ("_spvSubjectIdType", &|out| {
            out.push_str(match self.subject.kind {
              SpvSubjectType::Result => "SpvSubjectResult",
              SpvSubjectType::Events => "SpvSubjectEvents",
            });
          }),
          ("_spvSubjectIdChain", &|out| {
            out.push_str("ChainId ");
            out.push_str(&self.subject.chain.to_string());
          }),
          ("_spvSubjectIdReqKey", &|out| {
            show::text(out, &encode_base64url(&self.subject.request_key));
          }),
        ],
      );
    };
    show::record(
      &mut out,
      0,
      "Spv2Request",
      &[
        ("_spv2ReqSubjectIdentifier", &subject),
        ("_spv2ReqMinimalProofDepth", &|out| {
          show::maybe(out, 0, self.minimal_proof_depth, |out, d| out.push_str(&d.to_string()));
        }),
        ("_spv2ReqAlgorithm", &|out| {
          out.push_str(match self.algorithm {
            SpvAlgorithm::Sha512t256 => "SpvSHA512t_256",
            SpvAlgorithm::Keccak256 => "SpvKeccak_256",
          });
        }),
      ],
    );
    out
  }
}

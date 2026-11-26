//! Bodies of the request API: `/send`, `/poll`, `/listen` and `/local`.

use kda_pact_crypto::PactHash;
use kda_pact_value::json::{Json, legacy_key_order};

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

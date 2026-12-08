//! Kadena's Stratum messages, as chainweb-mining-client reads and writes
//! them: JSON-RPC objects, one per line.
//!
//! Requests are `mining.subscribe` (`["agent", null]`, `["agent"]` or
//! `[]`), `mining.authorize` (`["user", "password"]`) and `mining.submit`
//! (`["user.worker", "job id", "nonce2"]`). Responses carry `result`,
//! `error` and `id` in that order; notifications (`mining.set_target`,
//! `mining.notify`) carry `method`, `params` and a null `id`. An error is
//! `[code, message, data]`.
//!
//! Numbers travel as hex text without padding: job ids (64-bit, so the
//! first job, -1, is `ffffffffffffffff`), the session's nonce prefix and
//! a share's nonce suffix. The nonce is the suffix shifted above the
//! prefix, so in the header's little-endian bytes the prefix comes first.
//! Targets are 64 hex digits, most significant first; work is the header
//! bytes in hex.

use std::fmt::Write;

use pactbox_chainweb_header::Work;
use pactbox_chainweb_version::HashTarget;
use pactbox_value::json::{Json, string};

use crate::target::hex_be;

/// Bytes of the nonce the server assigns each session.
pub const NONCE1_SIZE: u32 = 2;
/// Bytes of the nonce a session's miner searches.
pub const NONCE2_SIZE: u32 = 8 - NONCE1_SIZE;

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
  Subscribe {
    id: Json,
    agent: String,
  },
  Authorize {
    id: Json,
    user: String,
    password: String,
  },
  Submit {
    id: Json,
    user: String,
    /// What follows the user's first `.`, the dot included.
    worker: String,
    job: i64,
    nonce2: u64,
  },
}

/// Reads a request; the error is why it is not one.
///
/// # Errors
///
/// A message that is not a request this server knows.
pub fn parse_request(json: &Json) -> Result<Request, String> {
  let Json::Object(o) = json else {
    return Err("expected Object".to_owned());
  };
  let id = o.get("id").ok_or("key \"id\" not found")?.clone();
  let method = o
    .get("method")
    .and_then(Json::as_str)
    .ok_or("key \"method\" not found")?;
  let params = o.get("params").ok_or("key \"params\" not found")?;
  let items = params.as_array().ok_or("expected Array")?;
  let text = |j: &Json| j.as_str().map(str::to_owned);
  match method {
    "mining.subscribe" => {
      let agent = match items {
        [a, Json::Null] | [a] => text(a).ok_or("mining.subscribe: expected Text")?,
        [] => "unknown".to_owned(),
        _ => return Err("mining.subscribe: expected an agent".to_owned()),
      };
      Ok(Request::Subscribe { id, agent })
    },
    "mining.authorize" => match items {
      [u, p] => Ok(Request::Authorize {
        id,
        user: text(u).ok_or("mining.authorize: expected Text")?,
        password: text(p).ok_or("mining.authorize: expected Text")?,
      }),
      _ => Err("mining.authorize: expected a user and a password".to_owned()),
    },
    "mining.submit" => match items {
      [uw, j, n] => {
        let uw = text(uw).ok_or("mining.submit: expected Text")?;
        let (user, worker) = uw.split_at(uw.find('.').unwrap_or(uw.len()));
        let job = j.as_str().and_then(hex).ok_or("mining.submit: expected a hex job id")?;
        let nonce2 = n.as_str().and_then(hex).ok_or("mining.submit: expected a hex nonce")?;
        if nonce2 >> (8 * NONCE2_SIZE) != 0 {
          return Err(format!(
            "Nonce with invalid size (expected size NonceSize {NONCE2_SIZE}): {nonce2:x}"
          ));
        }
        Ok(Request::Submit {
          id,
          user: user.to_owned(),
          worker: worker.to_owned(),
          job: i64::from_ne_bytes(job.to_ne_bytes()),
          nonce2,
        })
      },
      _ => Err("mining.submit: expected three parameters".to_owned()),
    },
    m => Err(format!("unknown message type {m}")),
  }
}

/// Hex digits, an optional `0x` first, wrapping past 64 bits as Haskell's
/// `hexadecimal` does into a fixed-size integer.
fn hex(text: &str) -> Option<u64> {
  let digits = text
    .strip_prefix("0x")
    .or_else(|| text.strip_prefix("0X"))
    .unwrap_or(text);
  if digits.is_empty() {
    return None;
  }
  digits.chars().try_fold(0u64, |n, c| {
    Some(n.wrapping_mul(16).wrapping_add(u64::from(c.to_digit(16)?)))
  })
}

/// A number as Stratum's hex.
#[must_use]
pub fn hex_number(n: u64) -> String {
  format!("{n:x}")
}

/// A job id as Stratum's hex: its 64 bits.
#[must_use]
pub fn hex_job(id: i64) -> String {
  hex_number(u64::from_ne_bytes(id.to_ne_bytes()))
}

/// The nonce of a share: the session's prefix below the miner's suffix.
#[must_use]
pub fn compose_nonce(nonce1: u64, nonce2: u64) -> u64 {
  (nonce2 << (8 * NONCE1_SIZE)) | nonce1
}

fn response(id: &Json, result: &str, error: &str) -> String {
  let mut out = format!("{{\"result\":{result},\"error\":{error},\"id\":");
  out.push_str(&id.encode());
  out.push('}');
  out
}

#[must_use]
pub fn subscribed(id: &Json, nonce1: u64) -> String {
  let mut result = String::from("[null,");
  string(&mut result, &hex_number(nonce1));
  let _ = write!(result, ",{NONCE2_SIZE}]");
  response(id, &result, "null")
}

#[must_use]
pub fn authorized(id: &Json) -> String {
  response(id, "[]", "null")
}

#[must_use]
pub fn submitted(id: &Json, accepted: bool) -> String {
  response(id, if accepted { "true" } else { "false" }, "null")
}

#[must_use]
pub fn submit_refused(id: &Json, code: i64, message: &str) -> String {
  response(id, "null", &error(code, message, &Json::Null))
}

/// `[code, message, data]`.
#[must_use]
pub fn error(code: i64, message: &str, data: &Json) -> String {
  let mut out = format!("[{code},");
  string(&mut out, message);
  out.push(',');
  out.push_str(&data.encode());
  out.push(']');
  out
}

#[must_use]
pub fn set_target(target: &HashTarget) -> String {
  format!(
    "{{\"method\":\"mining.set_target\",\"params\":[\"{}\"],\"id\":null}}",
    hex_be(target)
  )
}

#[must_use]
pub fn notify(job: i64, work: &Work) -> String {
  let mut hex = String::with_capacity(work.as_bytes().len() * 2);
  for b in work.as_bytes() {
    let _ = write!(hex, "{b:02x}");
  }
  format!(
    "{{\"method\":\"mining.notify\",\"params\":[\"{}\",\"{hex}\",true],\"id\":null}}",
    hex_job(job)
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  fn request(text: &str) -> Result<Request, String> {
    parse_request(&Json::parse(text).expect("json"))
  }

  #[test]
  fn requests_as_miners_send_them() {
    assert_eq!(
      request(r#"{"id":1,"method":"mining.subscribe","params":["kdaminer-v1.0.0",null]}"#),
      Ok(Request::Subscribe {
        id: Json::Number("1".to_owned()),
        agent: "kdaminer-v1.0.0".to_owned()
      })
    );
    assert!(matches!(
      request(r#"{"id":1,"method":"mining.subscribe","params":["BM-K1"]}"#),
      Ok(Request::Subscribe { agent, .. }) if agent == "BM-K1"
    ));
    assert!(matches!(
      request(r#"{"id":"a","method":"mining.subscribe","params":[]}"#),
      Ok(Request::Subscribe { agent, .. }) if agent == "unknown"
    ));
    assert_eq!(
      request(r#"{"id":102,"method":"mining.submit","params":["9007.worker1","ffffffffffffffff","6789abcdef"]}"#),
      Ok(Request::Submit {
        id: Json::Number("102".to_owned()),
        user: "9007".to_owned(),
        worker: ".worker1".to_owned(),
        job: -1,
        nonce2: 0x67_89ab_cdef,
      })
    );
    assert!(request(r#"{"id":3,"method":"mining.submit","params":["u","1","1000000000000"]}"#).is_err());
    assert!(request(r#"{"id":3,"method":"mining.extranonce","params":[]}"#).is_err());
  }

  #[test]
  fn responses_and_notifications() {
    let id = Json::Number("2".to_owned());
    assert_eq!(
      subscribed(&id, 0x09e8),
      r#"{"result":[null,"9e8",6],"error":null,"id":2}"#
    );
    assert_eq!(authorized(&id), r#"{"result":[],"error":null,"id":2}"#);
    assert_eq!(submitted(&id, false), r#"{"result":false,"error":null,"id":2}"#);
    assert_eq!(
      submit_refused(&id, 31, "invalid nonce"),
      r#"{"result":null,"error":[31,"invalid nonce",null],"id":2}"#
    );
    let mut t = [0u8; 32];
    t[27] = 0x3f;
    assert_eq!(
      set_target(&t),
      format!(
        r#"{{"method":"mining.set_target","params":["000000003f{}"],"id":null}}"#,
        "0".repeat(54)
      )
    );
    assert_eq!(hex_job(-1), "ffffffffffffffff");
    assert_eq!(compose_nonce(0x09e8, 0x67_89ab_cdef), 0x0067_89ab_cdef_09e8);
  }
}

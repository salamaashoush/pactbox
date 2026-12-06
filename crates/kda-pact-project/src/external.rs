//! External signers (`docs/plans/project-and-deploy.md` section 4.6): a
//! program holding a key, spoken to over its standard input and output in
//! JSON lines, as Cargo speaks to credential providers. It is started with
//! the single argument `--pact-signer` and:
//!
//! 1. writes a hello naming the protocol versions it speaks,
//!    `{"v":[1]}`;
//! 2. reads one request, `{"v":1,"op":"sign","public":"<key>",
//!    "hash":"<base64url>","payload":"<command JSON>"}`, which carries the
//!    whole payload so the signer can recompute the hash and show what it
//!    signs; the key is as a keyset holds it, hex for Ed25519 and `q` and
//!    hex for SLH-DSA;
//! 3. answers `{"ok":{"sig":"<signature>"}}`, the signature as a command
//!    carries it (hex for Ed25519, unpadded base64url for SLH-DSA), or
//!    `{"err":{"message":"..."}}`, and exits.
//!
//! Hardware wallets, cloud KMS and remote signing services are such
//! programs, so their dependencies stay out of `pact`.

use std::io::{BufRead, Write};
#[cfg(feature = "node")]
use std::process::{Command, Stdio};

#[cfg(feature = "node")]
use kda_pact_api::{SigSchemes, Signer, UserSig, verify_user_sig};
use kda_pact_crypto::PactHash;
use kda_pact_value::json::Json;

/// The protocol version this side speaks.
pub const PROTOCOL: u32 = 1;

/// A sign request, as a signer program reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignRequest {
  pub public: String,
  pub hash: PactHash,
  pub payload: String,
}

fn line(json: &Json) -> String {
  let mut text = json.encode();
  text.push('\n');
  text
}

/// Has `program` sign `hash` with the key `public`; the signature, checked
/// against the hash before it is returned.
#[cfg(feature = "node")]
///
/// # Errors
///
/// The program not starting, not speaking version 1, refusing, or
/// answering with a signature that does not verify.
pub fn sign(program: &str, request: &SignRequest) -> Result<String, String> {
  let fail = |e: std::io::Error| format!("{program}: {e}");
  let mut child = Command::new(program)
    .arg("--pact-signer")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .spawn()
    .map_err(fail)?;
  let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
    return Err(format!("{program}: no standard input or output"));
  };
  let mut output = std::io::BufReader::new(output);
  let answer = converse(&mut output, &mut input, request).map_err(|e| format!("{program}: {e}"));
  drop(input);
  let _ = child.wait();
  let sig = answer?;
  let signer = Signer::for_keyset_key(&request.public, Vec::new());
  let read = UserSig::parse_post_quantum(&sig).ok_or_else(|| format!("{program}: not a signature: {sig}"))?;
  if let Err(e) = verify_user_sig(&request.hash, &read, &signer, SigSchemes::PostQuantum) {
    return Err(format!(
      "{program}: the signature does not verify for {}: {e}",
      request.public
    ));
  }
  Ok(sig)
}

/// The client's side of one exchange: the hello, the request, the answer.
///
/// # Errors
///
/// A broken stream, another protocol version, malformed lines, or a
/// refusal with its message.
pub fn converse(output: &mut impl BufRead, input: &mut impl Write, request: &SignRequest) -> Result<String, String> {
  let hello = read_line(output)?;
  let speaks = hello
    .get("v")
    .and_then(Json::as_array)
    .is_some_and(|vs| vs.iter().any(|v| *v == Json::Number(PROTOCOL.to_string())));
  if !speaks {
    return Err(format!("does not speak protocol version {PROTOCOL}"));
  }
  let text = |s: &str| Json::String(s.to_owned());
  let message = Json::object([
    ("v", Json::Number(PROTOCOL.to_string())),
    ("op", text("sign")),
    ("public", text(&request.public)),
    ("hash", text(&request.hash.to_text())),
    ("payload", text(&request.payload)),
  ]);
  input
    .write_all(line(&message).as_bytes())
    .and_then(|()| input.flush())
    .map_err(|e| e.to_string())?;
  let answer = read_line(output)?;
  if let Some(sig) = answer.get("ok").and_then(|o| o.get("sig")).and_then(Json::as_str) {
    return Ok(sig.to_owned());
  }
  match answer.get("err").and_then(|e| e.get("message")).and_then(Json::as_str) {
    Some(message) => Err(format!("refused: {message}")),
    None => Err("answered neither ok nor err".to_owned()),
  }
}

fn read_line(output: &mut impl BufRead) -> Result<Json, String> {
  let mut text = String::new();
  output.read_line(&mut text).map_err(|e| e.to_string())?;
  if text.is_empty() {
    return Err("closed its output".to_owned());
  }
  Json::parse(text.trim()).ok_or_else(|| format!("wrote a line that is not JSON: {}", text.trim()))
}

/// The signer's side of one exchange: writes the hello, reads a request,
/// and answers with what `sign` returns, a hex signature or a refusal.
///
/// # Errors
///
/// A broken stream or a malformed request, after answering with the
/// refusal where the stream still works.
pub fn serve(
  input: &mut impl BufRead,
  output: &mut impl Write,
  sign: impl FnOnce(&SignRequest) -> Result<String, String>,
) -> Result<(), String> {
  let write = |output: &mut dyn Write, json: &Json| {
    output
      .write_all(line(json).as_bytes())
      .and_then(|()| output.flush())
      .map_err(|e| e.to_string())
  };
  write(
    output,
    &Json::object([("v", Json::Array(vec![Json::Number(PROTOCOL.to_string())]))]),
  )?;
  let request = read_line(input)?;
  let field = |k: &str| request.get(k).and_then(Json::as_str).map(str::to_owned);
  let parsed = match (field("op").as_deref(), field("public"), field("hash"), field("payload")) {
    (Some("sign"), Some(public), Some(hash), Some(payload)) => PactHash::parse(&hash)
      .map(|hash| SignRequest { public, hash, payload })
      .ok_or_else(|| "a malformed hash".to_owned()),
    _ => Err("not a sign request".to_owned()),
  };
  let answer = parsed.and_then(|r| {
    if PactHash::of(r.payload.as_bytes()) == r.hash {
      sign(&r)
    } else {
      Err("the hash is not the payload's".to_owned())
    }
  });
  let json = match &answer {
    Ok(sig) => Json::object([("ok", Json::object([("sig", Json::String(sig.clone()))]))]),
    Err(message) => Json::object([("err", Json::object([("message", Json::String(message.clone()))]))]),
  };
  write(output, &json)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_exchange_signs_what_was_sent() {
    let payload = "{\"cmd\":1}".to_owned();
    let request = SignRequest {
      public: "ab".to_owned(),
      hash: PactHash::of(payload.as_bytes()),
      payload,
    };
    let mut from_signer = Vec::new();
    let to_signer = {
      let mut client_out = Vec::new();
      let mut hello = std::io::Cursor::new(b"{\"v\":[1]}\n{\"ok\":{\"sig\":\"cd\"}}\n".to_vec());
      assert_eq!(converse(&mut hello, &mut client_out, &request), Ok("cd".to_owned()));
      client_out
    };
    let mut requests = std::io::Cursor::new(to_signer);
    serve(&mut requests, &mut from_signer, |r| {
      assert_eq!(r, &request);
      Ok("cd".to_owned())
    })
    .unwrap();
    assert_eq!(
      String::from_utf8(from_signer).unwrap(),
      "{\"v\":[1]}\n{\"ok\":{\"sig\":\"cd\"}}\n"
    );
  }

  #[test]
  fn a_signer_refuses_a_hash_that_is_not_the_payloads() {
    let mut input =
      std::io::Cursor::new(b"{\"v\":1,\"op\":\"sign\",\"public\":\"ab\",\"hash\":\"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\",\"payload\":\"x\"}\n".to_vec());
    let mut output = Vec::new();
    serve(&mut input, &mut output, |_| Ok("never".to_owned())).unwrap();
    assert!(
      String::from_utf8(output)
        .unwrap()
        .ends_with("{\"err\":{\"message\":\"the hash is not the payload's\"}}\n")
    );
  }
}

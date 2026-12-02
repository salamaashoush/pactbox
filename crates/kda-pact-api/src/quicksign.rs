//! Quicksign (KIP-15), the signing request every maintained wallet
//! speaks: commands a wallet did not build, sent for signatures, and its
//! answer read back. Nothing a wallet answers is trusted: each answer must
//! carry the text that was asked for, may sign only for keys that were
//! asked for, and every signature is verified against its signer before it
//! is kept. Outcome hashes are ignored; the hash is the one computed from
//! the text.

use std::fmt;

use kda_pact_value::json::{Json, string};

use crate::SigData;

/// How a wallet spells the request's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuicksignDialect {
  /// KIP-15's `commandSigDatas`: Ecko and `WalletConnect`.
  Kip15,
  /// `cmdSigDatas`: Chainweaver's signing server.
  Chainweaver,
}

/// What the wallet did with one command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuicksignOutcome {
  /// The command with the signatures the wallet added.
  Signed(SigData),
  /// The wallet declined this command, with its reason.
  Failure(String),
  /// The wallet holds none of the command's keys.
  NoSig,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuicksignError {
  /// The wallet refused the whole request.
  Rejected(Option<String>),
  /// The wallet was sent no commands.
  EmptyList,
  /// Another error the wallet reported.
  Wallet(String),
  /// An answer that is not quicksign's.
  Malformed(String),
  /// An answer for other text, another number of commands, or a key that
  /// was not asked for.
  Mismatch(String),
  /// A signature that does not verify, naming its key.
  Signature(String),
}

impl fmt::Display for QuicksignError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Rejected(None) => write!(f, "the wallet rejected the request"),
      Self::Rejected(Some(m)) => write!(f, "the wallet rejected the request: {m}"),
      Self::EmptyList => write!(f, "the wallet was sent no commands"),
      Self::Wallet(m) => write!(f, "the wallet failed: {m}"),
      Self::Malformed(m) => write!(f, "not a quicksign answer: {m}"),
      Self::Mismatch(m) => write!(f, "the wallet answered for something else: {m}"),
      Self::Signature(m) => write!(f, "a signature does not verify: {m}"),
    }
  }
}

impl std::error::Error for QuicksignError {}

/// The request body asking for every missing signature of `commands`,
/// each of which carries its payload text.
///
/// # Errors
///
/// Signature data without its payload.
pub fn quicksign_request(commands: &[SigData], dialect: QuicksignDialect) -> Result<String, String> {
  let mut out = String::from("{");
  string(
    &mut out,
    match dialect {
      QuicksignDialect::Kip15 => "commandSigDatas",
      QuicksignDialect::Chainweaver => "cmdSigDatas",
    },
  );
  out.push_str(":[");
  for (i, c) in commands.iter().enumerate() {
    let cmd = c.cmd.as_ref().ok_or("signature data without its payload")?;
    if i > 0 {
      out.push(',');
    }
    out.push_str("{\"cmd\":");
    string(&mut out, cmd);
    out.push_str(",\"sigs\":[");
    for (j, (key, sig)) in c.sigs.iter().enumerate() {
      if j > 0 {
        out.push(',');
      }
      out.push_str("{\"pubKey\":");
      string(&mut out, key);
      out.push_str(",\"sig\":");
      match sig {
        Some(s) => string(&mut out, s),
        None => out.push_str("null"),
      }
      out.push('}');
    }
    out.push_str("]}");
  }
  out.push_str("]}");
  Ok(out)
}

/// The wallet's answer `text` to a request for `asked`, one outcome per
/// command in order: `{"responses": [...]}`, Ecko's older
/// `{"quickSignData": [...]}`, or `{"error": ...}`.
///
/// # Errors
///
/// The wallet's own error, an answer that is not quicksign's or does not
/// match what was asked, or a signature that does not verify.
pub fn quicksign_response(asked: &[SigData], text: &str) -> Result<Vec<QuicksignOutcome>, QuicksignError> {
  let malformed = |m: &str| QuicksignError::Malformed(m.to_owned());
  let json = Json::parse(text).ok_or_else(|| malformed("not JSON"))?;
  if let Some(error) = json.get_opt("error") {
    return Err(wallet_error(error));
  }
  let responses = json
    .get("responses")
    .or_else(|| json.get("quickSignData"))
    .and_then(Json::as_array)
    .ok_or_else(|| malformed("no responses"))?;
  if responses.len() != asked.len() {
    return Err(QuicksignError::Mismatch(format!(
      "{} answers to {} commands",
      responses.len(),
      asked.len()
    )));
  }
  responses
    .iter()
    .zip(asked)
    .enumerate()
    .map(|(i, (r, a))| outcome(i, r, a))
    .collect()
}

fn wallet_error(error: &Json) -> QuicksignError {
  let msg = error.get_opt("msg").and_then(Json::as_str).map(str::to_owned);
  match (error.as_str(), error.get("type").and_then(Json::as_str)) {
    (Some(text), _) => QuicksignError::Wallet(text.to_owned()),
    (None, Some("reject")) => QuicksignError::Rejected(msg),
    (None, Some("emptyList")) => QuicksignError::EmptyList,
    _ => QuicksignError::Wallet(msg.unwrap_or_else(|| error.encode())),
  }
}

fn outcome(i: usize, response: &Json, asked: &SigData) -> Result<QuicksignOutcome, QuicksignError> {
  let malformed = |m: &str| QuicksignError::Malformed(format!("answer {i}: {m}"));
  let outcome = response.get("outcome").ok_or_else(|| malformed("no outcome"))?;
  match outcome.get("result").and_then(Json::as_str) {
    Some("success") => {},
    Some("failure") => {
      let msg = outcome.get_opt("msg").and_then(Json::as_str).unwrap_or_default();
      return Ok(QuicksignOutcome::Failure(msg.to_owned()));
    },
    Some("noSig") => return Ok(QuicksignOutcome::NoSig),
    _ => return Err(malformed("an outcome other than success, failure or noSig")),
  }
  let data = response
    .get("commandSigData")
    .ok_or_else(|| malformed("no commandSigData"))?;
  let cmd = data
    .get("cmd")
    .and_then(Json::as_str)
    .ok_or_else(|| malformed("no cmd"))?;
  if asked.cmd.as_deref() != Some(cmd) {
    return Err(QuicksignError::Mismatch(format!("answer {i} carries other text")));
  }
  let mut signed = asked.clone();
  let mut added = 0usize;
  for sig in data
    .get("sigs")
    .and_then(Json::as_array)
    .ok_or_else(|| malformed("no sigs"))?
  {
    let key = sig
      .get("pubKey")
      .and_then(Json::as_str)
      .ok_or_else(|| malformed("a sig without pubKey"))?;
    if !asked.sigs.iter().any(|(k, _)| k == key) {
      return Err(QuicksignError::Mismatch(format!(
        "answer {i} signs for {key}, which was not asked"
      )));
    }
    match sig.get_opt("sig") {
      None | Some(Json::Null) => {},
      Some(Json::String(text)) => {
        signed.add_signature(key, text).map_err(QuicksignError::Signature)?;
        added += 1;
      },
      Some(_) => return Err(malformed("signature is not a string")),
    }
  }
  if added == 0 {
    return Err(malformed("success outcome added no signatures"));
  }
  Ok(QuicksignOutcome::Signed(signed))
}

#[cfg(test)]
mod tests {
  use std::fmt::Write as _;

  use kda_pact_crypto::{ed25519_public_key, ed25519_sign, encode_base16};

  use super::{QuicksignDialect, QuicksignError, QuicksignOutcome, quicksign_request, quicksign_response};
  use crate::{ExecMsg, PactRpc, Payload, PublicMeta, SigData, Signer};

  const SECRET: [u8; 32] = [7; 32];

  fn unsigned() -> (SigData, String) {
    let public = encode_base16(&ed25519_public_key(&SECRET));
    let payload = Payload {
      rpc: PactRpc::Exec(ExecMsg {
        code: "(+ 1 2)".to_owned(),
        data: kda_pact_value::PactValue::Unit,
      }),
      nonce: "n".to_owned(),
      meta: PublicMeta::default(),
      signers: vec![Signer {
        scheme: None,
        pub_key: public.clone(),
        address: None,
        clist: Vec::new(),
      }],
      verifiers: None,
      network_id: Some("testnet06".to_owned()),
    };
    (SigData::unsigned(payload.to_json()).unwrap(), public)
  }

  fn answer(cmd: &str, key: &str, sig: &str) -> String {
    let mut a = String::from("{\"responses\":[{\"commandSigData\":{\"cmd\":");
    kda_pact_value::json::string(&mut a, cmd);
    let _ = write!(
      a,
      ",\"sigs\":[{{\"pubKey\":\"{key}\",\"sig\":\"{sig}\"}}]}},\"outcome\":{{\"result\":\"success\",\"hash\":\"ignored\"}}}}]}}"
    );
    a
  }

  #[test]
  fn requests_in_both_spellings() {
    let (c, key) = unsigned();
    let kip = quicksign_request(std::slice::from_ref(&c), QuicksignDialect::Kip15).unwrap();
    assert!(kip.starts_with("{\"commandSigDatas\":[{\"cmd\":\"{"), "{kip}");
    assert!(
      kip.ends_with(&format!(",\"sigs\":[{{\"pubKey\":\"{key}\",\"sig\":null}}]}}]}}")),
      "{kip}"
    );
    let cw = quicksign_request(&[c], QuicksignDialect::Chainweaver).unwrap();
    assert!(cw.starts_with("{\"cmdSigDatas\":["));
  }

  #[test]
  fn signatures_are_verified_before_they_are_kept() {
    let (c, key) = unsigned();
    let cmd = c.cmd.clone().unwrap();
    let good = encode_base16(&ed25519_sign(&SECRET, c.hash.as_bytes()));
    let outcomes = quicksign_response(std::slice::from_ref(&c), &answer(&cmd, &key, &good)).unwrap();
    let [QuicksignOutcome::Signed(signed)] = outcomes.as_slice() else {
      panic!("{outcomes:?}");
    };
    assert!(signed.is_signed());
    assert!(signed.command().is_ok());

    let bad = encode_base16(&ed25519_sign(&[8; 32], c.hash.as_bytes()));
    assert!(matches!(
      quicksign_response(std::slice::from_ref(&c), &answer(&cmd, &key, &bad)),
      Err(QuicksignError::Signature(m)) if m.starts_with(&key)
    ));
    assert!(matches!(
      quicksign_response(
        std::slice::from_ref(&c),
        &answer(&cmd.replace("(+ 1 2)", "(+ 1 3)"), &key, &good)
      ),
      Err(QuicksignError::Mismatch(_))
    ));
    assert!(matches!(
      quicksign_response(std::slice::from_ref(&c), &answer(&cmd, "ab", &good)),
      Err(QuicksignError::Mismatch(_))
    ));
  }

  #[test]
  fn wallet_errors_and_outcomes_are_read() {
    let (c, _) = unsigned();
    let one = std::slice::from_ref(&c);
    assert_eq!(
      quicksign_response(one, r#"{"error":{"type":"reject"}}"#),
      Err(QuicksignError::Rejected(None))
    );
    assert_eq!(
      quicksign_response(&[], r#"{"error":{"type":"emptyList"}}"#),
      Err(QuicksignError::EmptyList)
    );
    assert_eq!(
      quicksign_response(
        one,
        r#"{"status":"success","quickSignData":[{"outcome":{"result":"noSig"}}]}"#
      ),
      Ok(vec![QuicksignOutcome::NoSig])
    );
    assert_eq!(
      quicksign_response(
        one,
        r#"{"responses":[{"outcome":{"result":"failure","msg":"declined"}}]}"#
      ),
      Ok(vec![QuicksignOutcome::Failure("declined".to_owned())])
    );
    let mut empty_sig = String::from(r#"{"responses":[{"commandSigData":{"cmd":"#);
    kda_pact_value::json::string(&mut empty_sig, c.cmd.as_deref().unwrap());
    let _ = write!(
      empty_sig,
      r#","sigs":[{{"pubKey":"{}","sig":null}}]}},"outcome":{{"result":"success","hash":"h"}}}}]}}"#,
      c.sigs[0].0
    );
    assert!(matches!(
      quicksign_response(one, &empty_sig),
      Err(QuicksignError::Malformed(_))
    ));
  }
}

//! Node ids and cursors. A node id is the reference's: standard base64,
//! padded, of `Type:payload`, the payload a JSON list of strings for most
//! types (`Transaction:["<block hash>","<request key>"]`) and bare for
//! `Block` and `NonFungibleAccount`. A cursor is base64 of a row's key,
//! `<a>:<b>`, which clients pass back unread.

use async_graphql::ID;
use kda_pact_crypto::{decode_base64, encode_base64};
use kda_pact_value::json::{Json, string};

use crate::read::Key;

pub(crate) fn id(kind: &str, payload: &str) -> ID {
  ID(encode_base64(format!("{kind}:{payload}").as_bytes()))
}

/// `["a","b",...]` as the reference interpolates it: each part quoted,
/// with JSON's escapes.
pub(crate) fn list(parts: &[&str]) -> String {
  let mut out = String::from("[");
  for (i, p) in parts.iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    string(&mut out, p);
  }
  out.push(']');
  out
}

/// A decoded node id: its type and its payload, the parts of a list or
/// the bare text.
pub(crate) fn parse(id: &str) -> Option<(String, Vec<String>)> {
  let text = String::from_utf8(decode_base64(id.as_bytes()).ok()?).ok()?;
  let (kind, payload) = text.split_once(':')?;
  if matches!(kind, "Block" | "NonFungibleAccount") {
    return Some((kind.to_owned(), vec![payload.to_owned()]));
  }
  let json = Json::parse(payload)?;
  let parts = match &json {
    Json::Array(items) => items
      .iter()
      .map(|i| match i {
        Json::String(s) | Json::Number(s) => Some(s.clone()),
        _ => None,
      })
      .collect::<Option<Vec<_>>>()?,
    _ => return None,
  };
  Some((kind.to_owned(), parts))
}

pub(crate) fn cursor(key: Key) -> String {
  encode_base64(format!("{}:{}", key.0, key.1).as_bytes())
}

pub(crate) fn key(cursor: &str) -> Option<Key> {
  let text = String::from_utf8(decode_base64(cursor.as_bytes()).ok()?).ok()?;
  let (a, b) = text.split_once(':')?;
  Some(Key(a.parse().ok()?, b.parse().ok()?))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn ids_and_cursors() {
    let tx = id("Transaction", &list(&["abc", "def"]));
    assert_eq!(tx.0, encode_base64(br#"Transaction:["abc","def"]"#));
    assert_eq!(
      parse(&tx.0),
      Some(("Transaction".to_owned(), vec!["abc".to_owned(), "def".to_owned()]))
    );
    let block = id("Block", "xyz");
    assert_eq!(parse(&block.0), Some(("Block".to_owned(), vec!["xyz".to_owned()])));
    // As the explorer writes it, with a space after the comma.
    let account = encode_base64(br#"FungibleAccount:["coin", "k:abc"]"#);
    assert_eq!(
      parse(&account).map(|(_, p)| p),
      Some(vec!["coin".to_owned(), "k:abc".to_owned()])
    );
    assert_eq!(key(&cursor(Key(17, 3))), Some(Key(17, 3)));
    assert_eq!(key("not base64!"), None);
  }
}

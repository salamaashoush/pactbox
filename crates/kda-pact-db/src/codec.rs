//! The stored forms of the system domains whose types live here
//! (namespaces, defpact state, module sources) and of a table creation's
//! log entry. User rows and keysets are `kda-pact-value`'s, modules
//! [`StoredModule`](crate::StoredModule)'s.
//!
//! Each reader takes Pact 4's stable JSON first and the CBOR document
//! second, as the reference's `serialisePact` does.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_crypto::decode_base64url;
use kda_pact_value::cbor::decode::{
  Decoder, decode_guard, decode_module_hash, decode_object, decode_pact_value, decode_qualified_name, document,
};
use kda_pact_value::cbor::{
  Encoder, encode_document, encode_guard, encode_module_hash, encode_object, encode_pact_value, encode_qualified_name,
};
use kda_pact_value::json::{Json, user_table_info_json};
use kda_pact_value::{
  DefPactId, Field, Guard, Hash, ModuleHash, ModuleName, NamespaceName, Object, PactValue, QualifiedName, Text,
};

use crate::{DefPactContinuation, DefPactExec, DefPactState, Namespace, NestedDefPactExec, Provenance, Yield};

/// A `SYS:Namespaces` row: `[name, user guard, admin guard]`.
#[must_use]
pub fn encode_namespace(ns: &Namespace) -> Vec<u8> {
  let mut e = Encoder::new();
  e.array(3);
  e.text(&ns.name.0);
  encode_guard(&mut e, &ns.user);
  encode_guard(&mut e, &ns.admin);
  encode_document(&e.into_bytes())
}

#[must_use]
pub fn decode_namespace(stored: &[u8]) -> Option<Namespace> {
  legacy(stored, namespace_json).or_else(|| {
    let mut d = Decoder::new(document(stored)?);
    d.array_of(3)?;
    Some(Namespace {
      name: NamespaceName(d.shared_text()?),
      user: decode_guard(&mut d)?,
      admin: decode_guard(&mut d)?,
    })
  })
}

/// A `SYS:Pacts` row: a `Maybe DefPactExec`, empty once the defpact has
/// finished.
#[must_use]
pub fn encode_defpact(state: &DefPactState) -> Vec<u8> {
  let mut e = Encoder::new();
  match state {
    DefPactState::Completed => e.array(0),
    DefPactState::Active(exec) => {
      e.array(1);
      e.array(7);
      e.uint(u64::from(exec.step_count));
      encode_yield(&mut e, exec.yield_.as_ref());
      e.uint(u64::from(exec.step));
      e.text(&exec.id.0);
      encode_continuation(&mut e, &exec.continuation);
      e.bool(exec.step_has_rollback);
      encode_nested(&mut e, &exec.nested);
    },
  }
  encode_document(&e.into_bytes())
}

#[must_use]
pub fn decode_defpact(stored: &[u8]) -> Option<DefPactState> {
  legacy(stored, defpact_json).or_else(|| {
    let mut d = Decoder::new(document(stored)?);
    if !d.maybe_present()? {
      return Some(DefPactState::Completed);
    }
    d.array_of(7)?;
    let step_count = small(&mut d)?;
    let yield_ = if d.maybe_present()? {
      Some(decode_yield(&mut d)?)
    } else {
      None
    };
    Some(DefPactState::Active(DefPactExec {
      step_count,
      yield_,
      step: small(&mut d)?,
      id: DefPactId(d.shared_text()?),
      continuation: decode_continuation(&mut d)?,
      step_has_rollback: d.bool()?,
      nested: decode_nested(&mut d)?,
    }))
  })
}

/// A `SYS:ModuleSources` row: the source's UTF-8 bytes as a byte string,
/// not as CBOR text.
#[must_use]
pub fn encode_module_source(code: &str) -> Vec<u8> {
  encode_document(code.as_bytes())
}

#[must_use]
pub fn decode_module_source(stored: &[u8]) -> Option<Text> {
  std::str::from_utf8(document(stored)?).ok().map(Text::from)
}

/// What a table creation logs under `SYS:usertables`: the stable JSON of
/// the table's module. No backend stores it.
#[must_use]
pub fn encode_user_table(module: &ModuleName) -> Vec<u8> {
  user_table_info_json(module).into_bytes()
}

fn encode_yield(e: &mut Encoder, y: Option<&Yield>) {
  e.maybe(y, |e, y| {
    e.array(3);
    encode_object(e, &y.data);
    e.maybe(y.provenance.as_ref(), |e, p| {
      e.array(2);
      e.text(&p.target_chain);
      encode_module_hash(e, &p.module_hash);
    });
    e.maybe(y.source_chain.as_ref(), |e, c| e.text(c));
  });
}

fn encode_continuation(e: &mut Encoder, c: &DefPactContinuation) {
  e.array(2);
  encode_qualified_name(e, &c.name);
  e.list(&c.args, encode_pact_value);
}

fn encode_nested(e: &mut Encoder, nested: &BTreeMap<DefPactId, NestedDefPactExec>) {
  e.map(nested.len());
  for (id, n) in nested {
    e.text(&id.0);
    e.array(6);
    e.uint(u64::from(n.step_count));
    encode_yield(e, n.yield_.as_ref());
    e.uint(u64::from(n.step));
    e.text(&n.id.0);
    encode_continuation(e, &n.continuation);
    encode_nested(e, &n.nested);
  }
}

/// A Haskell `Int` field the backend keeps as `u32`.
fn small(d: &mut Decoder<'_>) -> Option<u32> {
  u32::try_from(d.int64()?).ok()
}

fn decode_yield(d: &mut Decoder<'_>) -> Option<Yield> {
  d.array_of(3)?;
  let data = Arc::new(decode_object(d)?);
  let provenance = if d.maybe_present()? {
    d.array_of(2)?;
    Some(Provenance {
      target_chain: d.shared_text()?,
      module_hash: decode_module_hash(d)?,
    })
  } else {
    None
  };
  let source_chain = if d.maybe_present()? {
    Some(d.shared_text()?)
  } else {
    None
  };
  Some(Yield {
    data,
    provenance,
    source_chain,
  })
}

fn decode_continuation(d: &mut Decoder<'_>) -> Option<DefPactContinuation> {
  d.array_of(2)?;
  Some(DefPactContinuation {
    name: decode_qualified_name(d)?,
    args: d.list(decode_pact_value)?,
  })
}

fn decode_nested(d: &mut Decoder<'_>) -> Option<BTreeMap<DefPactId, NestedDefPactExec>> {
  let n = d.map_len()?;
  let mut nested = BTreeMap::new();
  for _ in 0..n {
    let key = DefPactId(d.shared_text()?);
    d.array_of(6)?;
    let step_count = small(d)?;
    let yield_ = if d.maybe_present()? {
      Some(decode_yield(d)?)
    } else {
      None
    };
    let exec = NestedDefPactExec {
      step_count,
      yield_,
      step: small(d)?,
      id: DefPactId(d.shared_text()?),
      continuation: decode_continuation(d)?,
      nested: decode_nested(d)?,
    };
    nested.insert(key, exec);
  }
  Some(nested)
}

/// `decodeStable`: the stored bytes read as Pact 4's JSON.
fn legacy<T>(stored: &[u8], read: impl FnOnce(&Json) -> Option<T>) -> Option<T> {
  read(&Json::parse(std::str::from_utf8(stored).ok()?)?)
}

fn namespace_json(j: &Json) -> Option<Namespace> {
  Some(Namespace {
    admin: Guard::from_json(j.get("admin")?)?,
    user: Guard::from_json(j.get("user")?)?,
    name: NamespaceName(j.get("name")?.as_str()?.into()),
  })
}

/// A running defpact in the JSON a command result's `continuation` holds.
#[must_use]
pub fn defpact_exec_from_json(j: &Json) -> Option<DefPactExec> {
  match defpact_json(j)? {
    DefPactState::Active(exec) => Some(exec),
    DefPactState::Completed => None,
  }
}

fn defpact_json(j: &Json) -> Option<DefPactState> {
  if *j == Json::Null {
    return Some(DefPactState::Completed);
  }
  let NestedDefPactExec {
    step_count,
    yield_,
    step,
    id,
    continuation,
    nested,
  } = exec_json(j)?;
  let Json::Bool(step_has_rollback) = j.get("stepHasRollback")? else {
    return None;
  };
  Some(DefPactState::Active(DefPactExec {
    step_count,
    yield_,
    step,
    id,
    continuation,
    step_has_rollback: *step_has_rollback,
    nested,
  }))
}

/// The fields a defpact and a nested defpact share. `executed` must be
/// present, `null` or a boolean, and is otherwise ignored.
fn exec_json(j: &Json) -> Option<NestedDefPactExec> {
  let (Json::Null | Json::Bool(_)) = j.get("executed")? else {
    return None;
  };
  let yield_ = match j.get_opt("yield") {
    None => None,
    Some(y) => Some(yield_json(y)?),
  };
  let nested = match j.get_opt("nested") {
    None => BTreeMap::new(),
    Some(Json::Object(members)) => members
      .iter()
      .map(|(k, n)| Some((DefPactId(k.as_str().into()), exec_json(n)?)))
      .collect::<Option<_>>()?,
    Some(_) => return None,
  };
  Some(NestedDefPactExec {
    step_count: int_json(j.get("stepCount")?)?,
    yield_,
    step: int_json(j.get("step")?)?,
    id: DefPactId(j.get("pactId")?.as_str()?.into()),
    continuation: continuation_json(j.get("continuation")?)?,
    nested,
  })
}

fn continuation_json(j: &Json) -> Option<DefPactContinuation> {
  Some(DefPactContinuation {
    name: QualifiedName::parse(j.get("def")?.as_str()?)?,
    args: j
      .get("args")?
      .as_array()?
      .iter()
      .map(PactValue::from_json)
      .collect::<Option<_>>()?,
  })
}

fn yield_json(j: &Json) -> Option<Yield> {
  let Json::Object(members) = j.get("data")? else {
    return None;
  };
  let data = members
    .iter()
    .map(|(k, v)| Some((Field(k.as_str().into()), PactValue::from_json(v)?)))
    .collect::<Option<Vec<_>>>()?;
  let provenance = match j.get("provenance")? {
    Json::Null => None,
    p => Some(Provenance {
      target_chain: p.get("targetChainId")?.as_str()?.into(),
      module_hash: ModuleHash(Hash(
        decode_base64url(p.get("moduleHash")?.as_str()?.as_bytes()).ok()?.into(),
      )),
    }),
  };
  let source_chain = match j.get_opt("source") {
    None => None,
    Some(s) => Some(Text::from(s.as_str()?)),
  };
  Some(Yield {
    data: Arc::new(Object::from_fields(data)),
    provenance,
    source_chain,
  })
}

/// aeson's `Int`: any number with an integral value in range.
fn int_json(j: &Json) -> Option<u32> {
  let Json::Number(_) = j else { return None };
  let PactValue::Decimal(d) = &PactValue::from_json(j)? else {
    return None;
  };
  let d = d.normalize();
  if d.places() != 0 {
    return None;
  }
  u32::try_from(d.mantissa().to_i64()?).ok()
}

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::sync::Arc;

  use crate::{DefPactContinuation, DefPactExec, DefPactState, NestedDefPactExec, Provenance, Yield};
  use kda_pact_num::Integer;
  use kda_pact_value::{DefPactId, Field, Hash, ModuleHash, Object, PactValue, QualifiedName};

  use super::{decode_defpact, decode_module_source, encode_defpact, encode_module_source};

  fn exec() -> DefPactExec {
    let continuation = DefPactContinuation {
      name: QualifiedName::parse("free.m.p").unwrap(),
      args: vec![PactValue::Integer(Integer::from(5))],
    };
    let data = Arc::new(Object::from_fields([(
      Field("r".into()),
      PactValue::Integer(Integer::from(5)),
    )]));
    let nested = NestedDefPactExec {
      step_count: 2,
      yield_: None,
      step: 0,
      id: DefPactId("n".into()),
      continuation: continuation.clone(),
      nested: BTreeMap::new(),
    };
    DefPactExec {
      step_count: 3,
      yield_: Some(Yield {
        data,
        provenance: Some(Provenance {
          target_chain: "1".into(),
          module_hash: ModuleHash(Hash(Arc::from([7u8; 32]))),
        }),
        source_chain: Some("0".into()),
      }),
      step: 1,
      id: DefPactId("pid".into()),
      continuation,
      step_has_rollback: true,
      nested: BTreeMap::from([(DefPactId("n".into()), nested)]),
    }
  }

  #[test]
  fn defpacts_round_trip() {
    for state in [DefPactState::Completed, DefPactState::Active(exec())] {
      let bytes = encode_defpact(&state);
      assert_eq!(encode_defpact(&decode_defpact(&bytes).unwrap()), bytes);
    }
    assert_eq!(encode_defpact(&DefPactState::Completed), [0x00, 0x41, 0x80]);
  }

  #[test]
  fn reads_legacy_defpacts() {
    let json = concat!(
      r#"{"stepCount":2,"executed":null,"pactId":"p","step":0,"stepHasRollback":false,"#,
      r#""yield":{"data":{"a":{"int":1}},"provenance":null},"#,
      r#""continuation":{"def":"m.f","args":[1.0,"x"]}}"#
    );
    let Some(DefPactState::Active(e)) = decode_defpact(json.as_bytes()) else {
      panic!("not decoded");
    };
    assert_eq!((e.step_count, e.step, &*e.id.0), (2, 0, "p"));
    assert_eq!(e.continuation.args.len(), 2);
    assert!(e.yield_.unwrap().provenance.is_none());
    assert!(matches!(decode_defpact(b"null"), Some(DefPactState::Completed)));
    assert!(decode_defpact(br#"{"stepCount":2}"#).is_none());
  }

  #[test]
  fn module_sources_are_byte_strings() {
    let bytes = encode_module_source("(module m g)");
    assert_eq!(bytes[..2], [0x00, 0x4c]);
    assert_eq!(decode_module_source(&bytes).as_deref(), Some("(module m g)"));
  }
}

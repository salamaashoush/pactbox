//! Natives on known arguments, computed by the VM itself, so a native the
//! encoding does not model is still exact wherever its inputs are known.

use std::sync::Arc;

use kda_pact_db::{MemoryDb, WriteSemantics};
use kda_pact_ir::{Builtin, Locations, SourceName};
use kda_pact_value::{Field, Hash, Object, PactValue, Text, Time};
use kda_pact_vm::{Machine, TxEnv};

use super::Sym;
use super::value::{Val, dec_unscaled};
use crate::smt::TermId;

/// How a native ran on known arguments.
pub(crate) enum Ran {
  Value(PactValue),
  /// It failed; `true` for an error `try` recovers from.
  Failed(bool),
}

/// Runs a native on values, as the VM would.
pub(crate) fn run(b: Builtin, args: &[PactValue]) -> Ran {
  let call_args: &[PactValue] = if b.takes_arguments_as_list() {
    match args {
      [PactValue::List(items)] => items,
      _ => args,
    }
  } else {
    args
  };
  let data: Vec<(Field, PactValue)> = call_args
    .iter()
    .enumerate()
    .map(|(i, a)| (Field(Text::from(format!("a{i}"))), a.clone()))
    .collect();
  let mut env = TxEnv::new(Hash(Arc::from(&[][..])));
  env.data = PactValue::Object(Arc::new(Object::from_fields(data)));
  let mut m = Machine::new(Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)), env);
  let name = b.overload_of().unwrap_or(b).name();
  let refs: Vec<String> = (0..call_args.len()).map(|i| format!("(read-msg \"a{i}\")")).collect();
  let code = if refs.is_empty() {
    format!("({name})")
  } else {
    format!("({name} {})", refs.join(" "))
  };
  match m.run_source(&SourceName::default(), &code, kda_pact_syntax::Entry::Expr) {
    Ok(mut vals) => match vals.pop() {
      Some(v) => Ran::Value(v.to_pact_value()),
      None => Ran::Failed(false),
    },
    Err(e) => Ran::Failed(e.is_recoverable()),
  }
}

impl Sym<'_> {
  fn literal_term(&self, t: TermId) -> bool {
    matches!(
      self.t.node(t),
      crate::smt::term::Node::Bool(_) | crate::smt::term::Node::Int(_) | crate::smt::term::Node::Str(_)
    )
  }

  /// The value, when every part of it is known.
  pub(crate) fn known(&self, v: &Val) -> Option<PactValue> {
    let int = |t: TermId| self.t.as_int(t).cloned();
    Some(match v {
      Val::Unit => PactValue::Unit,
      Val::Bool(t) => PactValue::Bool(self.t.as_bool(*t)?),
      Val::Int(t) => PactValue::Integer(int(*t)?),
      Val::Dec(t) => PactValue::Decimal(dec_unscaled(&int(*t)?)),
      Val::Str(t) => PactValue::String(Text::from(self.t.as_str(*t)?)),
      Val::Time(t) => PactValue::Time(Time::from_micros(int(*t)?.to_i64()?)),
      Val::List(e, s) => {
        let items = self.t.seq_elems(*s)?;
        if !items.iter().all(|i| self.literal_term(*i)) {
          return None;
        }
        PactValue::List(
          items
            .into_iter()
            .map(|i| self.known(&Val::of(e, i)))
            .collect::<Option<Vec<_>>>()?
            .into(),
        )
      },
      Val::Tuple(items) => PactValue::List(items.iter().map(|i| self.known(i)).collect::<Option<Vec<_>>>()?.into()),
      Val::Obj(fields) => {
        let fields: Option<Vec<(Field, PactValue)>> = fields
          .iter()
          .map(|(k, v)| Some((Field(k.clone()), self.known(v)?)))
          .collect();
        PactValue::Object(Arc::new(Object::from_fields(fields?)))
      },
      Val::Guard(_)
      | Val::Closure(_)
      | Val::Cap(_)
      | Val::ModRef(_)
      | Val::Table(_)
      | Val::Msg { .. }
      | Val::Rec(..)
      | Val::ModName(..) => {
        return None;
      },
    })
  }

  /// Runs a native on known arguments; `None` when some argument is not
  /// known or the result is not a value the encoding represents.
  pub(crate) fn run_known(&mut self, b: Builtin, args: &[Val]) -> Option<Val> {
    let known: Vec<PactValue> = args.iter().map(|a| self.known(a)).collect::<Option<_>>()?;
    match run(b, &known) {
      Ran::Value(v) => Val::literal(&mut self.t, &v),
      Ran::Failed(user) => {
        self.fail(!user);
        Some(Val::Unit)
      },
    }
  }
}

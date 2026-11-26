//! The core natives, one plain function per native, grouped by area and
//! dispatched over `Builtin`.

mod arith;
mod capability;
mod chain;
mod crypto;
mod db;
mod defpact;
mod guard;
mod hyperlane;
mod list;
mod namespace;
mod string;
mod time;

use std::rc::Rc;

use kda_pact_ir::{Builtin, Span};
use kda_pact_value::PactValue;

use crate::error::{ArgKind, EvalError, Result};
use crate::machine::Machine;
use crate::value::{Ctx, Value};

/// What every native receives besides its arguments: which native it is
/// (several share an implementation), where it was referenced, and the
/// context it captured there.
pub(crate) struct Cx {
  pub b: Builtin,
  pub span: Span,
  pub ctx: Rc<Ctx>,
}

/// A native's implementation.
type NativeImpl = fn(&mut Machine, &Cx, &[Value]) -> Result<Value>;

/// Implementations indexed by `Builtin` ordinal.
const NATIVES: [NativeImpl; 138] = [
  arith::add,                      // Add
  arith::sub,                      // Sub
  arith::mul,                      // Multiply
  arith::div,                      // Divide
  arith::negate,                   // Negate
  arith::abs,                      // Abs
  arith::pow,                      // Pow
  arith::not,                      // Not
  arith::eq,                       // Eq
  arith::eq,                       // Neq
  arith::cmp,                      // Gt
  arith::cmp,                      // Geq
  arith::cmp,                      // Lt
  arith::cmp,                      // Leq
  arith::bitwise,                  // BitwiseAnd
  arith::bitwise,                  // BitwiseOr
  arith::bitwise,                  // BitwiseXor
  arith::bitwise,                  // BitwiseFlip
  arith::bitwise,                  // BitShift
  arith::round,                    // Round
  arith::round,                    // Ceiling
  arith::round,                    // Floor
  arith::round,                    // RoundPrec
  arith::round,                    // CeilingPrec
  arith::round,                    // FloorPrec
  arith::exp,                      // Exp
  arith::ln,                       // Ln
  arith::sqrt,                     // Sqrt
  arith::log,                      // LogBase
  list::length,                    // Length
  list::take,                      // Take
  list::drop,                      // Drop
  string::concat,                  // Concat
  list::reverse,                   // Reverse
  list::contains,                  // Contains
  list::sort,                      // Sort
  list::sort_object,               // SortObject
  list::remove,                    // Remove
  arith::modulo,                   // Mod
  list::map,                       // Map
  list::filter,                    // Filter
  list::zip,                       // Zip
  string::int_to_str,              // IntToStr
  string::str_to_int,              // StrToInt
  string::str_to_int,              // StrToIntBase
  list::fold,                      // Fold
  list::distinct,                  // Distinct
  string::format,                  // Format
  list::enumerate,                 // Enumerate
  list::enumerate,                 // EnumerateStepN
  string::show,                    // Show
  chain::read_msg,                 // ReadMsg
  chain::read_msg,                 // ReadMsgDefault
  chain::read_integer,             // ReadInteger
  chain::read_decimal,             // ReadDecimal
  chain::read_string,              // ReadString
  guard::read_keyset,              // ReadKeyset
  guard::enforce_guard,            // EnforceGuard
  guard::enforce_guard,            // EnforceKeyset
  guard::keyset_ref_guard,         // KeysetRefGuard
  list::at,                        // At
  list::make_list,                 // MakeList
  string::base64_encode,           // Base64Encode
  string::base64_decode,           // Base64Decode
  string::str_to_list,             // StrToList
  defpact::yield_,                 // Yield
  defpact::yield_,                 // YieldToChain
  defpact::resume,                 // Resume
  list::bind,                      // Bind
  capability::require_capability,  // RequireCapability
  capability::compose_capability,  // ComposeCapability
  capability::install_capability,  // InstallCapability
  capability::emit_event,          // EmitEvent
  guard::create_capability_guard,  // CreateCapabilityGuard
  guard::create_capability_guard,  // CreateCapabilityPactGuard
  guard::create_module_guard,      // CreateModuleGuard
  guard::create_defpact_guard,     // CreateDefPactGuard
  db::create_table,                // CreateTable
  guard::describe_keyset,          // DescribeKeyset
  namespace::describe_module,      // DescribeModule
  db::describe_table,              // DescribeTable
  guard::define_keyset,            // DefineKeySet
  guard::define_keyset,            // DefineKeysetData
  db::fold_db,                     // FoldDb
  db::write,                       // Insert
  db::keys,                        // Keys
  db::read,                        // Read
  db::select,                      // Select
  db::select,                      // SelectWithFields
  db::write,                       // Update
  db::with_default_read,           // WithDefaultRead
  db::with_read,                   // WithRead
  db::write,                       // Write
  chain::tx_hash,                  // TxHash
  db::and_or_q,                    // AndQ
  db::and_or_q,                    // OrQ
  db::where_,                      // Where
  db::not_q,                       // NotQ
  string::hash,                    // Hash
  list::continue_,                 // Continue
  time::parse_time,                // ParseTime
  time::format_time,               // FormatTime
  time::time,                      // Time
  time::add_time,                  // AddTime
  time::diff_time,                 // DiffTime
  time::duration,                  // Hours
  time::duration,                  // Minutes
  time::duration,                  // Days
  list::compose,                   // Compose
  guard::create_principal,         // CreatePrincipal
  guard::is_principal,             // IsPrincipal
  guard::typeof_principal,         // TypeOfPrincipal
  guard::validate_principal,       // ValidatePrincipal
  namespace::namespace,            // Namespace
  namespace::define_namespace,     // DefineNamespace
  namespace::describe_namespace,   // DescribeNamespace
  chain::chain_data,               // ChainData
  string::is_charset,              // IsCharset
  defpact::pact_id,                // PactId
  crypto::pairing_check,           // ZkPairingCheck
  crypto::scalar_mult,             // ZkScalarMult
  crypto::point_add,               // ZkPointAdd
  crypto::poseidon,                // PoseidonHashHackachain
  list::type_of,                   // TypeOf
  arith::dec,                      // Dec
  list::cond,                      // Cond
  list::identity,                  // Identity
  chain::verify_spv,               // VerifySPV
  chain::enforce_verifier,         // EnforceVerifier
  namespace::acquire_module_admin, // AcquireModuleAdmin
  hyperlane::message_id,           // HyperlaneMessageId
  hyperlane::decode_token_message, // HyperlaneDecodeMessage
  hyperlane::encode_token_message, // HyperlaneEncodeMessage
  db::read,                        // ReadWithFields
  namespace::list_modules,         // ListModules
  unsupported,                     // StaticRedeploy
  crypto::keccak256,               // HashKeccak256
  crypto::poseidon,                // HashPoseidon
];

pub(crate) fn call(m: &mut Machine, b: Builtin, args: &[Value], ctx: &Rc<Ctx>, span: Span) -> Result<Value> {
  let cx = Cx {
    b,
    span,
    ctx: ctx.clone(),
  };
  NATIVES[usize::from(b.ordinal())](m, &cx, args)
}

/// A native this evaluator does not implement yet. It fails rather than
/// guess.
fn unsupported(m: &mut Machine, cx: &Cx, _args: &[Value]) -> Result<Value> {
  m.fail(cx.span, EvalError::Unsupported(cx.b.name()))
}

pub(crate) fn kind(v: &Value) -> ArgKind {
  match v {
    Value::Pact(p) => ArgKind::of(p),
    Value::Closure(_) => ArgKind::Closure,
  }
}

impl Machine {
  /// The native was given arguments of the wrong shape.
  pub(crate) fn args_error<T>(&self, cx: &Cx, args: &[Value]) -> Result<T> {
    self.fail(
      cx.span,
      EvalError::NativeArguments {
        native: cx.b.name(),
        kinds: args.iter().map(kind).collect(),
      },
    )
  }

  pub(crate) fn native_error<T>(&self, cx: &Cx, message: &str) -> Result<T> {
    self.fail(
      cx.span,
      EvalError::NativeExecution {
        native: cx.b.name(),
        message: message.into(),
      },
    )
  }

  /// The call stack must be empty.
  pub(crate) fn top_level_only(&self, cx: &Cx) -> Result<()> {
    if self.state.stack.is_empty() {
      Ok(())
    } else {
      self.fail(cx.span, EvalError::NativeIsTopLevelOnly(cx.b.name()))
    }
  }

  /// `asString` on a list element: the error names only that element.
  pub(crate) fn as_string(&self, cx: &Cx, v: &PactValue) -> Result<kda_pact_value::Text> {
    match v {
      PactValue::String(s) => Ok(s.clone()),
      other => self.fail(
        cx.span,
        EvalError::NativeArguments {
          native: cx.b.name(),
          kinds: vec![ArgKind::of(other)],
        },
      ),
    }
  }
}

pub(crate) fn int(i: i64) -> Value {
  Value::Pact(PactValue::Integer(kda_pact_num::Integer::from(i)))
}

pub(crate) fn string(s: impl Into<kda_pact_value::Text>) -> Value {
  Value::Pact(PactValue::String(s.into()))
}

pub(crate) fn boolean(b: bool) -> Value {
  Value::Pact(PactValue::Bool(b))
}

/// A `usize` count as a gas quantity.
pub(crate) fn count(n: usize) -> u64 {
  u64::try_from(n).unwrap_or(u64::MAX)
}

/// `fromIntegral :: Integer -> Int`: the low 64 bits, two's complement.
pub(crate) fn wrap_i64(i: &kda_pact_num::Integer) -> i64 {
  use kda_pact_num::Integer;
  if let Some(v) = i.to_i64() {
    return v;
  }
  let word = &Integer::from(1i64 << 32) * &Integer::from(1i64 << 32);
  let low = i.mod_floor(&word).unwrap_or(Integer::ZERO);
  let signed = if low.to_i64().is_some() { low } else { &low - &word };
  signed.to_i64().unwrap_or(0)
}

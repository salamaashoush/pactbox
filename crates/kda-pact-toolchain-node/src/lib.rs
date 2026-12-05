//! `@pact-toolbox/toolchain`'s native module: the toolchain surface of
//! `kda-pact-bindings` as a napi addon, expanded from its
//! `for_each_toolchain!` list. Nothing here but converting values and
//! throwing errors.

#![expect(
  unsafe_code,
  reason = "a napi addon is FFI: napi-derive registers each export through extern functions, and napi's value traits are unsafe to implement"
)]

mod host;
pub use host::{TestHost, project_info};

use kda_pact_bindings::{BindingError, IntoBindingResult, Js};
use kda_pact_num::Integer;
use napi::bindgen_prelude::{Array, BigInt, FromNapiValue, Null, Object, ToNapiValue, Undefined};
use napi::{Env, JsValue, Unknown, ValueType, sys};
use napi_derive::napi;
use num_bigint::{BigUint, Sign};

/// A JavaScript value crossing the addon's boundary.
pub struct Value(Js);

impl FromNapiValue for Value {
  unsafe fn from_napi_value(env: sys::napi_env, value: sys::napi_value) -> napi::Result<Self> {
    let unknown = unsafe { Unknown::from_raw_unchecked(env, value) };
    Ok(Self(match unknown.get_type()? {
      ValueType::Null => Js::Null,
      ValueType::Boolean => Js::Bool(unsafe { bool::from_napi_value(env, value)? }),
      ValueType::Number => Js::Number(unsafe { f64::from_napi_value(env, value)? }),
      ValueType::String => Js::String(unsafe { String::from_napi_value(env, value)? }),
      ValueType::BigInt => {
        let big = unsafe { BigInt::from_napi_value(env, value)? };
        let digits: Vec<u32> = big
          .words
          .iter()
          .flat_map(|w| [(w & 0xffff_ffff) as u32, (w >> 32) as u32])
          .collect();
        let sign = if big.sign_bit { Sign::Minus } else { Sign::Plus };
        Js::BigInt(Integer::from(num_bigint::BigInt::from_biguint(
          sign,
          BigUint::new(digits),
        )))
      },
      ValueType::Object if unknown.is_array()? => {
        let array = unsafe { Array::from_napi_value(env, value)? };
        let mut items = Vec::with_capacity(array.len() as usize);
        for i in 0..array.len() {
          items.push(array.get::<Value>(i)?.map_or(Js::Undefined, |v| v.0));
        }
        Js::Array(items)
      },
      ValueType::Object => {
        let object = unsafe { Object::from_napi_value(env, value)? };
        let mut fields = Vec::new();
        for key in Object::keys(&object)? {
          let v = object.get::<Value>(&key)?.map_or(Js::Undefined, |v| v.0);
          fields.push((key, v));
        }
        Js::Object(fields)
      },
      _ => Js::Undefined,
    }))
  }
}

impl ToNapiValue for Value {
  unsafe fn to_napi_value(env: sys::napi_env, value: Self) -> napi::Result<sys::napi_value> {
    unsafe {
      match value.0 {
        Js::Undefined => Undefined::to_napi_value(env, ()),
        Js::Null => Null::to_napi_value(env, Null),
        Js::Bool(b) => bool::to_napi_value(env, b),
        Js::Number(n) => f64::to_napi_value(env, n),
        Js::String(s) => String::to_napi_value(env, s),
        Js::BigInt(i) => {
          let (sign, words) = i.to_big().to_u64_digits();
          BigInt::to_napi_value(
            env,
            BigInt {
              sign_bit: sign == Sign::Minus,
              words: if words.is_empty() { vec![0] } else { words },
            },
          )
        },
        Js::Array(items) => Vec::<Value>::to_napi_value(env, items.into_iter().map(Value).collect()),
        Js::Object(fields) => {
          let mut object = Object::new(&Env::from_raw(env))?;
          for (k, v) in fields {
            object.set(k, Value(v))?;
          }
          Object::to_napi_value(env, object)
        },
      }
    }
  }
}

fn thrown(env: Env, e: BindingError) -> napi::Error {
  let made = env
    .create_error(napi::Error::from_reason(e.message.clone()))
    .and_then(|mut error| {
      error.set("tag", e.tag.as_str())?;
      for (k, v) in e.fields {
        error.set(k, Value(v))?;
      }
      Ok(error)
    });
  match made {
    Ok(error) => napi::Error::from(error.to_unknown()),
    Err(failed) => failed,
  }
}

macro_rules! method {
  ($inner:expr => $name:ident ($($arg:expr),*)) => {
    $inner.$name($($arg),*)
  };
  ($inner:expr, stateless => $name:ident ($($arg:expr),*)) => {
    kda_pact_bindings::toolchain::$name($($arg),*)
  };
}

macro_rules! node_adapter {
  (
    functions {
      $( $(#[doc = $fdoc:literal])* $fname:ident $fjs:literal ( $($farg:ident $fts:literal),* ) -> $fret:literal; )*
    }
    classes {
      $( $(#[doc = $cdoc:literal])* $cname:ident $cjs:literal $(constructor ( $($carg:ident $cts:literal),* ))? {
        methods { $( $(#[$mkind:ident])? $mname:ident $mjs:literal ( $($marg:ident $mts:literal),* ) -> $mret:literal; )* }
        factories { $( $kname:ident $kjs:literal ( $($karg:ident $kts:literal),* ) -> $kret:ident; )* }
      } )*
    }
  ) => {
    $(
      /// # Errors
      ///
      /// The binding's error, thrown.
      #[napi(js_name = $fjs)]
      pub fn $fname(env: Env, $($farg: Value),*) -> napi::Result<Value> {
        kda_pact_bindings::toolchain::$fname($(&$farg.0),*)
          .into_binding_result()
          .map(Value)
          .map_err(|e| thrown(env, e))
      }
    )*
    $(
      #[napi(js_name = $cjs)]
      pub struct $cname(kda_pact_bindings::toolchain::$cname);

      #[napi]
      impl $cname {
        $(
          /// # Errors
          ///
          /// The binding's error, thrown.
          #[napi(constructor)]
          pub fn new(env: Env, $($carg: Value),*) -> napi::Result<Self> {
            kda_pact_bindings::toolchain::$cname::new($(&$carg.0),*)
              .into_binding_result()
              .map(Self)
              .map_err(|e| thrown(env, e))
          }
        )?
        $(
          /// # Errors
          ///
          /// The binding's error, thrown.
          #[napi(js_name = $mjs)]
          pub fn $mname(&mut self, env: Env, $($marg: Value),*) -> napi::Result<Value> {
            method!(self.0 $(, $mkind)? => $mname($(&$marg.0),*))
              .into_binding_result()
              .map(Value)
              .map_err(|e| thrown(env, e))
          }
        )*
        $(
          /// # Errors
          ///
          /// The binding's error, thrown.
          #[napi(js_name = $kjs)]
          pub fn $kname(&mut self, env: Env, $($karg: Value),*) -> napi::Result<$kret> {
            self.0.$kname($(&$karg.0),*)
              .into_binding_result()
              .map($kret)
              .map_err(|e| thrown(env, e))
          }
        )*
      }
    )*
  };
}

kda_pact_bindings::for_each_toolchain!(node_adapter);

/// Runs the `pact` CLI with `args` (with `"pact"` as `args[0]`) and returns
/// its exit code without terminating Node. Powers `@pact-toolbox/toolchain`'s
/// `pact` bin and `create-pact-toolbox-app`.
#[napi(js_name = "runCli")]
#[must_use]
pub fn run_cli(args: Vec<String>) -> i32 {
  kda_pact_cli::run_cli(args)
}

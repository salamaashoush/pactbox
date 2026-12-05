//! `@pact-toolbox/toolchain-wasm`'s native module: the toolchain surface
//! of `kda-pact-bindings`, expanded from its `for_each_toolchain!` list.
//! Nothing here but converting values, throwing errors, and recording wasm
//! panics.

use js_sys::{Array, BigInt, Object, Reflect};
use kda_pact_bindings::{BindingError, IntoBindingResult, Js};
use kda_pact_num::Integer;
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::{JsCast, JsValue};

/// A panic aborts the wasm instance; its message waits in
/// `kda_pact_bindings::toolchain::take_panic` so a worker can report why
/// a call trapped.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(start)]
fn start() {
  std::panic::set_hook(Box::new(|info| {
    let message = info.payload_as_str().unwrap_or("panic").to_owned();
    kda_pact_bindings::toolchain::record_panic(message);
  }));
}

fn from_value(value: &JsValue) -> Js {
  if value.is_undefined() {
    return Js::Undefined;
  }
  if value.is_null() {
    return Js::Null;
  }
  if let Some(b) = value.as_bool() {
    return Js::Bool(b);
  }
  if let Some(s) = value.as_string() {
    return Js::String(s);
  }
  if let Some(n) = value.as_f64() {
    return Js::Number(n);
  }
  if let Some(b) = value.dyn_ref::<BigInt>() {
    return b
      .to_string(10)
      .ok()
      .and_then(|s| s.as_string())
      .and_then(|s| Integer::parse(&s))
      .map_or(Js::Undefined, Js::BigInt);
  }
  if let Some(items) = value.dyn_ref::<Array>() {
    return Js::Array(items.iter().map(|v| from_value(&v)).collect());
  }
  if value.is_object() {
    return Js::Object(
      Object::entries(value.unchecked_ref::<Object>())
        .iter()
        .filter_map(|entry| {
          let pair = entry.dyn_into::<Array>().ok()?;
          Some((pair.get(0).as_string()?, from_value(&pair.get(1))))
        })
        .collect(),
    );
  }
  Js::Undefined
}

fn to_value(value: &Js) -> JsValue {
  match value {
    Js::Undefined => JsValue::UNDEFINED,
    Js::Null => JsValue::NULL,
    Js::Bool(b) => JsValue::from_bool(*b),
    Js::Number(n) => JsValue::from_f64(*n),
    Js::BigInt(i) => BigInt::new(&JsValue::from_str(&i.to_string())).map_or(JsValue::UNDEFINED, Into::into),
    Js::String(s) => JsValue::from_str(s),
    Js::Array(items) => items.iter().map(to_value).collect::<Array>().into(),
    Js::Object(fields) => {
      let out = Object::new();
      for (k, v) in fields {
        let _ = Reflect::set(&out, &JsValue::from_str(k), &to_value(v));
      }
      out.into()
    },
  }
}

fn thrown(e: &BindingError) -> JsValue {
  let error = js_sys::Error::new(&e.message);
  let _ = Reflect::set(&error, &"tag".into(), &e.tag.as_str().into());
  for (k, v) in &e.fields {
    let _ = Reflect::set(&error, &JsValue::from_str(k), &to_value(v));
  }
  error.into()
}

macro_rules! method {
  ($inner:expr => $name:ident ($($arg:expr),*)) => {
    $inner.$name($($arg),*)
  };
  ($inner:expr, stateless => $name:ident ($($arg:expr),*)) => {
    kda_pact_bindings::toolchain::$name($($arg),*)
  };
}

macro_rules! wasm_adapter {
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
      #[wasm_bindgen(js_name = $fjs)]
      pub fn $fname($($farg: JsValue),*) -> Result<JsValue, JsValue> {
        kda_pact_bindings::toolchain::$fname($(&from_value(&$farg)),*)
          .into_binding_result()
          .map(|v| to_value(&v))
          .map_err(|e| thrown(&e))
      }
    )*
    $(
      #[wasm_bindgen(js_name = $cjs)]
      pub struct $cname(kda_pact_bindings::toolchain::$cname);

      #[wasm_bindgen(js_class = $cjs)]
      impl $cname {
        $(
          /// # Errors
          ///
          /// The binding's error, thrown.
          #[wasm_bindgen(constructor)]
          pub fn new($($carg: JsValue),*) -> Result<$cname, JsValue> {
            kda_pact_bindings::toolchain::$cname::new($(&from_value(&$carg)),*)
              .into_binding_result()
              .map($cname)
              .map_err(|e| thrown(&e))
          }
        )?
        $(
          /// # Errors
          ///
          /// The binding's error, thrown.
          #[wasm_bindgen(js_name = $mjs)]
          pub fn $mname(&mut self, $($marg: JsValue),*) -> Result<JsValue, JsValue> {
            method!(self.0 $(, $mkind)? => $mname($(&from_value(&$marg)),*))
              .into_binding_result()
              .map(|v| to_value(&v))
              .map_err(|e| thrown(&e))
          }
        )*
        $(
          /// # Errors
          ///
          /// The binding's error, thrown.
          #[wasm_bindgen(js_name = $kjs)]
          pub fn $kname(&mut self, $($karg: JsValue),*) -> Result<$kret, JsValue> {
            self.0.$kname($(&from_value(&$karg)),*)
              .into_binding_result()
              .map($kret)
              .map_err(|e| thrown(&e))
          }
        )*
      }
    )*
  };
}

kda_pact_bindings::for_each_toolchain!(wasm_adapter);

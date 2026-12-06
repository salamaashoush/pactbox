//! The TypeScript declarations of a surface's native module, written from
//! its `for_each_*!` list and the shapes of the values it takes and
//! returns. Both packages of a pair ship the same file, so their APIs
//! cannot drift; a test keeps the committed copy current.

use std::fmt::Write as _;

/// A named TypeScript type: an interface's fields (name, type, optional),
/// or an alias.
pub enum Shape {
  Interface {
    name: &'static str,
    doc: &'static str,
    fields: &'static [(&'static str, &'static str, bool)],
  },
  Alias {
    name: &'static str,
    doc: &'static str,
    ty: &'static str,
  },
}

/// Parameters by Rust name, with their TypeScript types.
pub type Params = Vec<(&'static str, &'static str)>;

/// One declaration from a `for_each_*!` list.
pub enum Item {
  Function {
    doc: Vec<&'static str>,
    js: &'static str,
    params: Params,
    result: &'static str,
  },
  Class {
    doc: Vec<&'static str>,
    js: &'static str,
    constructor: Option<Params>,
    methods: Vec<(&'static str, Params, String)>,
  },
}

/// The declaration file for `items` with `shapes`.
#[must_use]
pub fn render(header: &str, shapes: &[Shape], items: &[Item]) -> String {
  let mut out = format!("// {header}\n// Generated from kda-pact-bindings; regenerate rather than edit.\n");
  for shape in shapes {
    out.push('\n');
    match shape {
      Shape::Interface { name, doc, fields } => {
        comment(&mut out, "", &[doc]);
        let _ = writeln!(out, "export interface {name} {{");
        for (field, ty, optional) in *fields {
          let _ = writeln!(out, "  readonly {field}{}: {ty};", if *optional { "?" } else { "" });
        }
        out.push_str("}\n");
      },
      Shape::Alias { name, doc, ty } => {
        comment(&mut out, "", &[doc]);
        let _ = writeln!(out, "export type {name} = {ty};");
      },
    }
  }
  for item in items {
    out.push('\n');
    match item {
      Item::Function {
        doc,
        js,
        params,
        result,
      } => {
        comment(&mut out, "", doc);
        let _ = writeln!(out, "export declare function {js}({}): {result};", params_text(params));
      },
      Item::Class {
        doc,
        js,
        constructor,
        methods,
      } => {
        comment(&mut out, "", doc);
        let _ = writeln!(out, "export declare class {js} {{");
        match constructor {
          Some(params) => {
            let _ = writeln!(out, "  constructor({});", params_text(params));
          },
          None => out.push_str("  private constructor();\n"),
        }
        for (name, params, result) in methods {
          let _ = writeln!(out, "  {name}({}): {result};", params_text(params));
        }
        out.push_str("}\n");
      },
    }
  }
  out
}

fn params_text(params: &[(&str, &str)]) -> String {
  params
    .iter()
    .map(|(name, ty)| format!("{}: {ty}", camel(name)))
    .collect::<Vec<_>>()
    .join(", ")
}

fn camel(name: &str) -> String {
  let mut out = String::new();
  let mut upper = false;
  for c in name.chars() {
    if c == '_' {
      upper = true;
    } else if upper {
      out.extend(c.to_uppercase());
      upper = false;
    } else {
      out.push(c);
    }
  }
  out
}

fn comment(out: &mut String, indent: &str, lines: &[&str]) {
  let lines: Vec<&str> = lines
    .iter()
    .flat_map(|l| l.lines())
    .map(str::trim)
    .filter(|l| !l.is_empty())
    .collect();
  match lines.as_slice() {
    [] => {},
    [one] => {
      let _ = writeln!(out, "{indent}/** {one} */");
    },
    many => {
      let _ = writeln!(out, "{indent}/**");
      for l in many {
        let _ = writeln!(out, "{indent} * {l}");
      }
      let _ = writeln!(out, "{indent} */");
    },
  }
}

/// Collects a `for_each_*!` list as [`Item`]s.
#[macro_export]
macro_rules! dts_items {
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
    vec![
      $( $crate::dts::Item::Function {
        doc: vec![$($fdoc),*],
        js: $fjs,
        params: vec![$((stringify!($farg), $fts)),*],
        result: $fret,
      }, )*
      $( $crate::dts::Item::Class {
        doc: vec![$($cdoc),*],
        js: $cjs,
        constructor: None::<Vec<(&'static str, &'static str)>> $( .or(Some(vec![$((stringify!($carg), $cts)),*])) )?,
        methods: vec![
          $( ($mjs, vec![$((stringify!($marg), $mts)),*], $mret.to_owned()), )*
          $( ($kjs, vec![$((stringify!($karg), $kts)),*], stringify!($kret).to_owned()), )*
        ],
      }, )*
    ]
  };
}

/// The runtime surface's declarations.
#[must_use]
pub fn runtime() -> String {
  let items: Vec<Item> = crate::for_each_runtime!(dts_items);
  render(
    "The native module of @pact-toolbox/node and @pact-toolbox/wasm.",
    crate::runtime::SHAPES,
    &items,
  )
}

/// The development wallet surface's declarations.
#[must_use]
pub fn wallet() -> String {
  let items: Vec<Item> = crate::for_each_wallet!(dts_items);
  render(
    "The native module of @pact-toolbox/dev-wallet.",
    crate::wallet::SHAPES,
    &items,
  )
}

/// The toolchain surface's declarations.
#[cfg(feature = "toolchain")]
#[must_use]
pub fn toolchain() -> String {
  let items: Vec<Item> = crate::for_each_toolchain!(dts_items);
  let mut out = render(
    "The native module of @pact-toolbox/toolchain and @pact-toolbox/toolchain-wasm.",
    crate::toolchain::SHAPES,
    &items,
  );
  out.push_str(
    r"
/** Node-only multi-worker test network host (present on `@pact-toolbox/toolchain`, absent on wasm). */
export interface NativeTestHost {
  handle(): unknown;
  redeploy(): unknown;
  close(): void;
}

export declare const TestHost:
  | {
      start(root: string, network?: string | null, node?: string | null, chains?: string | null): NativeTestHost;
    }
  | undefined;

/** Node-only `pact` CLI entry point (present on `@pact-toolbox/toolchain`, absent on wasm). */
export declare const runCli: ((args: readonly string[]) => number) | undefined;

/** Node-only project metadata reader for bundler plugins. */
export declare const projectInfo: ((root: string) => unknown) | undefined;
",
  );
  out
}

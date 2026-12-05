//! Hover: a native's reference documentation; a definition's head, its
//! type as the checker inferred it, its docstring, a constant's value, a
//! table's schema, a capability's metadata; a module's governance and
//! interfaces; a local's annotation; and where each is defined.

use std::fmt::Write as _;

use kda_pact_syntax::SyntaxKind as K;
use kda_pact_syntax::ast::SyntaxToken;
use kda_pact_typecheck::{Member, MemberKind};
use kda_pact_value::Type;
use lsp_types::{Hover, HoverContents, HoverParams, MarkupContent, MarkupKind};

use crate::docs;
use crate::model::{Def, DefKind, FileModel, LocalKind, Typed};
use crate::server::{Snapshot, locate};
use crate::workspace::{FileId, Resolved, Workspace};

/// Hover documentation for opt-in extended types showing bit width and
/// Kadena L1 / Midnight Compact lowered representations.
pub(crate) fn extended_type_doc(name: &str) -> Option<&'static str> {
  Some(match name {
    "u8" => {
      "```pact\ntype u8\n```\n\n8-bit unsigned integer (`0..=255`).\n\n- **Bit width**: 8 bits\n- **Kadena L1**: `integer` (range-checked)\n- **Midnight Compact**: `Uint<8>`"
    },
    "u16" => {
      "```pact\ntype u16\n```\n\n16-bit unsigned integer (`0..=65535`).\n\n- **Bit width**: 16 bits\n- **Kadena L1**: `integer` (range-checked)\n- **Midnight Compact**: `Uint<16>`"
    },
    "u32" => {
      "```pact\ntype u32\n```\n\n32-bit unsigned integer (`0..=2^32-1`).\n\n- **Bit width**: 32 bits\n- **Kadena L1**: `integer` (range-checked)\n- **Midnight Compact**: `Uint<32>`"
    },
    "u64" => {
      "```pact\ntype u64\n```\n\n64-bit unsigned integer (`0..=2^64-1`).\n\n- **Bit width**: 64 bits\n- **Kadena L1**: `integer` (range-checked)\n- **Midnight Compact**: `Uint<64>`"
    },
    "u128" => {
      "```pact\ntype u128\n```\n\n128-bit unsigned integer (`0..=2^128-1`).\n\n- **Bit width**: 128 bits\n- **Kadena L1**: `integer` (range-checked)\n- **Midnight Compact**: `Uint<128>`"
    },
    "i64" => {
      "```pact\ntype i64\n```\n\n64-bit signed integer.\n\n- **Bit width**: 64 bits (signed)\n- **Kadena L1**: `integer`\n- **Midnight Compact**: `Field` (signed 64-bit encoding)"
    },
    "i128" => {
      "```pact\ntype i128\n```\n\n128-bit signed integer.\n\n- **Bit width**: 128 bits (signed)\n- **Kadena L1**: `integer`\n- **Midnight Compact**: `Field` (signed 128-bit encoding)"
    },
    "field" => {
      "```pact\ntype field\n```\n\nNative ZK prime field element.\n\n- **Bit width**: ~254 bits (BN254) / ~255 bits (BLS12-381)\n- **Kadena L1**: `integer`\n- **Midnight Compact**: `Field`"
    },
    "bytes16" => {
      "```pact\ntype bytes16\n```\n\nFixed-length 16-byte value.\n\n- **Bit width**: 128 bits (16 bytes)\n- **Kadena L1**: `string`\n- **Midnight Compact**: `Bytes<16>`"
    },
    "bytes32" => {
      "```pact\ntype bytes32\n```\n\nFixed-length 32-byte digest, commitment, or nullifier.\n\n- **Bit width**: 256 bits (32 bytes)\n- **Kadena L1**: `string`\n- **Midnight Compact**: `Bytes<32>`"
    },
    "bytes64" => {
      "```pact\ntype bytes64\n```\n\nFixed-length 64-byte signature or payload.\n\n- **Bit width**: 512 bits (64 bytes)\n- **Kadena L1**: `string`\n- **Midnight Compact**: `Bytes<64>`"
    },
    "pubkey" => {
      "```pact\ntype pubkey\n```\n\n32-byte public key.\n\n- **Bit width**: 256 bits (32 bytes)\n- **Kadena L1**: `string`\n- **Midnight Compact**: `ZswapCoinPublicKey` (`Bytes<32>`)"
    },
    "contract-addr" => {
      "```pact\ntype contract-addr\n```\n\n32-byte contract address.\n\n- **Bit width**: 256 bits (32 bytes)\n- **Kadena L1**: `string`\n- **Midnight Compact**: `ContractAddress`"
    },
    "jubjub-point" => {
      "```pact\ntype jubjub-point\n```\n\nEmbedded Jubjub elliptic-curve point (`{ 'x: field, 'y: field }`).\n\n- **Bit width**: 2 × 255-bit field coordinates\n- **Kadena L1**: `object`\n- **Midnight Compact**: `CurvePoint`"
    },
    "bytes" => {
      "```pact\ntype (bytes N)\n```\n\nFixed-length `N`-byte value.\n\n- **Bit width**: `N * 8` bits\n- **Kadena L1**: `string`\n- **Midnight Compact**: `Bytes<N>`"
    },
    "vec" => {
      "```pact\ntype (vec N T)\n```\n\nFixed-length vector of `N` elements of type `T`.\n\n- **Bit width**: `N × width(T)`\n- **Kadena L1**: `[T]` (`list`)\n- **Midnight Compact**: `Vector<N, T>`"
    },
    "maybe" => {
      "```pact\ntype (maybe T)\n```\n\nOptional value constructed with `(some v)` or `none`.\n\n- **Bit width**: 1-bit tag + `width(T)`\n- **Kadena L1**: `object` (`{ 'is-some: bool, 'value: T }`)\n- **Midnight Compact**: `Maybe<T>`"
    },
    "either" => {
      "```pact\ntype (either A B)\n```\n\nTagged union constructed with `(left a)` or `(right b)`.\n\n- **Bit width**: 1-bit tag + `width(A)` + `width(B)`\n- **Kadena L1**: `object` (`{ 'is-left: bool, 'left: A, 'right: B }`)\n- **Midnight Compact**: `Either<A, B>`"
    },
    "counter" => {
      "```pact\nledger type counter\n```\n\nMonotonic 64-bit unsigned ledger counter (`ledger.read`, `ledger.inc`).\n\n- **Bit width**: 64 bits\n- **Kadena L1**: `deftable` (`count: integer`)\n- **Midnight Compact**: `Counter`"
    },
    "cell" => {
      "```pact\nledger type (cell T)\n```\n\nSingle-value ledger cell (`ledger.read`, `ledger.set`).\n\n- **Kadena L1**: `deftable` (`value: T`)\n- **Midnight Compact**: `Cell<T>`"
    },
    "map" => {
      "```pact\nledger type (map K V)\n```\n\nKey-value ledger map (`ledger.get`, `ledger.put`, `ledger.has?`).\n\n- **Kadena L1**: `deftable`\n- **Midnight Compact**: `Map<K, V>`"
    },
    "set" => {
      "```pact\nledger type (set T)\n```\n\nLedger membership set (`ledger.commit!`, `ledger.has?`).\n\n- **Kadena L1**: `deftable`\n- **Midnight Compact**: `Set<T>`"
    },
    "merkle-tree" => {
      "```pact\nledger type (merkle-tree DEPTH T)\n```\n\nFixed-depth append-only Merkle tree (`ledger.commit!`, `ledger.read`).\n\n- **Kadena L1**: `deftable`\n- **Midnight Compact**: `MerkleTree<DEPTH, T>`"
    },
    "historic-merkle-tree" => {
      "```pact\nledger type (historic-merkle-tree DEPTH T)\n```\n\nFixed-depth Merkle tree retaining historic roots (`ledger.commit!`, `ledger.read`).\n\n- **Kadena L1**: `deftable`\n- **Midnight Compact**: `HistoricMerkleTree<DEPTH, T>`"
    },
    "private-tree" => {
      "```pact\nledger type (private-tree DEPTH T)\n```\n\nShielded note-commitment Merkle tree (`ledger.commit!`, `ledger.read`).\n\n- **Kadena L1**: `deftable` with `@model [(private-table ...)]`\n- **Midnight Compact**: `HistoricMerkleTree<DEPTH, T>`"
    },
    "nullifier" => {
      "```pact\nledger type (nullifier T)\n```\n\nNullifier set preventing double-spends (`ledger.spend!`, `ledger.has?`).\n\n- **Kadena L1**: `deftable` with `@model [(nullifier-table ...)]`\n- **Midnight Compact**: `Set<T>`"
    },
    _ => return None,
  })
}

/// Hover documentation for opt-in Pact extended declarations and syntax sugars.
pub(crate) fn extended_form_doc(name: &str) -> Option<&'static str> {
  Some(match name {
    "defcircuit" => {
      "```pact\n(defcircuit name:ret (pub:T (witness secret:U)) body...)\n```\n\nDeclares a ZK circuit entry point with public parameters and optional `(witness ...)` private inputs.\n\n- **Kadena L1**: lowered to `defun` with circuit metadata\n- **Midnight Compact**: exported `circuit`"
    },
    "defledger" => {
      "```pact\n(defledger name:type)\n```\n\nDeclares typed on-chain ledger state (`counter`, `(cell T)`, `(map K V)`, `(set T)`, `(merkle-tree D T)`, `(nullifier T)`).\n\n- **Kadena L1**: lowered to synthesized `defschema` + `deftable`\n- **Midnight Compact**: `export ledger name: Type;`"
    },
    "definit" => {
      "```pact\n(definit (param:T ...) body...)\n```\n\nDeclares the module's one-time deployment constructor.\n\n- **Kadena L1**: lowered to `defun init` (invoked once at deploy)\n- **Midnight Compact**: `constructor(...)`"
    },
    "defenum" => {
      "```pact\n(defenum Name VariantA VariantB ...)\n```\n\nDeclares a finite enumeration type whose variants are referenced as `Name.Variant`.\n\n- **Kadena L1**: `string` tag constants\n- **Midnight Compact**: `enum Name { VariantA, VariantB, ... }`"
    },
    "match" => {
      "```pact\n(match scrutinee\n  (pattern body)...)\n```\n\nExhaustive pattern match over `defenum`, `(maybe T)` (`(some x)` / `none`), or `(either A B)` (`(left x)` / `(right y)`), with `_` wildcard fallback.\n\n- **Kadena L1**: lowered to nested `if` / `let`"
    },
    "when" => {
      "```pact\n(when condition body...)\n```\n\nConditional execution sugar: evaluates `body...` when `condition` is true, returning `unit` (`()`).\n\n- **Lowers to**: `(if condition (do body... ()) ())`"
    },
    "unless" => {
      "```pact\n(unless condition body...)\n```\n\nNegated conditional sugar: evaluates `body...` when `condition` is false, returning `unit` (`()`).\n\n- **Lowers to**: `(if condition () (do body... ()))`"
    },
    "->" => {
      "```pact\n(-> init (f a) (g b))\n```\n\nThread-first pipeline macro: inserts each result as the **first** argument of the next form (`(g (f init a) b)`)."
    },
    "->>" => {
      "```pact\n(->> init (f a) (g b))\n```\n\nThread-last pipeline macro: inserts each result as the **last** argument of the next form (`(g b (f a init))`)."
    },
    "witness" => {
      "```pact\n(witness param:T ...)\n```\n\nMarks private prover-supplied witness parameters inside a `defcircuit` parameter list (tainted private until explicitly passed to `zk.disclose`)."
    },
    "some" => {
      "```pact\n(some value)\n```\n\nConstructs a populated `(maybe T)` value (`{ 'is-some: true, 'value: value }`)."
    },
    "none" => "```pact\nnone\n```\n\nConstructs an empty `(maybe T)` value (`{ 'is-some: false, 'value: 0 }`).",
    "left" => "```pact\n(left value)\n```\n\nConstructs the left variant of `(either A B)`.",
    "right" => "```pact\n(right value)\n```\n\nConstructs the right variant of `(either A B)`.",
    _ => return None,
  })
}

/// Hover documentation for `ledger.*` operations on `defledger` declarations.
pub(crate) fn ledger_op_doc(op: &str) -> Option<&'static str> {
  Some(match op {
    "read" => {
      "```pact\n(ledger.read table)\n```\n\nReads the current value of a `counter`, `cell`, `merkle-tree`, or `list` ledger."
    },
    "set" => "```pact\n(ledger.set cell value)\n```\n\nWrites a new value into a `(cell T)` ledger.",
    "inc" => "```pact\n(ledger.inc counter delta)\n```\n\nIncrements a `counter` ledger by `delta`.",
    "spend!" => {
      "```pact\n(ledger.spend! nullifiers nullifier)\n```\n\nMarks `nullifier` as spent in a `(nullifier T)` ledger (fails if already spent)."
    },
    "commit!" => {
      "```pact\n(ledger.commit! ledger value)\n```\n\nAppends/inserts `value` into a `merkle-tree`, `historic-merkle-tree`, `private-tree`, `list`, or `set` ledger."
    },
    "get" => "```pact\n(ledger.get map key)\n```\n\nLooks up `key` in a `(map K V)` ledger.",
    "put" => "```pact\n(ledger.put map key value)\n```\n\nInserts or updates `key -> value` in a `(map K V)` ledger.",
    "has?" => {
      "```pact\n(ledger.has? ledger key)\n```\n\nReturns `true` if `key` is present in a `nullifier`, `set`, or `map` ledger."
    },
    _ => return None,
  })
}

fn typed(t: &Typed) -> String {
  match &t.ty {
    Some(ty) => format!("{}:{ty}", t.name),
    None => t.name.clone(),
  }
}

/// The definition's head as written, without its body.
pub(crate) fn signature(def: &Def) -> String {
  let mut out = if def.kind == DefKind::Definit {
    "(definit".to_owned()
  } else {
    format!("({} {}", def.kind.keyword(), def.name)
  };
  match def.kind {
    DefKind::Defun | DefKind::Defcap | DefKind::Defpact | DefKind::Defcircuit | DefKind::Definit => {
      if let Some(ty) = &def.ty {
        let _ = write!(out, ":{ty}");
      }
      let params: Vec<String> = def.params.iter().map(typed).collect();
      let _ = write!(out, " ({})", params.join(" "));
      if let Some(meta) = &def.meta {
        let _ = write!(out, " {meta}");
      }
    },
    DefKind::Defconst | DefKind::Defledger => {
      if let Some(ty) = &def.ty {
        let _ = write!(out, ":{ty}");
      }
    },
    DefKind::Defschema => {
      for f in &def.params {
        let _ = write!(out, "\n  {}", typed(f));
      }
    },
    DefKind::Defenum => {
      for v in &def.params {
        let _ = write!(out, "\n  {}", v.name);
      }
    },
    DefKind::Deftable => {
      if let Some(ty) = &def.ty {
        let _ = write!(out, ":{{{ty}}}");
      }
    },
  }
  out.push(')');
  out
}

fn code(text: &str) -> String {
  format!("```pact\n{text}\n```")
}

/// Looks up the Hindley-Milner inferred type of an unannotated `let`/`let*`
/// binding by matching its name and initializer start position.
pub(crate) fn inferred_local<'a>(
  entry: &'a crate::analysis::Entry,
  model: &crate::model::FileModel,
  local: &crate::model::Local,
) -> Option<&'a kda_pact_repl::check::LocalType> {
  let val_span = local.value.as_ref()?;
  let pos = model.lines.position(&model.text, val_span.start);
  entry.analysis.modules.iter().find_map(|m| {
    m.locals.iter().find(|lt| {
      *lt.name == local.name && model.lines.line_col_position(&model.text, lt.value_span.start) == pos && lt.ty != "*"
    })
  })
}

fn inferred_local_type(s: &Snapshot, file: FileId, local: &crate::model::Local) -> Option<String> {
  let model = s.ws.model(file);
  local.value.as_ref()?;
  let profile = s.config.target_profile();
  let entry = s.analyses.get(&s.ws, file, &profile, s.config.lower_options());
  inferred_local(&entry, model, local).map(|lt| lt.ty.clone())
}

/// Computes capabilities transitively composed or required by `def`'s direct
/// capabilities inside its own module.
fn transitive_caps(ws: &Workspace, file: FileId, def: &Def) -> Vec<String> {
  let Some(m) = def.module else {
    return Vec::new();
  };
  let model = ws.model(file);
  let mut direct = std::collections::BTreeSet::new();
  let mut queue: Vec<String> = Vec::new();
  for cap in def.requires.iter().chain(&def.composes).chain(&def.acquires) {
    if direct.insert(cap.clone()) {
      queue.push(cap.clone());
    }
  }
  let mut seen = direct.clone();
  let mut extra = Vec::new();
  while let Some(name) = queue.pop() {
    let Some(d_idx) = model.def_in(Some(m), &name) else {
      continue;
    };
    let cap_def = &model.defs[d_idx as usize];
    for nested in cap_def.composes.iter().chain(&cap_def.requires) {
      if seen.insert(nested.clone()) {
        extra.push(nested.clone());
        queue.push(nested.clone());
      }
    }
  }
  extra
}

/// What the checker knows of a definition, if its module checked.
pub(crate) fn inferred(s: &Snapshot, file: FileId, def: u32) -> Option<Member> {
  let ws = &s.ws;
  let d = ws.def(file, def);
  let module = ws.module_decl(file, d.module?);
  let profile = s.config.target_profile();
  let entry = s.analyses.get(ws, file, &profile, s.config.lower_options());
  let analyzed = entry.module(&module.name)?;
  analyzed.interface.member(&d.name).cloned()
}

/// The types inference fixed for a member's parameters that declare none.
pub(crate) fn inferred_params(member: &Member) -> Vec<Option<Type>> {
  member
    .callable()
    .map(|c| c.params.iter().map(|p| p.ty.inferred.clone()).collect())
    .unwrap_or_default()
}

/// The type inference fixed for a member's result (a constant's own type)
/// where it declares none.
pub(crate) fn inferred_result(member: &Member) -> Option<Type> {
  match &member.kind {
    MemberKind::Constant { ty, .. } => ty.inferred.clone(),
    _ => member.callable()?.result.inferred.clone(),
  }
}

/// A member's type as declared and inferred: `string -> decimal -> string`,
/// `() -> integer` for no parameters, a constant's or table's own type, `*`
/// where neither fixes one. `None` for a schema, which has no type of its own.
#[must_use]
pub fn member_type(member: &Member) -> Option<String> {
  let show = |t: &kda_pact_typecheck::Typed| t.get().map_or_else(|| "*".to_owned(), ToString::to_string);
  let callable = |c: &kda_pact_typecheck::Callable, result: String| {
    let params = if c.params.is_empty() {
      "()".to_owned()
    } else {
      c.params.iter().map(|p| show(&p.ty)).collect::<Vec<_>>().join(" -> ")
    };
    format!("{params} -> {result}")
  };
  match &member.kind {
    MemberKind::Function(c) | MemberKind::Pact { callable: c, .. } => Some(callable(c, show(&c.result))),
    // What acquiring one gives is a capability, whatever its body returns.
    MemberKind::Capability { callable: c, .. } => Some(callable(c, "capability".to_owned())),
    MemberKind::Constant { ty, .. } => Some(show(ty)),
    MemberKind::Table(schema) => Some(format!("table{{{}}}", schema.name.name)),
    MemberKind::Schema(_) => None,
  }
}

/// A member as a list of members shows it under its name: a callable's
/// named parameters and its result, `(from:string amount:decimal) -> string`,
/// a capability's parameters alone, and otherwise its type.
#[must_use]
pub fn member_signature(member: &Member) -> Option<String> {
  let show = |t: &kda_pact_typecheck::Typed| t.get().map_or_else(|| "*".to_owned(), ToString::to_string);
  let params = |c: &kda_pact_typecheck::Callable| {
    let named: Vec<String> = c.params.iter().map(|p| format!("{}:{}", p.name, show(&p.ty))).collect();
    format!("({})", named.join(" "))
  };
  match &member.kind {
    MemberKind::Function(c) | MemberKind::Pact { callable: c, .. } => {
      Some(format!("{} -> {}", params(c), show(&c.result)))
    },
    MemberKind::Capability { callable: c, .. } => Some(params(c)),
    MemberKind::Constant { .. } | MemberKind::Table(_) | MemberKind::Schema(_) => member_type(member),
  }
}

/// A markdown link to where `span` of `file` is.
pub(crate) fn link(ws: &Workspace, file: FileId, span: &crate::model::Span) -> String {
  let f = ws.file(file);
  let at = f.model.range(span).start;
  let name = f
    .path
    .as_ref()
    .and_then(|p| p.file_name())
    // A document with no path (a module's code read back from a chain) is
    // named by the last part of its URI.
    .map_or_else(
      || f.uri.as_str().rsplit('/').next().unwrap_or_default().to_owned(),
      |n| n.to_string_lossy().into_owned(),
    );
  format!("[{name}:{}]({}#L{})", at.line + 1, f.uri.as_str(), at.line + 1)
}

fn describe_def(s: &Snapshot, f: FileId, d: u32) -> String {
  let ws = &s.ws;
  let def = ws.def(f, d);
  let model = ws.model(f);
  let mut out = code(&signature(def));
  if let Some(ty) = inferred(s, f, d).as_ref().and_then(member_type) {
    let _ = write!(out, "\n\n`{ty}`");
  }
  if def.kind == DefKind::Deftable
    && let Some(schema) = &def.ty
    && let Some(Resolved::Def(sf, sd)) = ws.lookup_name(f, def.span.start, schema)
  {
    let _ = write!(out, "\n\n{}", code(&signature(ws.def(sf, sd))));
  }
  if def.kind == DefKind::Defconst
    && let Some(value) = &def.value
  {
    let _ = write!(out, "\n\nvalue: `{}`", model.slice(value));
  }
  if let Some(meta) = &def.meta {
    let what = if meta.starts_with("@event") {
      "an event: acquiring it emits it".to_owned()
    } else if meta.split_whitespace().count() > 1 {
      "managed: installed with a resource its manager function debits".to_owned()
    } else {
      "managed: acquired at most once per installation".to_owned()
    };
    let _ = write!(out, "\n\n{what}");
  }
  if !def.requires.is_empty() {
    let _ = write!(out, "\n\nrequires `{}`", def.requires.join("`, `"));
  }
  if !def.composes.is_empty() {
    let _ = write!(out, "\n\ncomposes `{}`", def.composes.join("`, `"));
  }
  if !def.acquires.is_empty() {
    let _ = write!(out, "\n\nacquires `{}`", def.acquires.join("`, `"));
  }
  let transitive = transitive_caps(ws, f, def);
  if !transitive.is_empty() {
    let _ = write!(out, "\n\ntransitive capabilities: `{}`", transitive.join("`, `"));
  }
  if def.kind == DefKind::Definit {
    out.push_str(
      "\n\nModule constructor run once at deployment (Kadena L1: `defun init`, Midnight Compact: `constructor`).",
    );
  }
  if let Some(m) = def.module {
    let _ = write!(out, "\n\nin `{}`", ws.module_decl(f, m).name);
  }
  if let Some(docs) = &def.docs {
    let _ = write!(out, "\n\n{docs}");
  }
  let _ = write!(out, "\n\n{}", link(ws, f, &def.name_span));
  out
}

fn describe_module(ws: &Workspace, f: FileId, m: u32) -> String {
  let decl = ws.module_decl(f, m);
  let model = ws.model(f);
  let head = if decl.interface {
    format!("(interface {})", decl.name)
  } else {
    match &decl.governance {
      Some(g) => format!("(module {} {g})", decl.name),
      None => format!("(module {})", decl.name),
    }
  };
  let mut out = code(&head);
  if let Some(g) = &decl.governance {
    if g.starts_with('"') {
      let _ = write!(out, "\n\ngoverned by the keyset {g}");
    } else {
      let _ = write!(out, "\n\ngoverned by the capability `{g}`");
    }
  }
  if !decl.implements.is_empty() {
    let names: Vec<String> = decl.implements.iter().map(|(n, _)| format!("`{n}`")).collect();
    let _ = write!(out, "\n\nimplements {}", names.join(", "));
  }
  let count = |k: DefKind| decl.defs.clone().filter(|&d| model.defs[d as usize].kind == k).count();
  let parts: Vec<String> = [
    (DefKind::Defun, "functions"),
    (DefKind::Defcircuit, "circuits"),
    (DefKind::Defcap, "capabilities"),
    (DefKind::Defpact, "defpacts"),
    (DefKind::Defschema, "schemas"),
    (DefKind::Deftable, "tables"),
    (DefKind::Defledger, "ledgers"),
    (DefKind::Defenum, "enums"),
    (DefKind::Defconst, "constants"),
  ]
  .into_iter()
  .filter_map(|(k, what)| {
    let n = count(k);
    (n > 0).then(|| format!("{n} {what}"))
  })
  .collect();
  if !parts.is_empty() {
    let _ = write!(out, "\n\n{}", parts.join(", "));
  }
  if let Some(docs) = &decl.docs {
    let _ = write!(out, "\n\n{docs}");
  }
  let _ = write!(out, "\n\n{}", link(ws, f, &decl.name_span));
  out
}

pub(crate) fn describe(s: &Snapshot, symbol: Resolved, name: &str) -> Option<String> {
  let ws = &s.ws;
  Some(match symbol {
    Resolved::Native => docs::markdown(name).or_else(|| extended_form_doc(name))?.to_owned(),
    Resolved::Def(f, d) => describe_def(s, f, d),
    Resolved::Local(f, l) => {
      let local = ws.local(f, l);
      let inferred_ty = if local.ty.is_none() {
        inferred_local_type(s, f, local)
      } else {
        None
      };
      let ty_label = local.ty.as_deref().or(inferred_ty.as_deref());
      let mut out = code(&match ty_label {
        Some(ty) => format!("{}:{ty}", local.name),
        None => local.name.clone(),
      });
      let what = match local.kind {
        LocalKind::Param => match local.def {
          Some(d) => format!("parameter of `{}`", ws.def(f, d).name),
          None => "parameter".to_owned(),
        },
        LocalKind::Let => {
          if local.ty.is_none() && inferred_ty.is_some() {
            "let binding (inferred)".to_owned()
          } else {
            "let binding".to_owned()
          }
        },
        LocalKind::Lambda => "lambda parameter".to_owned(),
        LocalKind::Bind => "bound from an object field".to_owned(),
      };
      let _ = write!(out, "\n\n{what}");
      out
    },
    Resolved::Module(f, m) => describe_module(ws, f, m),
    Resolved::Keyset(f, k) => {
      let name = &ws.model(f).keysets[k as usize].name;
      let mut out = code(&format!("keyset \"{name}\""));
      if let Some((df, dk)) = ws.keyset_refs(name).into_iter().next()
        && ws.model(df).keysets[dk as usize].define
      {
        let _ = write!(
          out,
          "\n\ndefined by `define-keyset` at {}",
          link(ws, df, &ws.model(df).keysets[dk as usize].span)
        );
      }
      out
    },
    Resolved::TypeName => extended_type_doc(name).map_or_else(|| code(&format!("type {name}")), str::to_owned),
    Resolved::Namespace => code(&format!("namespace {name}")),
  })
}

fn ledger_qualified_op<'a>(model: &'a FileModel, token: SyntaxToken<'a>) -> Option<&'a str> {
  if !model.parse_options.syntax_sugars || token.kind() != K::Ident {
    return None;
  }
  let idx = token.index as usize;
  let tokens = &model.parse.tokens;
  let prev = (0..idx).rev().find(|&i| !tokens.kinds[i].is_trivia())?;
  if tokens.kinds[prev] != K::Dot {
    return None;
  }
  let mod_tok = (0..prev).rev().find(|&i| !tokens.kinds[i].is_trivia())?;
  (tokens.kinds[mod_tok] == K::Ident && tokens.text(&model.text, mod_tok) == "ledger").then_some(token.text())
}

fn extended_keyword_hover(model: &FileModel, token: SyntaxToken<'_>) -> Option<&'static str> {
  if !model.parse_options.syntax_sugars || token.kind() != K::Ident {
    return None;
  }
  match token.text() {
    "defcircuit" | "defledger" | "definit" | "defenum" | "match" | "witness" => extended_form_doc(token.text()),
    _ => None,
  }
}

pub(crate) fn hover(s: &Snapshot, p: &HoverParams) -> Option<Hover> {
  let ws = &s.ws;
  let (file, offset) = locate(ws, &p.text_document_position_params)?;
  let model = ws.model(file);
  let token = model.token_at(offset)?;
  if let Some(op) = ledger_qualified_op(model, token)
    && let Some(doc) = ledger_op_doc(op)
  {
    let span = token.offset()..token.offset() + crate::lines::to_u32(token.text().len());
    return Some(Hover {
      contents: HoverContents::Markup(MarkupContent {
        kind: MarkupKind::Markdown,
        value: doc.to_owned(),
      }),
      range: Some(model.range(&span)),
    });
  }
  if let Some(symbol) = ws.symbol_at(file, offset) {
    let span = match symbol {
      Resolved::Keyset(f, k) if f == file => model.keysets[k as usize].span.clone(),
      _ => token.offset()..token.offset() + crate::lines::to_u32(token.text().len()),
    };
    return describe(s, symbol, token.text()).map(|value| Hover {
      contents: HoverContents::Markup(MarkupContent {
        kind: MarkupKind::Markdown,
        value,
      }),
      range: Some(model.range(&span)),
    });
  }
  let doc = extended_keyword_hover(model, token)?;
  let span = token.offset()..token.offset() + crate::lines::to_u32(token.text().len());
  Some(Hover {
    contents: HoverContents::Markup(MarkupContent {
      kind: MarkupKind::Markdown,
      value: doc.to_owned(),
    }),
    range: Some(model.range(&span)),
  })
}

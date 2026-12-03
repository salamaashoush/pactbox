//! Parsing and target validation for `@model` target directives.
//!
//! Target metadata lives inside standard Pact `@model [...]` annotations so
//! modules remain 100% parseable and runnable on Kadena L1. Directives whose
//! heads are not in [`TARGET_DIRECTIVE_HEADS`] (such as SMT `property`,
//! `invariant`, and `defproperty` forms) are left untouched.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use kda_pact_ir::{
  Body, Builtin, ConstValue, Def, Expr, ExprId, LedgerKind, Model, Module, Name, NameKind, Prop, PropAtom, PropKind,
  Punct, Span, Step,
};
use serde::{Deserialize, Serialize};

use crate::profile::{
  CurveKind, DIAG_TARGET_INCOMPATIBLE, DIAG_ZK_META_SYNTAX, DIAG_ZK_UNBOUNDED, NumericModel, TargetDiagnostic,
  TargetId, TargetProfile,
};

/// Canonical allowlist of `@model` directive heads owned by `kda-pact-target`.
pub const TARGET_DIRECTIVE_HEADS: &[&str] = &[
  // Module-level directives
  "target",
  "targets",
  "zk-system",
  "ledger-table",
  "private-table",
  "nullifier-table",
  // Schema-level directives (also shared with functions where applicable)
  "private",
  "public",
  "field-bits",
  // Function / defpact / step-level directives
  "zk",
  "witness",
  "circuit-bound",
  "constructor",
];

/// Returns `true` if `head` is a recognized target metadata directive.
#[must_use]
pub fn is_target_directive(head: &str) -> bool {
  TARGET_DIRECTIVE_HEADS.contains(&head)
}

/// Zero-knowledge proving system declared via `(zk-system ...)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ZkSystem {
  Groth16Bn254,
  UltraHonkBn254,
  MidnightPlonk,
}

impl ZkSystem {
  /// Parses a canonical proving system name.
  #[must_use]
  pub fn parse(name: &str) -> Option<Self> {
    match name {
      "groth16-bn254" => Some(Self::Groth16Bn254),
      "ultrahonk-bn254" | "ultra-honk-bn254" => Some(Self::UltraHonkBn254),
      "midnight-plonk" => Some(Self::MidnightPlonk),
      _ => None,
    }
  }

  /// Elliptic curve associated with this proving system.
  #[must_use]
  pub const fn curve(self) -> CurveKind {
    match self {
      Self::Groth16Bn254 | Self::UltraHonkBn254 => CurveKind::Bn254,
      Self::MidnightPlonk => CurveKind::Bls12_381,
    }
  }

  /// Canonical kebab-case name.
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Groth16Bn254 => "groth16-bn254",
      Self::UltraHonkBn254 => "ultrahonk-bn254",
      Self::MidnightPlonk => "midnight-plonk",
    }
  }
}

impl fmt::Display for ZkSystem {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.as_str())
  }
}

/// Target ledger ADT backing a Pact table on ADT-based targets such as Midnight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TableAdt {
  Map,
  Cell,
  Counter,
  Set,
  List,
  MerkleTree { depth: u8 },
  HistoricMerkleTree { depth: u8 },
}

/// Privacy / storage role assigned to a Pact table at the module level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TableRole {
  Ledger,
  Private,
  Nullifier,
}

/// Generic structured value parsed from `{ 'key: value, ... }` option maps in
/// `@model` target directives.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MetaValue {
  String(String),
  Integer(i64),
  Bool(bool),
  List(Vec<MetaValue>),
  Map(BTreeMap<String, MetaValue>),
}

/// Parsed module-level metadata for a single table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableMeta {
  pub name: String,
  pub role: TableRole,
  pub adt: Option<TableAdt>,
  pub options: BTreeMap<String, MetaValue>,
}

/// Explicit bit-width constraint for a field or parameter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldBits {
  pub field: String,
  pub bits: u16,
}

/// Parsed `@model` target metadata for a `defschema`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaMeta {
  pub private_fields: BTreeSet<String>,
  pub public_fields: BTreeSet<String>,
  pub field_bits: BTreeMap<String, u16>,
  pub default_field_bits: Option<u16>,
  pub all_private: bool,
  pub all_public: bool,
}

impl SchemaMeta {
  /// Returns `true` if `field` is classified as private under this schema.
  #[must_use]
  pub fn is_field_private(&self, field: &str) -> bool {
    if self.private_fields.contains(field) {
      return true;
    }
    if self.public_fields.contains(field) {
      return false;
    }
    self.all_private
  }
}

/// Circuit resource and unrolling bounds declared via `(circuit-bound ...)`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CircuitBounds {
  pub max_steps: Option<u32>,
  pub max_constraints: Option<u64>,
  pub max_list_len: Option<u32>,
  pub max_loop_iters: Option<u32>,
  pub custom: BTreeMap<String, u64>,
}

/// Parsed `@model` target metadata for a `defun`, `defpact`, `defcap`, or
/// `defpact` step.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZkFnMeta {
  pub is_zk: bool,
  pub is_public: bool,
  pub is_private: bool,
  pub witness_params: BTreeSet<String>,
  pub public_params: BTreeSet<String>,
  pub circuit_bounds: Option<CircuitBounds>,
  pub field_bits: BTreeMap<String, u16>,
  pub default_field_bits: Option<u16>,
}

/// All target metadata extracted from a [`Module`]'s `@model` annotations.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleMeta {
  pub targets: Vec<TargetId>,
  pub zk_system: Option<ZkSystem>,
  pub tables: BTreeMap<String, TableMeta>,
  pub schemas: BTreeMap<String, SchemaMeta>,
  pub functions: BTreeMap<String, ZkFnMeta>,
  pub steps: BTreeMap<(String, u32), ZkFnMeta>,
  pub constructor: Option<String>,
}

impl ModuleMeta {
  /// Returns `true` if `table_name` is explicitly declared as a `private-table`.
  #[must_use]
  pub fn is_table_private(&self, table_name: &str) -> bool {
    self
      .tables
      .get(table_name)
      .is_some_and(|t| t.role == TableRole::Private)
  }

  /// Returns `true` if `table_name` is explicitly declared as a `nullifier-table`.
  #[must_use]
  pub fn is_table_nullifier(&self, table_name: &str) -> bool {
    self
      .tables
      .get(table_name)
      .is_some_and(|t| t.role == TableRole::Nullifier)
  }

  /// Returns `true` if `table_name` is explicitly declared as a `ledger-table`.
  #[must_use]
  pub fn is_table_ledger(&self, table_name: &str) -> bool {
    self.tables.get(table_name).is_some_and(|t| t.role == TableRole::Ledger)
  }

  /// Returns `true` if this module is compatible with `target` according to its
  /// declared `(target ...)` / `(targets ...)` metadata (empty means unrestricted).
  #[must_use]
  pub fn supports_target(&self, target: &TargetId) -> bool {
    self.targets.is_empty() || self.targets.contains(target)
  }

  /// Returns `true` if any ZK-specific annotation is present on the module,
  /// tables, schemas, functions, or steps.
  #[must_use]
  pub fn has_zk_annotations(&self) -> bool {
    self.zk_system.is_some()
      || self
        .tables
        .values()
        .any(|t| matches!(t.role, TableRole::Private | TableRole::Nullifier) || t.adt.is_some())
      || self
        .schemas
        .values()
        .any(|s| s.all_private || !s.private_fields.is_empty() || !s.field_bits.is_empty())
      || self
        .functions
        .values()
        .chain(self.steps.values())
        .any(|f| f.is_zk || !f.witness_params.is_empty() || f.circuit_bounds.is_some())
  }
}

/// A model tree element with brace-delimited runs grouped, mirroring
/// `kda-pact-verify`'s `@model` grouping.
#[derive(Clone, Debug)]
enum Item<'a> {
  Tree(&'a Prop),
  Brace(Vec<Item<'a>>, Span),
}

impl Item<'_> {
  fn span(&self) -> &Span {
    match self {
      Self::Tree(p) => &p.span,
      Self::Brace(_, s) => s,
    }
  }

  fn punct(&self) -> Option<&Punct> {
    match self {
      Self::Tree(Prop {
        kind: PropKind::Atom(PropAtom::Punct(p)),
        ..
      }) => Some(p),
      _ => None,
    }
  }

  fn ident_or_string(&self) -> Option<&str> {
    match self {
      Self::Tree(Prop {
        kind: PropKind::Atom(PropAtom::Name(s) | PropAtom::String(s) | PropAtom::Symbol(s)),
        ..
      }) => Some(s),
      _ => None,
    }
  }

  fn integer_i64(&self) -> Option<i64> {
    match self {
      Self::Tree(Prop {
        kind: PropKind::Atom(PropAtom::Integer(i)),
        ..
      }) => i.to_i64(),
      _ => None,
    }
  }

  fn bool_val(&self) -> Option<bool> {
    match self {
      Self::Tree(Prop {
        kind: PropKind::Atom(PropAtom::Bool(b)),
        ..
      }) => Some(*b),
      _ => None,
    }
  }
}

/// Groups flattened `{ ... }` `PropAtom::Punct` runs into `Item::Brace` nodes.
fn group_braces<'a>(items: &'a [Prop]) -> Result<Vec<Item<'a>>, TargetDiagnostic> {
  let mut stack: Vec<(Vec<Item<'a>>, Option<&'a Prop>)> = vec![(Vec::new(), None)];
  for p in items {
    match &p.kind {
      PropKind::Atom(PropAtom::Punct(Punct::LBrace)) => stack.push((Vec::new(), Some(p))),
      PropKind::Atom(PropAtom::Punct(Punct::RBrace)) => {
        if stack.len() <= 1 {
          return Err(
            TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "unexpected closing brace `}` in @model directive")
              .with_span(p.span.clone()),
          );
        }
        let Some((inner, open)) = stack.pop() else {
          continue;
        };
        let start = open.map_or_else(|| p.span.clone(), |o| o.span.clone());
        let span = Span {
          source: start.source,
          start: start.start,
          end: p.span.end,
        };
        if let Some(top) = stack.last_mut() {
          top.0.push(Item::Brace(inner, span));
        }
      },
      _ => {
        if let Some(top) = stack.last_mut() {
          top.0.push(Item::Tree(p));
        }
      },
    }
  }
  if stack.len() > 1 {
    let open_span = stack
      .last()
      .and_then(|(_, open)| open.map(|o| o.span.clone()))
      .unwrap_or_default();
    return Err(TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "unclosed `{` in @model directive").with_span(open_span));
  }
  Ok(stack.pop().map_or_else(Vec::new, |(v, _)| v))
}

/// Strips consistent comma separators from a list of grouped items, tolerating
/// either all-comma-separated or whitespace-separated lists.
fn normalize_commas<'a>(items: Vec<Item<'a>>, span: &Span) -> Result<Vec<Item<'a>>, TargetDiagnostic> {
  let is_comma = |item: &Item<'_>| item.punct() == Some(&Punct::Comma);
  if items.len() >= 2 && is_comma(&items[1]) {
    let mut out = Vec::new();
    let mut it = items.into_iter();
    while let Some(x) = it.next() {
      if is_comma(&x) {
        return Err(
          TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "unexpected comma in @model list").with_span(x.span().clone()),
        );
      }
      out.push(x);
      match it.next() {
        None => return Ok(out),
        Some(c) if is_comma(&c) => {},
        Some(other) => {
          return Err(
            TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "inconsistent comma separation in @model list")
              .with_span(other.span().clone()),
          );
        },
      }
    }
    return Ok(out);
  }
  if items.iter().any(is_comma) {
    return Err(
      TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "inconsistent comma separation in @model list")
        .with_span(span.clone()),
    );
  }
  Ok(items)
}

/// Collects top-level model items, reporting malformed brace balancing as
/// `DIAG_ZK_META_SYNTAX`.
fn top_level_items<'a>(model: &'a Model, diags: &mut Vec<TargetDiagnostic>) -> Vec<Item<'a>> {
  let grouped = match group_braces(&model.props) {
    Ok(g) => g,
    Err(err) => {
      diags.push(err);
      return Vec::new();
    },
  };
  let Ok(normalized) = normalize_commas(grouped, &model.span) else {
    // Fall back to filtering commas so target directives still parse even if an
    // unrelated SMT property nearby has unusual formatting.
    return model
      .props
      .iter()
      .filter(|p| !matches!(p.kind, PropKind::Atom(PropAtom::Punct(Punct::Comma))))
      .map(Item::Tree)
      .collect();
  };
  normalized
}

fn parse_option_map(fields: &[Item<'_>], span: &Span) -> Result<BTreeMap<String, MetaValue>, TargetDiagnostic> {
  let mut out = BTreeMap::new();
  let mut rest = fields;
  while !rest.is_empty() {
    let [key, colon, value, tail @ ..] = rest else {
      return Err(
        TargetDiagnostic::error(
          DIAG_ZK_META_SYNTAX,
          "expected `'key: value` pairs inside `{ ... }` option map",
        )
        .with_span(span.clone()),
      );
    };
    if colon.punct() != Some(&Punct::Colon) {
      return Err(
        TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "expected `:` after option map key")
          .with_span(colon.span().clone()),
      );
    }
    let Some(k) = key.ident_or_string() else {
      return Err(
        TargetDiagnostic::error(
          DIAG_ZK_META_SYNTAX,
          "option map key must be a symbol, string, or identifier",
        )
        .with_span(key.span().clone()),
      );
    };
    let parsed_val = parse_meta_value(value)?;
    out.insert(k.to_owned(), parsed_val);
    rest = match tail {
      [] => &[],
      [comma, more @ ..] if comma.punct() == Some(&Punct::Comma) => more,
      [other, ..] => {
        return Err(
          TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "expected `,` between option map entries")
            .with_span(other.span().clone()),
        );
      },
    };
  }
  Ok(out)
}

fn parse_meta_value(item: &Item<'_>) -> Result<MetaValue, TargetDiagnostic> {
  match item {
    Item::Brace(fields, span) => Ok(MetaValue::Map(parse_option_map(fields, span)?)),
    Item::Tree(prop) => match &prop.kind {
      PropKind::Atom(atom) => match atom {
        PropAtom::String(s) | PropAtom::Symbol(s) | PropAtom::Name(s) => Ok(MetaValue::String(s.to_string())),
        PropAtom::Integer(i) => i.to_i64().map(MetaValue::Integer).ok_or_else(|| {
          TargetDiagnostic::error(
            DIAG_ZK_META_SYNTAX,
            format!("integer `{i}` in @model option map exceeds 64-bit signed range"),
          )
          .with_span(prop.span.clone())
        }),
        PropAtom::Bool(b) => Ok(MetaValue::Bool(*b)),
        PropAtom::Decimal(_) | PropAtom::InvalidNumber(_) | PropAtom::Punct(_) | PropAtom::Keyword(_) => Err(
          TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "unsupported value in @model option map")
            .with_span(prop.span.clone()),
        ),
      },
      PropKind::List(items) => {
        let grouped = group_braces(items)?;
        let normalized = normalize_commas(grouped, &prop.span)?;
        let vals = normalized.iter().map(parse_meta_value).collect::<Result<Vec<_>, _>>()?;
        Ok(MetaValue::List(vals))
      },
      PropKind::Seq(_) => Err(
        TargetDiagnostic::error(
          DIAG_ZK_META_SYNTAX,
          "unexpected parenthesised expression inside @model option map",
        )
        .with_span(prop.span.clone()),
      ),
    },
  }
}

fn parse_ident_list(args: &[Item<'_>], directive: &str, span: &Span) -> Result<Vec<String>, TargetDiagnostic> {
  if args.is_empty() {
    return Err(
      TargetDiagnostic::error(
        DIAG_ZK_META_SYNTAX,
        format!("`({directive} ...)` expects at least one identifier"),
      )
      .with_span(span.clone()),
    );
  }
  if let [
    Item::Tree(Prop {
      kind: PropKind::List(items),
      span: list_span,
    }),
  ] = args
  {
    let grouped = group_braces(items)?;
    let normalized = normalize_commas(grouped, list_span)?;
    if normalized.is_empty() {
      return Err(
        TargetDiagnostic::error(
          DIAG_ZK_META_SYNTAX,
          format!("`({directive} [...])` list cannot be empty"),
        )
        .with_span(list_span.clone()),
      );
    }
    return normalized
      .iter()
      .map(|item| {
        item.ident_or_string().map(str::to_owned).ok_or_else(|| {
          TargetDiagnostic::error(
            DIAG_ZK_META_SYNTAX,
            format!("expected identifier or symbol in `({directive} ...)`"),
          )
          .with_span(item.span().clone())
        })
      })
      .collect();
  }
  args
    .iter()
    .map(|item| {
      item.ident_or_string().map(str::to_owned).ok_or_else(|| {
        TargetDiagnostic::error(
          DIAG_ZK_META_SYNTAX,
          format!("expected identifier or symbol in `({directive} ...)`"),
        )
        .with_span(item.span().clone())
      })
    })
    .collect()
}

fn parse_bits_u16(val: i64, span: &Span) -> Result<u16, TargetDiagnostic> {
  if !(1..=256).contains(&val) {
    return Err(
      TargetDiagnostic::error(
        DIAG_ZK_META_SYNTAX,
        format!("`field-bits` width must be between 1 and 256, found {val}"),
      )
      .with_span(span.clone()),
    );
  }
  u16::try_from(val).map_err(|_| {
    TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, format!("invalid `field-bits` width {val}")).with_span(span.clone())
  })
}

fn parse_field_bits_directive(
  args: &[Item<'_>],
  span: &Span,
  field_bits: &mut BTreeMap<String, u16>,
  default_field_bits: &mut Option<u16>,
) -> Result<(), TargetDiagnostic> {
  match args {
    [single] if single.integer_i64().is_some() => {
      let bits = parse_bits_u16(single.integer_i64().unwrap_or(0), single.span())?;
      *default_field_bits = Some(bits);
      Ok(())
    },
    [Item::Brace(fields, brace_span)] => {
      let map = parse_option_map(fields, brace_span)?;
      if map.is_empty() {
        return Err(
          TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "`(field-bits { ... })` cannot be empty")
            .with_span(brace_span.clone()),
        );
      }
      for (k, v) in map {
        let MetaValue::Integer(n) = v else {
          return Err(
            TargetDiagnostic::error(
              DIAG_ZK_META_SYNTAX,
              format!("`field-bits` width for `{k}` must be an integer"),
            )
            .with_span(brace_span.clone()),
          );
        };
        let bits = parse_bits_u16(n, brace_span)?;
        field_bits.insert(k, bits);
      }
      Ok(())
    },
    [field, bits_item] => {
      let Some(field_name) = field.ident_or_string() else {
        return Err(
          TargetDiagnostic::error(
            DIAG_ZK_META_SYNTAX,
            "first argument to `(field-bits field bits)` must be a field name",
          )
          .with_span(field.span().clone()),
        );
      };
      let Some(raw) = bits_item.integer_i64() else {
        return Err(
          TargetDiagnostic::error(
            DIAG_ZK_META_SYNTAX,
            "second argument to `(field-bits field bits)` must be an integer bit width",
          )
          .with_span(bits_item.span().clone()),
        );
      };
      let bits = parse_bits_u16(raw, bits_item.span())?;
      field_bits.insert(field_name.to_owned(), bits);
      Ok(())
    },
    _ => Err(
      TargetDiagnostic::error(
        DIAG_ZK_META_SYNTAX,
        "expected `(field-bits bits)`, `(field-bits field bits)`, or `(field-bits { 'field: bits })`",
      )
      .with_span(span.clone()),
    ),
  }
}

fn parse_table_adt(options: &BTreeMap<String, MetaValue>, span: &Span) -> Result<Option<TableAdt>, TargetDiagnostic> {
  let Some(adt_val) = options.get("adt") else {
    return Ok(None);
  };
  let MetaValue::String(kind) = adt_val else {
    return Err(
      TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "`'adt` option must be a symbol or string").with_span(span.clone()),
    );
  };
  let adt = match kind.as_str() {
    "map" => TableAdt::Map,
    "cell" => TableAdt::Cell,
    "counter" => TableAdt::Counter,
    "set" => TableAdt::Set,
    "list" => TableAdt::List,
    "merkle-tree" | "historic-merkle-tree" => {
      let depth = match options.get("depth") {
        Some(MetaValue::Integer(d)) if (1..=64).contains(d) => u8::try_from(*d).unwrap_or(32),
        Some(_) => {
          return Err(
            TargetDiagnostic::error(
              DIAG_ZK_META_SYNTAX,
              format!("`'depth` for `'{kind}` must be an integer between 1 and 64"),
            )
            .with_span(span.clone()),
          );
        },
        None => 32,
      };
      if kind == "merkle-tree" {
        TableAdt::MerkleTree { depth }
      } else {
        TableAdt::HistoricMerkleTree { depth }
      }
    },
    other => {
      return Err(
        TargetDiagnostic::error(
          DIAG_ZK_META_SYNTAX,
          format!(
            "unknown table `'adt` `{other}`; expected one of `map`, `cell`, `counter`, `set`, `list`, `merkle-tree`, `historic-merkle-tree`"
          ),
        )
        .with_span(span.clone()),
      );
    },
  };
  Ok(Some(adt))
}

fn parse_table_directive(
  role: TableRole,
  head: &str,
  args: &[Item<'_>],
  span: &Span,
) -> Result<TableMeta, TargetDiagnostic> {
  let (name_item, opt_map) = match args {
    [name] => (name, None),
    [name, Item::Brace(fields, brace_span)] => (name, Some((fields.as_slice(), brace_span))),
    _ => {
      return Err(
        TargetDiagnostic::error(
          DIAG_ZK_META_SYNTAX,
          format!("expected `({head} table-name)` or `({head} table-name {{ ... }})`"),
        )
        .with_span(span.clone()),
      );
    },
  };
  let Some(name) = name_item.ident_or_string() else {
    return Err(
      TargetDiagnostic::error(
        DIAG_ZK_META_SYNTAX,
        format!("first argument to `({head} ...)` must be a table name"),
      )
      .with_span(name_item.span().clone()),
    );
  };
  let options = match opt_map {
    Some((fields, brace_span)) => parse_option_map(fields, brace_span)?,
    None => BTreeMap::new(),
  };
  let adt = parse_table_adt(&options, span)?;
  Ok(TableMeta {
    name: name.to_owned(),
    role,
    adt,
    options,
  })
}

fn apply_bound_entry(bounds: &mut CircuitBounds, key: &str, val: i64, span: &Span) -> Result<(), TargetDiagnostic> {
  if val <= 0 {
    return Err(
      TargetDiagnostic::error(
        DIAG_ZK_META_SYNTAX,
        format!("`circuit-bound` `{key}` must be a positive integer, found {val}"),
      )
      .with_span(span.clone()),
    );
  }
  let val_u64 = u64::try_from(val).map_err(|_| {
    TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, format!("invalid bound value {val}")).with_span(span.clone())
  })?;
  match key {
    "max-steps" | "steps" => {
      bounds.max_steps = Some(u32::try_from(val_u64).map_err(|_| {
        TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, format!("`{key}` exceeds u32 range")).with_span(span.clone())
      })?);
    },
    "max-constraints" | "constraints" => {
      bounds.max_constraints = Some(val_u64);
    },
    "max-list-len" | "list-len" => {
      bounds.max_list_len = Some(u32::try_from(val_u64).map_err(|_| {
        TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, format!("`{key}` exceeds u32 range")).with_span(span.clone())
      })?);
    },
    "max-loop-iters" | "loop-iters" | "unroll" => {
      bounds.max_loop_iters = Some(u32::try_from(val_u64).map_err(|_| {
        TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, format!("`{key}` exceeds u32 range")).with_span(span.clone())
      })?);
    },
    other => {
      bounds.custom.insert(other.to_owned(), val_u64);
    },
  }
  Ok(())
}

fn parse_circuit_bound(args: &[Item<'_>], span: &Span, bounds: &mut CircuitBounds) -> Result<(), TargetDiagnostic> {
  match args {
    [single] if single.integer_i64().is_some() => apply_bound_entry(
      bounds,
      "max-constraints",
      single.integer_i64().unwrap_or(0),
      single.span(),
    ),
    [Item::Brace(fields, brace_span)] => {
      let map = parse_option_map(fields, brace_span)?;
      if map.is_empty() {
        return Err(
          TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "`(circuit-bound { ... })` cannot be empty")
            .with_span(brace_span.clone()),
        );
      }
      for (k, v) in map {
        let MetaValue::Integer(n) = v else {
          return Err(
            TargetDiagnostic::error(
              DIAG_ZK_META_SYNTAX,
              format!("`circuit-bound` entry `{k}` must be a positive integer"),
            )
            .with_span(brace_span.clone()),
          );
        };
        apply_bound_entry(bounds, &k, n, brace_span)?;
      }
      Ok(())
    },
    [key_item, val_item] => {
      let Some(key) = key_item.ident_or_string() else {
        return Err(
          TargetDiagnostic::error(
            DIAG_ZK_META_SYNTAX,
            "first argument to `(circuit-bound key value)` must be a bound name",
          )
          .with_span(key_item.span().clone()),
        );
      };
      let Some(val) = val_item.integer_i64() else {
        return Err(
          TargetDiagnostic::error(
            DIAG_ZK_META_SYNTAX,
            "second argument to `(circuit-bound key value)` must be a positive integer",
          )
          .with_span(val_item.span().clone()),
        );
      };
      apply_bound_entry(bounds, key, val, val_item.span())
    },
    _ => Err(
      TargetDiagnostic::error(
        DIAG_ZK_META_SYNTAX,
        "expected `(circuit-bound n)`, `(circuit-bound key n)`, or `(circuit-bound { ... })`",
      )
      .with_span(span.clone()),
    ),
  }
}

type ExtractedDirective<'a> = (&'a str, &'a Span, Result<Vec<Item<'a>>, TargetDiagnostic>);

fn extract_target_directive<'a>(item: &Item<'a>) -> Option<ExtractedDirective<'a>> {
  let Item::Tree(
    prop @ Prop {
      kind: PropKind::Seq(raw_parts),
      ..
    },
  ) = item
  else {
    return None;
  };
  let Some(Prop {
    kind: PropKind::Atom(PropAtom::Name(head)),
    ..
  }) = raw_parts.first()
  else {
    return None;
  };
  if !is_target_directive(head) {
    return None;
  }
  Some((head.as_ref(), &prop.span, group_braces(raw_parts)))
}

fn parse_module_model(
  model: &Model,
  defined_tables: &BTreeSet<&str>,
  meta: &mut ModuleMeta,
  diags: &mut Vec<TargetDiagnostic>,
) {
  for item in top_level_items(model, diags) {
    let Some((head, span, parts_res)) = extract_target_directive(&item) else {
      continue;
    };
    let parts = match parts_res {
      Ok(p) => p,
      Err(err) => {
        diags.push(err);
        continue;
      },
    };
    let args = &parts[1..];
    match head {
      "target" => match args {
        [single] => match single.ident_or_string() {
          Some(id) => {
            let tid = TargetId::from(id);
            if !meta.targets.contains(&tid) {
              meta.targets.push(tid);
            }
          },
          None => diags.push(
            TargetDiagnostic::error(
              DIAG_ZK_META_SYNTAX,
              "`(target ...)` expects a target identifier or symbol",
            )
            .with_span(single.span().clone()),
          ),
        },
        _ => diags.push(
          TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "`(target ...)` expects exactly one target name")
            .with_span(span.clone()),
        ),
      },
      "targets" => match parse_ident_list(args, "targets", span) {
        Ok(ids) => {
          for id in ids {
            let tid = TargetId::from(id);
            if !meta.targets.contains(&tid) {
              meta.targets.push(tid);
            }
          }
        },
        Err(err) => diags.push(err),
      },
      "zk-system" => match args {
        [single] => match single.ident_or_string().and_then(ZkSystem::parse) {
          Some(sys) => meta.zk_system = Some(sys),
          None => diags.push(
            TargetDiagnostic::error(
              DIAG_ZK_META_SYNTAX,
              "unknown `zk-system`; expected `groth16-bn254`, `ultrahonk-bn254`, or `midnight-plonk`",
            )
            .with_span(single.span().clone()),
          ),
        },
        _ => diags.push(
          TargetDiagnostic::error(
            DIAG_ZK_META_SYNTAX,
            "`(zk-system ...)` expects exactly one proving system",
          )
          .with_span(span.clone()),
        ),
      },
      "ledger-table" | "private-table" | "nullifier-table" => {
        let role = match head {
          "private-table" => TableRole::Private,
          "nullifier-table" => TableRole::Nullifier,
          _ => TableRole::Ledger,
        };
        match parse_table_directive(role, head, args, span) {
          Ok(t) => {
            if !defined_tables.contains(t.name.as_str()) {
              diags.push(
                TargetDiagnostic::error(
                  DIAG_ZK_META_SYNTAX,
                  format!("unknown table `{}` referenced in `({head} ...)`", t.name),
                )
                .with_span(span.clone()),
              );
            }
            meta.tables.insert(t.name.clone(), t);
          },
          Err(err) => diags.push(err),
        }
      },
      other => diags.push(
        TargetDiagnostic::error(
          DIAG_ZK_META_SYNTAX,
          format!("`({other} ...)` is not valid in module-level `@model`"),
        )
        .with_span(span.clone()),
      ),
    }
  }
}

fn apply_schema_visibility(
  args: &[Item<'_>],
  directive: &str,
  span: &Span,
  schema_name: &str,
  valid_fields: &BTreeSet<&str>,
  schema: &mut SchemaMeta,
  diags: &mut Vec<TargetDiagnostic>,
) {
  let is_private = directive != "public";
  if args.is_empty() {
    let conflict = if is_private {
      schema.all_public
    } else {
      schema.all_private
    };
    if conflict {
      diags.push(
        TargetDiagnostic::error(
          DIAG_ZK_META_SYNTAX,
          format!("schema `{schema_name}` cannot be both `(private)` and `(public)`"),
        )
        .with_span(span.clone()),
      );
    }
    if is_private {
      schema.all_private = true;
    } else {
      schema.all_public = true;
    }
    return;
  }
  match parse_ident_list(args, directive, span) {
    Ok(fields) => {
      for f in fields {
        if !valid_fields.contains(f.as_str()) {
          diags.push(
            TargetDiagnostic::error(
              DIAG_ZK_META_SYNTAX,
              format!("unknown schema field `{f}` in `({directive} ...)` on schema `{schema_name}`"),
            )
            .with_span(span.clone()),
          );
        }
        let conflict = if is_private {
          schema.public_fields.contains(&f)
        } else {
          schema.private_fields.contains(&f)
        };
        if conflict {
          diags.push(
            TargetDiagnostic::error(
              DIAG_ZK_META_SYNTAX,
              format!("schema field `{f}` cannot be both `private` and `public`"),
            )
            .with_span(span.clone()),
          );
        }
        if is_private {
          schema.private_fields.insert(f);
        } else {
          schema.public_fields.insert(f);
        }
      }
    },
    Err(err) => diags.push(err),
  }
}

fn parse_schema_model(
  model: &Model,
  schema_name: &str,
  valid_fields: &BTreeSet<&str>,
  diags: &mut Vec<TargetDiagnostic>,
) -> Option<SchemaMeta> {
  let mut schema = SchemaMeta::default();
  let mut touched = false;
  for item in top_level_items(model, diags) {
    let Some((head, span, parts_res)) = extract_target_directive(&item) else {
      continue;
    };
    touched = true;
    let parts = match parts_res {
      Ok(p) => p,
      Err(err) => {
        diags.push(err);
        continue;
      },
    };
    let args = &parts[1..];
    match head {
      "private" => apply_schema_visibility(args, "private", span, schema_name, valid_fields, &mut schema, diags),
      "public" => apply_schema_visibility(args, "public", span, schema_name, valid_fields, &mut schema, diags),
      "field-bits" => {
        let mut parsed_bits = BTreeMap::new();
        if let Err(err) = parse_field_bits_directive(args, span, &mut parsed_bits, &mut schema.default_field_bits) {
          diags.push(err);
        } else {
          for (f, bits) in parsed_bits {
            if !valid_fields.contains(f.as_str()) {
              diags.push(
                TargetDiagnostic::error(
                  DIAG_ZK_META_SYNTAX,
                  format!("unknown schema field `{f}` in `(field-bits ...)` on schema `{schema_name}`"),
                )
                .with_span(span.clone()),
              );
            }
            schema.field_bits.insert(f, bits);
          }
        }
      },
      other => diags.push(
        TargetDiagnostic::error(
          DIAG_ZK_META_SYNTAX,
          format!("`({other} ...)` is not valid in schema-level `@model`"),
        )
        .with_span(span.clone()),
      ),
    }
  }
  touched.then_some(schema)
}

fn apply_fn_param_visibility(
  args: &[Item<'_>],
  directive: &str,
  span: &Span,
  fn_name: &str,
  valid_params: Option<&BTreeSet<&str>>,
  fn_meta: &mut ZkFnMeta,
  diags: &mut Vec<TargetDiagnostic>,
) {
  let is_private = directive != "public";
  match parse_ident_list(args, directive, span) {
    Ok(params) => {
      for p in params {
        if valid_params.is_some_and(|vp| !vp.contains(p.as_str())) {
          diags.push(
            TargetDiagnostic::error(
              DIAG_ZK_META_SYNTAX,
              format!("unknown parameter `{p}` in `({directive} ...)` on `{fn_name}`"),
            )
            .with_span(span.clone()),
          );
        }
        let conflict = if is_private {
          fn_meta.public_params.contains(&p)
        } else {
          fn_meta.witness_params.contains(&p)
        };
        if conflict {
          diags.push(
            TargetDiagnostic::error(
              DIAG_ZK_META_SYNTAX,
              format!("parameter `{p}` on `{fn_name}` cannot be both `private`/`witness` and `public`"),
            )
            .with_span(span.clone()),
          );
        }
        if is_private {
          fn_meta.witness_params.insert(p);
        } else {
          fn_meta.public_params.insert(p);
        }
      }
    },
    Err(err) => diags.push(err),
  }
}

fn parse_fn_model(
  model: &Model,
  fn_name: &str,
  valid_params: Option<&BTreeSet<&str>>,
  allow_constructor: bool,
  diags: &mut Vec<TargetDiagnostic>,
) -> (Option<ZkFnMeta>, Option<Span>) {
  let mut fn_meta = ZkFnMeta::default();
  let mut touched = false;
  let mut constructor_span: Option<Span> = None;
  for item in top_level_items(model, diags) {
    let Some((head, span, parts_res)) = extract_target_directive(&item) else {
      continue;
    };
    let parts = match parts_res {
      Ok(p) => p,
      Err(err) => {
        diags.push(err);
        continue;
      },
    };
    let args = &parts[1..];
    if head == "constructor" {
      if !allow_constructor {
        diags.push(
          TargetDiagnostic::error(
            DIAG_ZK_META_SYNTAX,
            "`(constructor)` is only valid on a `defun` declaration",
          )
          .with_span(span.clone()),
        );
      } else if !args.is_empty() {
        diags.push(
          TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "`(constructor)` takes no arguments").with_span(span.clone()),
        );
      } else {
        constructor_span = Some(span.clone());
      }
      continue;
    }
    touched = true;
    apply_fn_directive(head, args, span, fn_name, valid_params, &mut fn_meta, diags);
  }
  (touched.then_some(fn_meta), constructor_span)
}

fn apply_fn_directive(
  head: &str,
  args: &[Item<'_>],
  span: &Span,
  fn_name: &str,
  valid_params: Option<&BTreeSet<&str>>,
  fn_meta: &mut ZkFnMeta,
  diags: &mut Vec<TargetDiagnostic>,
) {
  match head {
    "zk" => match args {
      [] => fn_meta.is_zk = true,
      [flag] if flag.bool_val().is_some() => fn_meta.is_zk = flag.bool_val().unwrap_or(true),
      _ => diags.push(
        TargetDiagnostic::error(DIAG_ZK_META_SYNTAX, "expected `(zk)` or `(zk true|false)`").with_span(span.clone()),
      ),
    },
    "witness" => {
      apply_fn_param_visibility(args, "witness", span, fn_name, valid_params, fn_meta, diags);
    },
    "public" if args.is_empty() => {
      if fn_meta.is_private {
        diags.push(
          TargetDiagnostic::error(
            DIAG_ZK_META_SYNTAX,
            format!("`{fn_name}` cannot be both `(private)` and `(public)`"),
          )
          .with_span(span.clone()),
        );
      }
      fn_meta.is_public = true;
    },
    "public" => {
      apply_fn_param_visibility(args, "public", span, fn_name, valid_params, fn_meta, diags);
    },
    "private" if args.is_empty() => {
      if fn_meta.is_public {
        diags.push(
          TargetDiagnostic::error(
            DIAG_ZK_META_SYNTAX,
            format!("`{fn_name}` cannot be both `(private)` and `(public)`"),
          )
          .with_span(span.clone()),
        );
      }
      fn_meta.is_private = true;
    },
    "private" => {
      apply_fn_param_visibility(args, "private", span, fn_name, valid_params, fn_meta, diags);
    },
    "circuit-bound" => {
      let bounds = fn_meta.circuit_bounds.get_or_insert_with(CircuitBounds::default);
      if let Err(err) = parse_circuit_bound(args, span, bounds) {
        diags.push(err);
      }
    },
    "field-bits" => {
      let mut parsed_bits = BTreeMap::new();
      if let Err(err) = parse_field_bits_directive(args, span, &mut parsed_bits, &mut fn_meta.default_field_bits) {
        diags.push(err);
      } else {
        for (p, bits) in parsed_bits {
          if valid_params.is_some_and(|vp| !vp.contains(p.as_str())) {
            diags.push(
              TargetDiagnostic::error(
                DIAG_ZK_META_SYNTAX,
                format!("unknown parameter `{p}` in `(field-bits ...)` on `{fn_name}`"),
              )
              .with_span(span.clone()),
            );
          }
          fn_meta.field_bits.insert(p, bits);
        }
      }
    },
    other => diags.push(
      TargetDiagnostic::error(
        DIAG_ZK_META_SYNTAX,
        format!("`({other} ...)` is not valid in function/step `@model`"),
      )
      .with_span(span.clone()),
    ),
  }
}

fn merge_module_extended(module: &Module, meta: &mut ModuleMeta, diags: &mut Vec<TargetDiagnostic>) {
  let ext = &module.extended;
  if ext.is_empty() {
    return;
  }

  if let Some(ctor) = &ext.constructor {
    let ctor_name = ctor.to_string();
    if let Some(existing) = &meta.constructor
      && existing != &ctor_name
    {
      diags.push(
        TargetDiagnostic::error(
          DIAG_ZK_META_SYNTAX,
          format!("multiple constructors declared: `{existing}` and `{ctor_name}`"),
        )
        .with_span(module.span.clone()),
      );
    } else {
      meta.constructor = Some(ctor_name);
    }
  }

  for (name, decl) in &ext.circuits {
    let entry = meta.functions.entry(name.to_string()).or_default();
    entry.is_zk = true;
    for p in &decl.public_params {
      entry.public_params.insert(p.to_string());
    }
    for w in &decl.witness_params {
      entry.witness_params.insert(w.to_string());
    }
  }

  for (name, kind) in &ext.ledger_decls {
    let (role, adt) = match kind {
      LedgerKind::Counter => (TableRole::Ledger, TableAdt::Counter),
      LedgerKind::Cell(_) => (TableRole::Ledger, TableAdt::Cell),
      LedgerKind::Map { .. } => (TableRole::Ledger, TableAdt::Map),
      LedgerKind::Set(_) => (TableRole::Ledger, TableAdt::Set),
      LedgerKind::Nullifier(_) => (TableRole::Nullifier, TableAdt::Set),
      LedgerKind::List(_) => (TableRole::Ledger, TableAdt::List),
      LedgerKind::MerkleTree { depth, .. } => (TableRole::Ledger, TableAdt::MerkleTree { depth: *depth }),
      LedgerKind::HistoricMerkleTree { depth, .. } => {
        (TableRole::Ledger, TableAdt::HistoricMerkleTree { depth: *depth })
      },
      LedgerKind::PrivateTree { depth, .. } => (TableRole::Private, TableAdt::HistoricMerkleTree { depth: *depth }),
    };
    meta.tables.entry(name.to_string()).or_insert_with(|| TableMeta {
      name: name.to_string(),
      role,
      adt: Some(adt),
      options: BTreeMap::new(),
    });
  }

  for (fn_name, fn_ext) in &ext.fn_types {
    let bits: Vec<(String, u16)> = fn_ext
      .params
      .iter()
      .filter_map(|(p, t)| Some((p.to_string(), t.as_ref()?.integer_bits()?)))
      .collect();
    if !bits.is_empty() {
      let entry = meta.functions.entry(fn_name.to_string()).or_default();
      for (p, w) in bits {
        entry.field_bits.entry(p).or_insert(w);
      }
    }
  }

  for ((schema_name, field_name), ext_ty) in &ext.schema_field_types {
    if let Some(bits) = ext_ty.integer_bits() {
      let entry = meta.schemas.entry(schema_name.to_string()).or_default();
      entry.field_bits.entry(field_name.to_string()).or_insert(bits);
    }
  }
}

/// Parses all target-related `@model` directives attached to `module`.
///
/// Valid SMT verification annotations (`property`, `invariant`, `defproperty`,
/// `succeeds-when`, `fails-when`) are ignored so formal verification and target
/// compilation metadata coexist in the same `@model [...]` block.
#[must_use]
pub fn parse_module_meta(module: &Module) -> (ModuleMeta, Vec<TargetDiagnostic>) {
  let mut meta = ModuleMeta::default();
  let mut diags = Vec::new();

  let mut defined_tables: BTreeSet<&str> = BTreeSet::new();
  let mut schema_fields: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
  let mut fn_params: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
  let mut defun_names: BTreeSet<&str> = BTreeSet::new();

  for def in &module.defs {
    match def {
      Def::Table(t) => {
        defined_tables.insert(t.name.as_ref());
      },
      Def::Schema(s) => {
        let fields = s.schema.fields.keys().map(|f| f.0.as_ref()).collect();
        schema_fields.insert(s.name.as_ref(), fields);
      },
      Def::Defun(d) => {
        let params = d.args.iter().map(|a| a.name.as_ref()).collect();
        fn_params.insert(d.spec.name.as_ref(), params);
        defun_names.insert(d.spec.name.as_ref());
      },
      Def::Cap(c) => {
        let params = c.args.iter().map(|a| a.name.as_ref()).collect();
        fn_params.insert(c.spec.name.as_ref(), params);
      },
      Def::Pact(p) => {
        let params = p.args.iter().map(|a| a.name.as_ref()).collect();
        fn_params.insert(p.spec.name.as_ref(), params);
      },
      Def::Const(_) => {},
    }
  }

  if let Some(model) = &module.models.module {
    parse_module_model(model, &defined_tables, &mut meta, &mut diags);
  }

  for (def_name, model) in &module.models.defs {
    if let Some(fields) = schema_fields.get(def_name.as_ref()) {
      if let Some(schema_meta) = parse_schema_model(model, def_name.as_ref(), fields, &mut diags) {
        meta.schemas.insert(def_name.to_string(), schema_meta);
      }
    } else {
      let is_defun = defun_names.contains(def_name.as_ref());
      let (fn_meta, ctor_span) =
        parse_fn_model(model, def_name.as_ref(), fn_params.get(def_name.as_ref()), is_defun, &mut diags);
      if let Some(span) = ctor_span {
        if let Some(existing) = &meta.constructor
          && existing != def_name.as_ref()
        {
          diags.push(
            TargetDiagnostic::error(
              DIAG_ZK_META_SYNTAX,
              format!("multiple constructors declared: `{existing}` and `{def_name}`"),
            )
            .with_span(span),
          );
        } else {
          meta.constructor = Some(def_name.to_string());
        }
      }
      if let Some(fn_meta) = fn_meta {
        meta.functions.insert(def_name.to_string(), fn_meta);
      }
    }
  }

  for ((pact_name, step_idx), model) in &module.models.steps {
    let (step_meta, _) = parse_fn_model(model, pact_name.as_ref(), fn_params.get(pact_name.as_ref()), false, &mut diags);
    if let Some(step_meta) = step_meta {
      meta.steps.insert((pact_name.to_string(), *step_idx), step_meta);
    }
  }

  merge_module_extended(module, &mut meta, &mut diags);

  if let Some(ctor) = &meta.constructor
    && meta.functions.get(ctor.as_str()).is_some_and(|f| f.is_zk)
  {
    diags.push(
      TargetDiagnostic::error(
        DIAG_ZK_META_SYNTAX,
        format!("constructor `{ctor}` executes at deploy time and cannot also be marked `(zk)`"),
      )
      .with_span(module.span.clone()),
    );
  }

  (meta, diags)
}

fn is_unbounded_scan_builtin(builtin: Builtin) -> bool {
  matches!(
    builtin,
    Builtin::FoldDb | Builtin::Select | Builtin::SelectWithFields | Builtin::Keys
  )
}

fn collect_body_callees(module: &Module, body: &Body, out: &mut BTreeSet<String>) {
  for raw in 0..body.len() {
    let Ok(idx) = u32::try_from(raw) else {
      break;
    };
    if let Expr::Var(Name {
      text,
      kind: NameKind::TopLevel(mod_name, _),
    }) = body.expr(ExprId(idx))
      && mod_name == &module.name
    {
      out.insert(text.to_string());
    }
  }
}

/// Computes the set of intra-module `defun` and `defcap` names transitively
/// reachable from `@model [(zk)]` functions/caps/steps (or all defs on
/// `zk-circuit`) without passing through an explicit `(circuit-bound ...)`.
fn unbounded_zk_reachable(module: &Module, meta: &ModuleMeta, profile: &TargetProfile) -> BTreeSet<String> {
  if !profile.requires_bounded_loops {
    return BTreeSet::new();
  }
  let is_zk_circuit = profile.id.as_str() == TargetId::ZK_CIRCUIT;

  let mut call_graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
  let mut def_has_bounds: BTreeMap<String, bool> = BTreeMap::new();
  let mut queue: VecDeque<String> = VecDeque::new();
  let mut reachable: BTreeSet<String> = BTreeSet::new();

  for def in &module.defs {
    match def {
      Def::Defun(d) => {
        let name = d.spec.name.to_string();
        let mut callees = BTreeSet::new();
        collect_body_callees(module, &d.body, &mut callees);
        call_graph.insert(name.clone(), callees);

        let fn_meta = meta.functions.get(name.as_str());
        let has_bounds = fn_meta.is_some_and(|m| m.circuit_bounds.is_some());
        def_has_bounds.insert(name.clone(), has_bounds);

        let is_root = is_zk_circuit || fn_meta.is_some_and(|m| m.is_zk);
        if is_root && !has_bounds && reachable.insert(name.clone()) {
          queue.push_back(name);
        }
      },
      Def::Cap(c) => {
        let name = c.spec.name.to_string();
        let mut callees = BTreeSet::new();
        collect_body_callees(module, &c.body, &mut callees);
        call_graph.insert(name.clone(), callees);

        let fn_meta = meta.functions.get(name.as_str());
        let has_bounds = fn_meta.is_some_and(|m| m.circuit_bounds.is_some());
        def_has_bounds.insert(name.clone(), has_bounds);

        let is_root = is_zk_circuit || fn_meta.is_some_and(|m| m.is_zk);
        if is_root && !has_bounds && reachable.insert(name.clone()) {
          queue.push_back(name);
        }
      },
      Def::Pact(p) => {
        let pact_meta = meta.functions.get(p.spec.name.as_ref());
        for (i, step) in p.steps.iter().enumerate() {
          let step_idx = u32::try_from(i).unwrap_or(u32::MAX);
          let step_meta = meta.steps.get(&(p.spec.name.to_string(), step_idx));
          let is_root = is_zk_circuit || step_meta.is_some_and(|m| m.is_zk) || pact_meta.is_some_and(|m| m.is_zk);
          let has_bounds = step_meta.is_some_and(|m| m.circuit_bounds.is_some())
            || pact_meta.is_some_and(|m| m.circuit_bounds.is_some());
          if is_root && !has_bounds {
            let mut step_callees = BTreeSet::new();
            match step {
              Step::Plain(b) => collect_body_callees(module, b, &mut step_callees),
              Step::WithRollback(b, r) => {
                collect_body_callees(module, b, &mut step_callees);
                collect_body_callees(module, r, &mut step_callees);
              },
              Step::LegacyEntity { body, .. } => collect_body_callees(module, body, &mut step_callees),
              Step::LegacyEntityWithRollback { body, rollback, .. } => {
                collect_body_callees(module, body, &mut step_callees);
                collect_body_callees(module, rollback, &mut step_callees);
              },
            }
            for callee in step_callees {
              if !def_has_bounds.get(&callee).copied().unwrap_or(false) && reachable.insert(callee.clone()) {
                queue.push_back(callee);
              }
            }
          }
        }
      },
      Def::Const(_) | Def::Schema(_) | Def::Table(_) => {},
    }
  }

  // Filter out any pact-seeded callee that turned out to have its own
  // `circuit-bound` (when the pact appeared before the callee in source order).
  reachable.retain(|name| !def_has_bounds.get(name).copied().unwrap_or(false));
  queue.retain(|name| reachable.contains(name));

  while let Some(curr) = queue.pop_front() {
    if let Some(callees) = call_graph.get(&curr) {
      for callee in callees {
        if call_graph.contains_key(callee)
          && !def_has_bounds.get(callee).copied().unwrap_or(false)
          && reachable.insert(callee.clone())
        {
          queue.push_back(callee.clone());
        }
      }
    }
  }

  reachable
}

fn validate_body(
  body: &Body,
  profile: &TargetProfile,
  check_unbounded: bool,
  has_bounds: bool,
  diags: &mut Vec<TargetDiagnostic>,
) {
  for raw in 0..body.len() {
    let Ok(idx) = u32::try_from(raw) else {
      break;
    };
    let id = ExprId(idx);
    let Expr::Builtin(builtin) = body.expr(id) else {
      continue;
    };
    let name = builtin.name();
    let span = body.span(id).clone();
    if profile.is_builtin_unsupported(name) {
      let hint = match builtin {
        Builtin::HashPoseidon | Builtin::PoseidonHashHackachain if profile.id.as_str() == TargetId::MIDNIGHT => Some(
          "use `zk.persistent-hash` or `zk.transient-hash` for portable hashing across BLS12-381 and BN254 targets"
            .to_owned(),
        ),
        _ => None,
      };
      let mut diag = TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("builtin `{name}` is not supported on target `{}`", profile.id),
      )
      .with_span(span);
      if let Some(h) = hint {
        diag = diag.with_hint(h);
      }
      diags.push(diag);
    } else if check_unbounded && !has_bounds && is_unbounded_scan_builtin(*builtin) {
      diags.push(
        TargetDiagnostic::error(
          DIAG_ZK_UNBOUNDED,
          format!(
            "unbounded table scan `{name}` is not allowed on target `{}` without a `(circuit-bound ...)`",
            profile.id
          ),
        )
        .with_span(span)
        .with_hint("add `(circuit-bound { 'max-loop-iters: N })` to this function's `@model`"),
      );
    }
  }
}

fn validate_def(
  def: &Def,
  meta: &ModuleMeta,
  profile: &TargetProfile,
  unbounded_zk_defs: &BTreeSet<String>,
  diags: &mut Vec<TargetDiagnostic>,
) {
  match def {
    Def::Defun(d) => {
      let check_unbounded = unbounded_zk_defs.contains(d.spec.name.as_ref());
      validate_body(&d.body, profile, check_unbounded, false, diags);
    },
    Def::Cap(c) => {
      let check_unbounded = unbounded_zk_defs.contains(c.spec.name.as_ref());
      validate_body(&c.body, profile, check_unbounded, false, diags);
    },
    Def::Pact(p) => {
      let pact_meta = meta.functions.get(p.spec.name.as_ref());
      for (i, step) in p.steps.iter().enumerate() {
        let step_idx = u32::try_from(i).unwrap_or(u32::MAX);
        let step_meta = meta.steps.get(&(p.spec.name.to_string(), step_idx));
        let check_unbounded = profile.requires_bounded_loops
          && (step_meta.is_some_and(|m| m.is_zk)
            || pact_meta.is_some_and(|m| m.is_zk)
            || profile.id.as_str() == TargetId::ZK_CIRCUIT);
        let has_bounds = step_meta.is_some_and(|m| m.circuit_bounds.is_some())
          || pact_meta.is_some_and(|m| m.circuit_bounds.is_some());
        match step {
          Step::Plain(b) => validate_body(b, profile, check_unbounded, has_bounds, diags),
          Step::WithRollback(b, r) => {
            validate_body(b, profile, check_unbounded, has_bounds, diags);
            validate_body(r, profile, check_unbounded, has_bounds, diags);
          },
          Step::LegacyEntity { entity, body } => {
            validate_body(entity, profile, false, false, diags);
            validate_body(body, profile, check_unbounded, has_bounds, diags);
          },
          Step::LegacyEntityWithRollback { entity, body, rollback } => {
            validate_body(entity, profile, false, false, diags);
            validate_body(body, profile, check_unbounded, has_bounds, diags);
            validate_body(rollback, profile, check_unbounded, has_bounds, diags);
          },
        }
      }
    },
    Def::Const(c) => {
      if let ConstValue::Term(body) = &c.value {
        validate_body(body, profile, false, false, diags);
      }
    },
    Def::Schema(_) | Def::Table(_) => {},
  }
}

/// Validates that `module` and its parsed `meta` are compatible with `profile`.
///
/// Checks declared `(target ...)` / `(targets ...)` compatibility, proving
/// system curve compatibility, unsupported builtins (such as `hash-poseidon` on
/// `midnight`), and unbounded scans over the transitive call graph reachable
/// from `@model [(zk)]` functions on targets requiring bounded loops.
#[must_use]
pub fn validate_module_for_target(
  module: &Module,
  meta: &ModuleMeta,
  profile: &TargetProfile,
) -> Vec<TargetDiagnostic> {
  let mut diags = Vec::new();

  if !meta.supports_target(&profile.id) {
    let declared = meta.targets.iter().map(TargetId::as_str).collect::<Vec<_>>().join(", ");
    diags.push(
      TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "module `{}` declares targets [{declared}], which does not include `{}`",
          module.name, profile.id
        ),
      )
      .with_span(module.span.clone())
      .with_hint(format!(
        "add `'{}` to the module's `@model [(targets [...])]` or select a declared target",
        profile.id
      )),
    );
  }

  if let (Some(sys), NumericModel::FixedField { curve, .. }) = (meta.zk_system, profile.numeric_model)
    && sys.curve() != curve
  {
    diags.push(
      TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "`zk-system` `{sys}` uses curve `{}` which is incompatible with target `{}` (curve `{curve}`)",
          sys.curve(),
          profile.id
        ),
      )
      .with_span(module.span.clone()),
    );
  }

  let unbounded_zk_defs = unbounded_zk_reachable(module, meta, profile);
  for def in &module.defs {
    validate_def(def, meta, profile, &unbounded_zk_defs, &mut diags);
  }

  diags
}

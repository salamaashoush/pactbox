//! Gas: what each charge is for ([`GasArgs`]), what it costs under the
//! table and free models, the meter, and the log `env-gaslog` reads.
//!
//! Costs follow the reference's `runTableModel` on saturating 64-bit words.
//! Where it computes with `Double`, the same values are derived here with
//! integers.

use std::borrow::Cow;
use std::fmt;

use kda_pact_ir::{Builtin, Span};
use kda_pact_num::{Decimal, Integer};
use kda_pact_value::FullyQualifiedName;

use crate::env::{CodeSizes, GasModel};

/// The reference's `GasCostConfig`: the table model's constants, or the
/// free model's, which sets every one of them to 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GasCostConfig {
  pub native_basic_work: u64,
  pub function_argument_cost: u64,
  pub mhash_byte_penalty: u64,
  pub machine_tick_cost: u64,
  pub uncons_work: u64,
  pub read_penalty: u64,
  pub write_penalty: u64,
  pub metadata_tx_penalty: u64,
  pub select_penalty: u64,
  pub concat_factor: u64,
  pub per_byte_write_cost: u64,
  pub per_byte_read_cost: u64,
  pub sort_byte_penalty_reduction: u64,
  pub poseidon_quadratic: u64,
  pub poseidon_linear: u64,
  pub module_load_slope: u64,
  pub module_load_intercept: u64,
  pub desugar_byte_penalty: u64,
  pub size_of_byte_penalty: u64,
  pub keccak_per_100_bytes: u64,
  pub keccak_per_chunk: u64,
}

impl GasCostConfig {
  pub const TABLE: Self = Self {
    native_basic_work: 100,
    function_argument_cost: 25,
    mhash_byte_penalty: 100,
    machine_tick_cost: 25,
    uncons_work: 100,
    read_penalty: 2_500,
    write_penalty: 25_000,
    metadata_tx_penalty: 100_000,
    select_penalty: 40_000_000,
    concat_factor: 100,
    per_byte_write_cost: 200,
    per_byte_read_cost: 100,
    sort_byte_penalty_reduction: 1_000,
    poseidon_quadratic: 50_000,
    poseidon_linear: 38_000,
    module_load_slope: 200,
    module_load_intercept: 10,
    desugar_byte_penalty: 400,
    size_of_byte_penalty: 5,
    keccak_per_100_bytes: 146,
    keccak_per_chunk: 2_120,
  };

  pub const FREE: Self = Self {
    native_basic_work: 1,
    function_argument_cost: 1,
    mhash_byte_penalty: 1,
    machine_tick_cost: 1,
    uncons_work: 1,
    read_penalty: 1,
    write_penalty: 1,
    metadata_tx_penalty: 1,
    select_penalty: 1,
    concat_factor: 1,
    per_byte_write_cost: 1,
    per_byte_read_cost: 1,
    sort_byte_penalty_reduction: 1,
    poseidon_quadratic: 1,
    poseidon_linear: 1,
    module_load_slope: 1,
    module_load_intercept: 1,
    desugar_byte_penalty: 1,
    size_of_byte_penalty: 1,
    keccak_per_100_bytes: 1,
    keccak_per_chunk: 1,
  };

  #[must_use]
  pub fn of(model: GasModel) -> &'static Self {
    match model {
      GasModel::Table => &Self::TABLE,
      GasModel::Free => &Self::FREE,
    }
  }
}

/// What a charge pays for: the reference's `GasArgs`. Its cost depends on
/// the model, and the gas log records it as the reference's derived `Show`
/// renders it.
#[derive(Clone, Debug)]
pub enum GasArgs<'a> {
  Constant(u64),
  /// The flat cost of a native applied to all its arguments.
  Native(Builtin),
  IntegerOp(IntOp, Cow<'a, Integer>, Cow<'a, Integer>),
  ApplyLam(Option<&'a FullyQualifiedName>, usize),
  Concat(Concat),
  MakeList(Cow<'a, Integer>, u64),
  Zk(ZkArg),
  Write(u64),
  Read(u64),
  Comparison(Comparison<'a>),
  Search(Search<'a>),
  HyperlaneMessageId(usize),
  HyperlaneTokenMessage(usize),
  ModuleOp(ModuleOp),
  Transcendental(Transcendental),
  StrOp(StrOp),
  ObjOp(ObjOp<'a>),
  RequireCapability(usize),
  Hash(HashOp),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntOp {
  Add,
  Sub,
  Mul,
  Div,
  Shift,
  Pow,
}

/// Lengths are the reference's `Int`s, which a negated count can make
/// negative.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Concat {
  Text(i64),
  /// Total characters and number of strings.
  TextList(i64, i64),
  List(i64),
  Object(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZkGroup {
  G1,
  G2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZkArg {
  PointAdd(ZkGroup),
  ScalarMult(ZkGroup),
  Pairing(usize),
}

#[derive(Clone, Copy, Debug)]
pub enum Comparison<'a> {
  Text(&'a str),
  Int(&'a Integer, &'a Integer),
  Decimal(&'a Decimal, &'a Decimal),
  List(usize),
  Object(usize),
  /// The largest element's size and the number of elements.
  Sort(u64, usize),
}

#[derive(Clone, Copy, Debug)]
pub enum Search<'a> {
  Substring(&'a str, &'a str),
  Field(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleOp {
  Load(u64),
  MergeDeps(u64, u64),
  Desugar(u64),
  FindTransitiveDep(u64),
}

/// The integers `exp`, `sqrt`, `ln` and `log` are priced by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Transcendental {
  Exp(Integer),
  Sqrt(Integer),
  Ln(Integer),
  /// The base and the argument.
  LogBase(Integer, Integer),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrOp {
  Length(usize),
  ConvToInt(usize),
  Parse(usize),
  Explode(usize),
  /// The format's and the input's lengths.
  ParseTime(usize, usize),
  FormatTime(usize),
}

#[derive(Clone, Copy, Debug)]
pub enum ObjOp<'a> {
  Lookup(&'a str, usize),
  Remove(&'a str, usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HashOp {
  Blake(u64),
  Poseidon(usize),
  /// Each chunk's length in bytes.
  Keccak(Vec<usize>),
}

fn chars(s: &str) -> u64 {
  s.chars().count() as u64
}

fn word(n: usize) -> u64 {
  n as u64
}

/// `fromIntegral` of an `Int` into a saturating word: negative is zero.
fn int_word(n: i64) -> u64 {
  u64::try_from(n).unwrap_or(0)
}

fn integer_word(i: &Integer) -> u64 {
  if i.signum() < 0 {
    0
  } else {
    i.to_i64().map_or(u64::MAX, |v| u64::try_from(v).unwrap_or(0))
  }
}

impl<'a> GasArgs<'a> {
  #[must_use]
  pub fn integer_op(op: IntOp, a: &'a Integer, b: &'a Integer) -> Self {
    Self::IntegerOp(op, Cow::Borrowed(a), Cow::Borrowed(b))
  }

  /// The milligas this charge costs under `model`.
  #[must_use]
  pub fn cost(&self, model: GasModel) -> u64 {
    let config = GasCostConfig::of(model);
    match self {
      Self::Constant(n) => *n,
      Self::Native(b) => match model {
        GasModel::Table => native_cost(*b),
        GasModel::Free => 0,
      },
      Self::IntegerOp(op, a, b) => match op {
        IntOp::Add | IntOp::Sub => int_add_cost(a, b),
        IntOp::Mul => int_mul_cost(a, b),
        IntOp::Div => int_div_cost(a, b),
        IntOp::Shift => int_shift_cost(a, b),
        IntOp::Pow => int_pow_cost(a, b),
      },
      Self::ApplyLam(_, n) => word(*n)
        .saturating_mul(config.function_argument_cost)
        .saturating_add(50),
      Self::Concat(cat) => match cat {
        Concat::Text(n) | Concat::List(n) | Concat::Object(n) => int_word(*n).saturating_mul(config.concat_factor),
        Concat::TextList(len, n) => int_word(*len)
          .saturating_mul(config.concat_factor)
          .saturating_add(int_word(*n).saturating_mul(40)),
      },
      Self::MakeList(len, size) => integer_word(len).saturating_mul(*size),
      Self::Zk(z) => match z {
        ZkArg::PointAdd(ZkGroup::G1) => 5_000,
        ZkArg::PointAdd(ZkGroup::G2) => 30_000,
        ZkArg::ScalarMult(ZkGroup::G1) => 360_000,
        ZkArg::ScalarMult(ZkGroup::G2) => 1_450_000,
        ZkArg::Pairing(0) => 100_000,
        ZkArg::Pairing(n) => word(*n).saturating_mul(3_760).saturating_add(11_600),
      },
      Self::Write(bytes) => bytes.saturating_mul(config.per_byte_write_cost),
      Self::Read(bytes) => bytes.saturating_mul(config.per_byte_read_cost),
      Self::Comparison(cmp) => cmp.cost(config),
      Self::Search(s) => match s {
        Search::Substring(needle, hay) => chars(needle)
          .saturating_add(chars(hay))
          .saturating_add(config.native_basic_work),
        Search::Field(n) => word(*n).saturating_add(config.native_basic_work),
      },
      Self::HyperlaneMessageId(n) | Self::HyperlaneTokenMessage(n) => word(*n),
      Self::ModuleOp(op) => match op {
        ModuleOp::Load(bytes) => bytes / config.module_load_slope + config.module_load_intercept,
        ModuleOp::MergeDeps(a, b) => a.saturating_mul(*b).saturating_mul(10),
        ModuleOp::Desugar(size) => size.saturating_mul(config.desugar_byte_penalty),
        ModuleOp::FindTransitiveDep(n) => *n,
      },
      Self::Transcendental(t) => match t {
        Transcendental::Exp(p) => exp_cost(p),
        Transcendental::Ln(p) => ln_cost(p),
        Transcendental::LogBase(base, n) => ln_cost(base).saturating_add(ln_cost(n)),
        Transcendental::Sqrt(p) => sqrt_cost(p),
      },
      Self::StrOp(op) => op.cost(),
      Self::ObjOp(op) => match op {
        ObjOp::Lookup(key, size) => {
          number_of_bits(&Integer::from(i64::try_from(*size).unwrap_or(i64::MAX))).saturating_mul(chars(key))
        },
        ObjOp::Remove(key, size) => word(*size).saturating_mul(chars(key)).saturating_mul(10),
      },
      Self::RequireCapability(n) => word(*n).saturating_mul(100),
      Self::Hash(h) => h.cost(config),
    }
  }

  /// The reference's derived `Show`, as its gas log prints it. The REPL's
  /// natives are its own builtin type, which wraps each core native.
  #[must_use]
  pub fn show(self, sizes: CodeSizes) -> String {
    match self {
      Self::Constant(n) => format!("GAConstant (MilliGas {n})"),
      Self::Native(b) => {
        let name = HASKELL_BUILTIN_NAMES[usize::from(b.ordinal())];
        match sizes {
          CodeSizes::Chain => format!("GNative {name}"),
          CodeSizes::Repl => format!("GNative (RBuiltinWrap {name})"),
        }
      },
      Self::IntegerOp(op, a, b) => {
        let op = match op {
          IntOp::Add => "PrimOpAdd",
          IntOp::Sub => "PrimOpSub",
          IntOp::Mul => "PrimOpMul",
          IntOp::Div => "PrimOpDiv",
          IntOp::Shift => "PrimOpShift",
          IntOp::Pow => "PrimOpPow",
        };
        format!("GIntegerOpCost {op} {} {}", ShowArg(&*a), ShowArg(&*b))
      },
      Self::ApplyLam(None, n) => format!("GAApplyLam Nothing {n}"),
      Self::ApplyLam(Some(f), n) => format!("GAApplyLam (Just ({})) {n}", show_fqn(f)),
      Self::Concat(c) => format!("GConcat ({})", show_concat(c)),
      Self::MakeList(len, size) => format!("GMakeList {} {size}", ShowArg(&*len)),
      Self::Zk(z) => format!("GAZKArgs ({})", show_zk(z)),
      Self::Write(n) => format!("GWrite {n}"),
      Self::Read(n) => format!("GRead {n}"),
      Self::Comparison(c) => format!("GComparison ({})", show_comparison(c)),
      Self::Search(Search::Substring(needle, hay)) => {
        format!("GSearch (SubstringSearch {} {})", show_text(needle), show_text(hay))
      },
      Self::Search(Search::Field(n)) => format!("GSearch (FieldSearch {n})"),
      Self::HyperlaneMessageId(n) => format!("GHyperlaneMessageId {n}"),
      Self::HyperlaneTokenMessage(n) => format!("GHyperlaneEncodeDecodeTokenMessage {n}"),
      Self::ModuleOp(op) => format!("GModuleOp ({})", show_module_op(op)),
      Self::Transcendental(t) => format!("GTranscendental ({})", show_transcendental(&t)),
      Self::StrOp(op) => format!("GStrOp ({})", show_str_op(op)),
      Self::ObjOp(ObjOp::Lookup(k, n)) => format!("GObjOp (ObjOpLookup {} {n})", show_text(k)),
      Self::ObjOp(ObjOp::Remove(k, n)) => format!("GObjOp (ObjOpRemove {} {n})", show_text(k)),
      Self::RequireCapability(n) => format!("GCapOp (CapOpRequire {n})"),
      Self::Hash(HashOp::Blake(n)) => format!("GHashOp (GHashBlake {n})"),
      Self::Hash(HashOp::Poseidon(n)) => format!("GHashOp (GHashPoseidon {n})"),
      Self::Hash(HashOp::Keccak(chunks)) => {
        let list: Vec<String> = chunks.iter().map(ToString::to_string).collect();
        format!("GHashOp (GHashKeccak [{}])", list.join(","))
      },
    }
  }
}

fn show_concat(c: Concat) -> String {
  match c {
    Concat::Text(n) => format!("TextConcat (GasTextLength {})", ShowArg(&n)),
    Concat::TextList(len, n) => format!(
      "TextListConcat (GasTextLength {}) (GasListLength {})",
      ShowArg(&len),
      ShowArg(&n)
    ),
    Concat::List(n) => format!("ListConcat (GasListLength {})", ShowArg(&n)),
    Concat::Object(n) => format!("ObjConcat {}", ShowArg(&n)),
  }
}

fn show_zk(z: ZkArg) -> String {
  let group = |g| match g {
    ZkGroup::G1 => "ZKG1",
    ZkGroup::G2 => "ZKG2",
  };
  match z {
    ZkArg::PointAdd(g) => format!("PointAdd {}", group(g)),
    ZkArg::ScalarMult(g) => format!("ScalarMult {}", group(g)),
    ZkArg::Pairing(n) => format!("Pairing {n}"),
  }
}

fn show_comparison(c: Comparison<'_>) -> String {
  match c {
    Comparison::Text(s) => format!("TextComparison {}", show_text(s)),
    Comparison::Int(a, b) => format!("IntComparison {} {}", ShowArg(a), ShowArg(b)),
    Comparison::Decimal(a, b) => format!("DecimalComparison {} {}", show_decimal(a), show_decimal(b)),
    Comparison::List(n) => format!("ListComparison {n}"),
    Comparison::Object(n) => format!("ObjComparison {n}"),
    Comparison::Sort(size, n) => format!("SortComparisons {size} {n}"),
  }
}

fn show_module_op(op: ModuleOp) -> String {
  match op {
    ModuleOp::Load(n) => format!("MOpLoadModule {n}"),
    ModuleOp::MergeDeps(a, b) => format!("MOpMergeDeps {a} {b}"),
    ModuleOp::Desugar(n) => format!("MOpDesugarModule {n}"),
    ModuleOp::FindTransitiveDep(n) => format!("MOpFindTransitiveDep {n}"),
  }
}

fn show_transcendental(t: &Transcendental) -> String {
  match t {
    Transcendental::Exp(p) => format!("TransExp {}", ShowArg(p)),
    Transcendental::Sqrt(p) => format!("TransSqrt {}", ShowArg(p)),
    Transcendental::Ln(p) => format!("TransLn {}", ShowArg(p)),
    Transcendental::LogBase(b, n) => format!("TransLogBase {} {}", ShowArg(b), ShowArg(n)),
  }
}

fn show_str_op(op: StrOp) -> String {
  match op {
    StrOp::Length(n) => format!("StrOpLength {n}"),
    StrOp::ConvToInt(n) => format!("StrOpConvToInt {n}"),
    StrOp::Parse(n) => format!("StrOpParse {n}"),
    StrOp::Explode(n) => format!("StrOpExplode {n}"),
    StrOp::ParseTime(f, s) => format!("StrOpParseTime {f} {s}"),
    StrOp::FormatTime(n) => format!("StrOpFormatTime {n}"),
  }
}

impl Comparison<'_> {
  fn cost(&self, config: &GasCostConfig) -> u64 {
    match self {
      Comparison::Text(s) => chars(s).saturating_add(config.native_basic_work),
      Comparison::Int(a, b) => integer_bits(a)
        .max(integer_bits(b))
        .saturating_add(config.native_basic_work),
      Comparison::Decimal(a, b) => {
        let (l, r) = (a.mantissa(), b.mantissa());
        int_div_cost(l, r).saturating_add(
          integer_bits(l)
            .max(integer_bits(r))
            .saturating_add(config.native_basic_work),
        )
      },
      Comparison::List(n) | Comparison::Object(n) => word(*n).saturating_mul(config.native_basic_work),
      Comparison::Sort(size, len) => {
        let n = word(*len);
        size.saturating_mul(n).saturating_mul(n) / config.sort_byte_penalty_reduction
      },
    }
  }
}

impl StrOp {
  fn cost(self) -> u64 {
    match self {
      StrOp::Length(n) => word(n) / 100 + 1,
      StrOp::ConvToInt(n) | StrOp::FormatTime(n) => word(n).saturating_mul(20).saturating_add(1),
      StrOp::Parse(n) => word(n).saturating_mul(5).saturating_add(1),
      StrOp::Explode(n) => word(n).saturating_mul(100).saturating_add(1),
      StrOp::ParseTime(fmt, input) => {
        let f = word(fmt);
        (f.saturating_mul(f) / 4)
          .saturating_add(word(input).saturating_mul(10))
          .saturating_add(1)
      },
    }
  }
}

impl HashOp {
  fn cost(&self, config: &GasCostConfig) -> u64 {
    match self {
      HashOp::Blake(bytes) => bytes.saturating_mul(config.mhash_byte_penalty),
      HashOp::Poseidon(n) => {
        let n = word(*n);
        n.saturating_mul(n)
          .saturating_mul(config.poseidon_quadratic)
          .saturating_add(n.saturating_mul(config.poseidon_linear))
      },
      HashOp::Keccak(chunks) => {
        let total: u64 = chunks.iter().map(|&n| word(n)).fold(0, u64::saturating_add);
        total
          .div_ceil(100)
          .saturating_mul(config.keccak_per_100_bytes)
          .saturating_add(word(chunks.len()).saturating_mul(config.keccak_per_chunk))
      },
    }
  }
}

/// A number in argument position of a derived `Show`: negative ones are
/// parenthesised.
struct ShowArg<'a, T>(&'a T);

impl<T: fmt::Display + Signed> fmt::Display for ShowArg<'_, T> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if self.0.is_negative() {
      write!(f, "({})", self.0)
    } else {
      write!(f, "{}", self.0)
    }
  }
}

trait Signed {
  fn is_negative(&self) -> bool;
}

impl Signed for i64 {
  fn is_negative(&self) -> bool {
    *self < 0
  }
}

impl Signed for Integer {
  fn is_negative(&self) -> bool {
    self.signum() < 0
  }
}

/// `Data.Decimal`'s `Show`, which ignores precedence: the sign, then the
/// mantissa's digits with a point `places` from the right.
fn show_decimal(d: &Decimal) -> String {
  let mut o = String::new();
  let digits = d.mantissa().abs().to_string();
  if d.mantissa().signum() < 0 {
    o.push('-');
  }
  let places = usize::from(d.places());
  if places == 0 {
    o.push_str(&digits);
    return o;
  }
  let padded = format!("{}{digits}", "0".repeat((places + 1).saturating_sub(digits.len())));
  let (int, frac) = padded.split_at(padded.len() - places);
  o.push_str(int);
  o.push('.');
  o.push_str(frac);
  o
}

/// `show` of a `Text`: GHC's string literal escapes.
fn show_text(s: &str) -> String {
  const ASCII: [&str; 32] = [
    "NUL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "a", "b", "t", "n", "v", "f", "r", "SO", "SI", "DLE", "DC1",
    "DC2", "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM", "SUB", "ESC", "FS", "GS", "RS", "US",
  ];
  let mut o = String::from('"');
  let mut chars = s.chars().peekable();
  while let Some(c) = chars.next() {
    let next = chars.peek().copied();
    match c {
      '"' => o.push_str("\\\""),
      '\\' => o.push_str("\\\\"),
      '\u{7f}' => o.push_str("\\DEL"),
      ' '..='~' => o.push(c),
      c if u32::from(c) > 0x7f => {
        o.push('\\');
        o.push_str(&u32::from(c).to_string());
        if next.is_some_and(|n| n.is_ascii_digit()) {
          o.push_str("\\&");
        }
      },
      c => {
        o.push('\\');
        o.push_str(u8::try_from(c).map_or("", |b| ASCII[usize::from(b)]));
        if c == '\u{e}' && next == Some('H') {
          o.push_str("\\&");
        }
      },
    }
  }
  o.push('"');
  o
}

/// The derived record `Show` of a `FullyQualifiedName`.
fn show_fqn(f: &FullyQualifiedName) -> String {
  let namespace = f
    .module
    .namespace
    .as_ref()
    .map_or_else(|| "Nothing".to_owned(), |ns| format!("Just {}", show_text(&ns.0)));
  format!(
    "FullyQualifiedName {{_fqModule = ModuleName {{_mnName = {}, _mnNamespace = {namespace}}}, _fqName = {}, _fqHash = ModuleHash {{_mhHash = \"{}\"}}}}",
    show_text(&f.module.name),
    show_text(&f.name),
    f.hash
  )
}

/// The reference's `CoreBuiltin` constructor names, in the order of
/// [`Builtin`].
const HASKELL_BUILTIN_NAMES: [&str; Builtin::ALL.len()] = [
  "CoreAdd",
  "CoreSub",
  "CoreMultiply",
  "CoreDivide",
  "CoreNegate",
  "CoreAbs",
  "CorePow",
  "CoreNot",
  "CoreEq",
  "CoreNeq",
  "CoreGT",
  "CoreGEQ",
  "CoreLT",
  "CoreLEQ",
  "CoreBitwiseAnd",
  "CoreBitwiseOr",
  "CoreBitwiseXor",
  "CoreBitwiseFlip",
  "CoreBitShift",
  "CoreRound",
  "CoreCeiling",
  "CoreFloor",
  "CoreRoundPrec",
  "CoreCeilingPrec",
  "CoreFloorPrec",
  "CoreExp",
  "CoreLn",
  "CoreSqrt",
  "CoreLogBase",
  "CoreLength",
  "CoreTake",
  "CoreDrop",
  "CoreConcat",
  "CoreReverse",
  "CoreContains",
  "CoreSort",
  "CoreSortObject",
  "CoreRemove",
  "CoreMod",
  "CoreMap",
  "CoreFilter",
  "CoreZip",
  "CoreIntToStr",
  "CoreStrToInt",
  "CoreStrToIntBase",
  "CoreFold",
  "CoreDistinct",
  "CoreFormat",
  "CoreEnumerate",
  "CoreEnumerateStepN",
  "CoreShow",
  "CoreReadMsg",
  "CoreReadMsgDefault",
  "CoreReadInteger",
  "CoreReadDecimal",
  "CoreReadString",
  "CoreReadKeyset",
  "CoreEnforceGuard",
  "CoreEnforceKeyset",
  "CoreKeysetRefGuard",
  "CoreAt",
  "CoreMakeList",
  "CoreB64Encode",
  "CoreB64Decode",
  "CoreStrToList",
  "CoreYield",
  "CoreYieldToChain",
  "CoreResume",
  "CoreBind",
  "CoreRequireCapability",
  "CoreComposeCapability",
  "CoreInstallCapability",
  "CoreEmitEvent",
  "CoreCreateCapabilityGuard",
  "CoreCreateCapabilityPactGuard",
  "CoreCreateModuleGuard",
  "CoreCreateDefPactGuard",
  "CoreCreateTable",
  "CoreDescribeKeyset",
  "CoreDescribeModule",
  "CoreDescribeTable",
  "CoreDefineKeySet",
  "CoreDefineKeysetData",
  "CoreFoldDb",
  "CoreInsert",
  "CoreKeys",
  "CoreRead",
  "CoreSelect",
  "CoreSelectWithFields",
  "CoreUpdate",
  "CoreWithDefaultRead",
  "CoreWithRead",
  "CoreWrite",
  "CoreTxHash",
  "CoreAndQ",
  "CoreOrQ",
  "CoreWhere",
  "CoreNotQ",
  "CoreHash",
  "CoreContinue",
  "CoreParseTime",
  "CoreFormatTime",
  "CoreTime",
  "CoreAddTime",
  "CoreDiffTime",
  "CoreHours",
  "CoreMinutes",
  "CoreDays",
  "CoreCompose",
  "CoreCreatePrincipal",
  "CoreIsPrincipal",
  "CoreTypeOfPrincipal",
  "CoreValidatePrincipal",
  "CoreNamespace",
  "CoreDefineNamespace",
  "CoreDescribeNamespace",
  "CoreChainData",
  "CoreIsCharset",
  "CorePactId",
  "CoreZkPairingCheck",
  "CoreZKScalarMult",
  "CoreZkPointAdd",
  "CorePoseidonHashHackachain",
  "CoreTypeOf",
  "CoreDec",
  "CoreCond",
  "CoreIdentity",
  "CoreVerifySPV",
  "CoreEnforceVerifier",
  "CoreAcquireModuleAdmin",
  "CoreHyperlaneMessageId",
  "CoreHyperlaneDecodeMessage",
  "CoreHyperlaneEncodeMessage",
  "CoreReadWithFields",
  "CoreListModules",
  "CoreStaticRedeploy",
  "CoreHashKeccak256",
  "CoreHashPoseidon",
];

/// Integers up to this many bits are priced flat.
const INT_COST_UPPER_BOUND: u64 = 664;

/// One charge as the gas log keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GasLogEntry {
  /// The charge, rendered as the reference's `Show` of its `GasArgs`.
  pub args: String,
  pub span: Span,
  /// The innermost function running when the charge was made, whose
  /// source `span` is in.
  pub frame: Option<FullyQualifiedName>,
  pub milligas: u64,
}

/// The running total in milligas.
#[derive(Clone, Debug)]
pub struct GasMeter {
  pub model: GasModel,
  /// In milligas. Without a limit nothing is recorded.
  pub limit: Option<u64>,
  pub used: u64,
  /// Every charge since the log was last read, while it is enabled.
  pub log: Option<Vec<GasLogEntry>>,
}

/// A charge took the total past the limit; both in milligas.
#[derive(Clone, Copy, Debug)]
pub struct Exceeded {
  pub limit: u64,
  pub used: u64,
}

impl GasMeter {
  #[must_use]
  pub fn new(model: GasModel, limit: Option<u64>) -> Self {
    Self {
      model,
      limit,
      used: 0,
      log: None,
    }
  }

  /// Whether charges are recorded at all; costs need not be computed
  /// otherwise. The free model records too, at its own costs.
  #[must_use]
  pub fn active(&self) -> bool {
    self.limit.is_some()
  }

  #[must_use]
  pub fn config(&self) -> &'static GasCostConfig {
    GasCostConfig::of(self.model)
  }

  /// Adds `cost` and fails if the new total passes the limit. The total
  /// keeps the overshoot.
  ///
  /// # Errors
  ///
  /// The limit and the new total when the total passes the limit.
  pub fn charge(&mut self, cost: u64) -> Result<(), Exceeded> {
    let Some(limit) = self.limit else { return Ok(()) };
    self.used = self.used.saturating_add(cost);
    if self.used > limit {
      return Err(Exceeded { limit, used: self.used });
    }
    Ok(())
  }

  /// How many bytes `sizeOf` may count before the remaining gas could no
  /// longer pay for them.
  #[must_use]
  pub fn size_limit(&self) -> u64 {
    match self.limit {
      Some(l) => l.saturating_sub(self.used) / self.config().size_of_byte_penalty,
      None => u64::MAX,
    }
  }
}

/// Milligas to whole gas, rounding up.
#[must_use]
pub fn to_gas(milligas: u64) -> u64 {
  milligas.div_ceil(1000)
}

/// `numberOfBits`: `integerLog2# |x| + 1`, where the logarithm of 0 is 0, so
/// 0 counts as one bit.
#[must_use]
pub fn number_of_bits(i: &Integer) -> u64 {
  i.bits().max(1)
}

/// `integerBits`: a machine-sized integer counts as 64 bits.
#[must_use]
pub fn integer_bits(i: &Integer) -> u64 {
  if i.to_i64().is_some() { 64 } else { i.bits() }
}

/// The larger operand by signed comparison, which the reference prices.
fn larger<'a>(a: &'a Integer, b: &'a Integer) -> &'a Integer {
  if a > b { a } else { b }
}

#[must_use]
pub fn int_add_cost(a: &Integer, b: &Integer) -> u64 {
  let n = number_of_bits(larger(a, b));
  if n <= INT_COST_UPPER_BOUND {
    30
  } else {
    n.saturating_mul(n) / 6400
  }
}

/// Multiplication and division are priced alike.
#[must_use]
pub fn int_mul_cost(a: &Integer, b: &Integer) -> u64 {
  let n = number_of_bits(larger(a, b));
  if n <= INT_COST_UPPER_BOUND {
    3 * n / 20 + 26
  } else {
    n.saturating_mul(n) / 6400
  }
}

#[must_use]
pub fn int_div_cost(a: &Integer, b: &Integer) -> u64 {
  int_mul_cost(a, b)
}

/// `intPowCost`: `(2L - 2) * ceiling(avg ** 2)` with
/// `avg = bits(base) * ceiling(2 ** ((L - 1) / 2))` and `L = bits(power)`,
/// all on saturating words.
#[must_use]
pub fn int_pow_cost(base: &Integer, power: &Integer) -> u64 {
  let base_bits = number_of_bits(base);
  let power_bits = number_of_bits(power);
  let total_mults = power_bits.saturating_mul(2).saturating_sub(2);
  let avg = base_bits.saturating_mul(ceil_pow2_half(power_bits.saturating_sub(1)));
  total_mults.saturating_mul(ceil_double_square(avg))
}

/// `intShiftCost`.
#[must_use]
pub fn int_shift_cost(lhs: &Integer, rhs: &Integer) -> u64 {
  if rhs.signum() <= 0 {
    return 0;
  }
  let rhs_word = rhs.to_i64().map_or(u64::MAX, |r| u64::try_from(r).unwrap_or(0));
  let pow = int_pow_cost(&Integer::from(2), rhs);
  let width = number_of_bits(lhs).max(rhs_word);
  pow.saturating_add(width.saturating_mul(3) / 20 + 26)
}

/// `ceiling (2 ** (e / 2))` as the reference's `Double` arithmetic gives
/// it, saturated to a word. For odd `e` the power is `2^k * sqrt 2`, whose
/// nearest double is `round(sqrt 2 * 2^52) * 2^(k - 52)`.
fn ceil_pow2_half(e: u64) -> u64 {
  let k = e / 2;
  if e.is_multiple_of(2) {
    return if k >= 64 { u64::MAX } else { 1 << k };
  }
  if k < 52 {
    // Irrational and far from any integer at this size: the ceiling is one
    // past the integer square root.
    return u64::try_from(isqrt_u128(1u128 << (2 * k + 1))).unwrap_or(u64::MAX) + 1;
  }
  let floor = isqrt_u128(1u128 << 105);
  let mantissa = if (2 * floor + 1) * (2 * floor + 1) < 1u128 << 107 {
    floor + 1
  } else {
    floor
  };
  let shift = k - 52;
  if shift >= 11 {
    return u64::MAX;
  }
  u64::try_from(mantissa << shift).unwrap_or(u64::MAX)
}

/// `ceiling (fromIntegral x ** 2)`: the word converted to the nearest
/// double, squared, rounded to the nearest double.
fn ceil_double_square(x: u64) -> u64 {
  let d = round_to_double(u128::from(x));
  let Some(sq) = d.checked_mul(d) else { return u64::MAX };
  u64::try_from(round_to_double(sq)).unwrap_or(u64::MAX)
}

/// The integer nearest `x` with at most 53 significant bits, ties to even.
fn round_to_double(x: u128) -> u128 {
  let bits = 128 - x.leading_zeros();
  if bits <= 53 {
    return x;
  }
  let drop = bits - 53;
  let q = x >> drop;
  let r = x & ((1u128 << drop) - 1);
  let half = 1u128 << (drop - 1);
  let q = if r > half || (r == half && q & 1 == 1) {
    q + 1
  } else {
    q
  };
  q << drop
}

fn isqrt_u128(n: u128) -> u128 {
  if n < 2 {
    return n;
  }
  let mut x = 1u128 << (128 - n.leading_zeros()).div_ceil(2);
  loop {
    let y = u128::midpoint(x, n / x);
    if y >= x {
      return x;
    }
    x = y;
  }
}

/// The flat cost charged when a native is applied to all its arguments.
#[must_use]
pub fn native_cost(b: Builtin) -> u64 {
  use Builtin as B;
  match b {
    B::ReadMsg
    | B::ReadMsgDefault
    | B::ReadInteger
    | B::ReadDecimal
    | B::ReadString
    | B::ReadKeyset
    | B::CreateModuleGuard
    | B::CreateDefPactGuard => 2 * GasCostConfig::TABLE.native_basic_work,
    B::BitwiseAnd
    | B::BitwiseOr
    | B::BitwiseXor
    | B::BitwiseFlip
    | B::Base64Encode
    | B::Base64Decode
    | B::StrToList
    | B::AddTime
    | B::DiffTime
    | B::Hours
    | B::Minutes
    | B::Days
    | B::ValidatePrincipal => 250,
    B::Resume
    | B::RequireCapability
    | B::ComposeCapability
    | B::InstallCapability
    | B::ParseTime
    | B::FormatTime
    | B::Time
    | B::ChainData
    | B::IsCharset => 500,
    B::Ln | B::Sqrt | B::LogBase | B::EmitEvent | B::HashKeccak256 => 1_000,
    B::Exp
    | B::EnforceGuard
    | B::EnforceKeyset
    | B::KeysetRefGuard
    | B::HyperlaneMessageId
    | B::HyperlaneDecodeMessage
    | B::HyperlaneEncodeMessage => 2_000,
    B::DefineKeySet | B::DefineKeysetData => 5_000,
    B::EnforceVerifier => 10_000,
    B::AcquireModuleAdmin => 20_000,
    B::Insert | B::Update | B::Write | B::DefineNamespace => GasCostConfig::TABLE.write_penalty,
    B::Read | B::WithDefaultRead | B::WithRead | B::ReadWithFields => GasCostConfig::TABLE.read_penalty,
    B::DescribeKeyset | B::DescribeModule | B::DescribeTable | B::DescribeNamespace | B::ListModules | B::VerifySPV => {
      GasCostConfig::TABLE.metadata_tx_penalty
    },
    B::PoseidonHashHackachain | B::HashPoseidon => 124_000,
    B::CreateTable => 250_000,
    B::FoldDb | B::Keys | B::Select | B::SelectWithFields => GasCostConfig::TABLE.select_penalty,
    _ => GasCostConfig::TABLE.native_basic_work,
  }
}

/// `transExpCost`: `(2L - 2) * ceiling(avg ** 2.5)` with
/// `avg = 2 * ceiling(2 ** ((L - 1) / 2))` and `L = bits(power)`, the
/// power taken as `Double`s.
fn exp_cost(power: &Integer) -> u64 {
  let l = number_of_bits(power);
  let total_mults = l.saturating_mul(2).saturating_sub(2);
  let avg = 2u64.saturating_mul(ceil_pow2_half(l.saturating_sub(1)));
  total_mults.saturating_mul(ceil_pow_5_halves(avg))
}

/// `ceiling (fromIntegral x ** 2.5)`: `x` rounded to the nearest double,
/// raised to 2.5 and correctly rounded to a double, then the ceiling,
/// saturated to a word.
fn ceil_pow_5_halves(x: u64) -> u64 {
  let x = Integer::from_big(round_to_double(u128::from(x)).into());
  let v = &(&x * &x) * &(&(&x * &x) * &x);
  // Scale so the root has at least 55 bits, then round it to 53.
  let root_bits = isqrt(&v).bits();
  let half_shift = 55u64.saturating_sub(root_bits);
  let scaled = v.shift(&Integer::from(i64::try_from(2 * half_shift).unwrap_or(0)));
  let q = isqrt(&scaled);
  let exact = &q * &q == scaled;
  let drop = q.bits().saturating_sub(53);
  let shift = |n: &Integer, by: u64| n.shift(&Integer::from(i64::try_from(by).unwrap_or(i64::MAX)));
  let unshift = |n: &Integer, by: u64| n.shift(&Integer::from(-i64::try_from(by).unwrap_or(i64::MAX)));
  let mut mantissa = unshift(&q, drop);
  if drop > 0 {
    let rem = &q - &shift(&mantissa, drop);
    let half = shift(&Integer::ONE, drop - 1);
    let up = rem > half || (rem == half && (!exact || !mantissa.is_even()));
    if up {
      mantissa = &mantissa + &Integer::ONE;
    }
  }
  let rounded = shift(&mantissa, drop);
  let unit = shift(&Integer::ONE, half_shift);
  let ceiling = unshift(&(&(&rounded + &unit) - &Integer::ONE), half_shift);
  ceiling.to_i64().map_or(u64::MAX, |c| u64::try_from(c).unwrap_or(0))
}

/// The integer square root, rounded down, of a non-negative integer.
fn isqrt(n: &Integer) -> Integer {
  if n.signum() <= 0 {
    return Integer::ZERO;
  }
  let mut x = Integer::ONE.shift(&Integer::from(i64::try_from(n.bits().div_ceil(2)).unwrap_or(i64::MAX)));
  loop {
    let y = (&x + &n.div_floor(&x).unwrap_or(Integer::ZERO)).shift(&Integer::from(-1));
    if y >= x {
      return x;
    }
    x = y;
  }
}

/// The ceiling of a decimal as a word: zero below one.
fn ceil_word(d: &Decimal) -> u64 {
  let c = d.round_with(kda_pact_num::Rounding::Ceiling, 0);
  if c.mantissa().signum() <= 0 {
    0
  } else {
    sat_u64(c.mantissa())
  }
}

/// `ceiling (log (log n))` for an `n`-bit operand; zero where the double
/// logarithm is negative or infinite.
fn ceil_ln_ln(n: u64) -> u64 {
  if n < 3 {
    return 0;
  }
  ceil_word(&ln(&ln(&Decimal::from_integer(Integer::from(
    i64::try_from(n).unwrap_or(i64::MAX),
  )))))
}

/// `cost_ln`: `n * ceiling ((log n) ** 2) * ceiling (log (log n))` for the
/// operand's bit count `n`.
fn ln_cost(p: &Integer) -> u64 {
  let n = number_of_bits(p);
  if n < 2 {
    return 0;
  }
  let ln_n = ln(&Decimal::from_integer(Integer::from(
    i64::try_from(n).unwrap_or(i64::MAX),
  )));
  n.saturating_mul(ceil_word(&ln_n.mul(&ln_n)))
    .saturating_mul(ceil_ln_ln(n))
}

/// `TransSqrt`: `n * ceiling (log n) * ceiling (log (log n))` for a
/// positive operand of `n` bits.
fn sqrt_cost(p: &Integer) -> u64 {
  if p.signum() <= 0 {
    return 0;
  }
  let n = number_of_bits(p);
  n.saturating_mul(ceil_ln(n)).saturating_mul(ceil_ln_ln(n))
}

/// `floor(e^k)` for `k` in `0..=44`, the last power below `2^64`.
const FLOOR_EXP: [u64; 45] = [
  1,
  2,
  7,
  20,
  54,
  148,
  403,
  1096,
  2980,
  8103,
  22026,
  59874,
  162_754,
  442_413,
  1_202_604,
  3_269_017,
  8_886_110,
  24_154_952,
  65_659_969,
  178_482_300,
  485_165_195,
  1_318_815_734,
  3_584_912_846,
  9_744_803_446,
  26_489_122_129,
  72_004_899_337,
  195_729_609_428,
  532_048_240_601,
  1_446_257_064_291,
  3_931_334_297_144,
  10_686_474_581_524,
  29_048_849_665_247,
  78_962_960_182_680,
  214_643_579_785_916,
  583_461_742_527_454,
  1_586_013_452_313_430,
  4_311_231_547_115_195,
  11_719_142_372_802_611,
  31_855_931_757_113_756,
  86_593_400_423_993_746,
  235_385_266_837_019_985,
  639_843_493_530_054_949,
  1_739_274_941_520_501_047,
  4_727_839_468_229_346_561,
  12_851_600_114_359_308_275,
];

/// `ceiling (log n)` for `n >= 1`: the least `k` with `n <= e^k`. As `e^k`
/// is irrational for `k > 0`, that is `n <= floor(e^k)`.
#[must_use]
pub fn ceil_ln(n: u64) -> u64 {
  FLOOR_EXP.iter().position(|&e| n <= e).map_or(45, |k| k as u64)
}

/// `ln x` for a decimal `x >= 1`, to 50 places: halvings bring `x` below 2,
/// then `ln y = 2 atanh((y - 1) / (y + 1))`.
fn ln(x: &Decimal) -> Decimal {
  const PLACES: u8 = 50;
  let two = Decimal::from_integer(Integer::from(2));
  let ln2 = Decimal::parse("0.693147180559945309417232121458176568075500134360255254120680").unwrap_or_default();
  let mut reduced = x.clone();
  let mut halvings = 0i64;
  while reduced >= two {
    reduced = reduced.div(&two).unwrap_or_default().round_to(PLACES);
    halvings += 1;
  }
  let one = Decimal::from_integer(Integer::ONE);
  let ratio = reduced
    .sub(&one)
    .div(&reduced.add(&one))
    .unwrap_or_default()
    .round_to(PLACES);
  let z2 = ratio.mul(&ratio).round_to(PLACES);
  let mut power = ratio;
  let mut sum = Decimal::default();
  let mut denom = 1i64;
  while !power.is_zero() {
    let term = power
      .div(&Decimal::from_integer(Integer::from(denom)))
      .unwrap_or_default();
    sum = sum.add(&term).round_to(PLACES);
    power = power.mul(&z2).round_to(PLACES);
    denom += 2;
  }
  sum
    .mul(&two)
    .add(&ln2.mul(&Decimal::from_integer(Integer::from(halvings))))
    .round_to(PLACES)
}

/// `restrictKeysCost`: `ceiling (m * log (n / m + 1)) * 200` for a map of
/// `n` entries restricted to a set of `m`.
#[must_use]
pub fn restrict_keys_cost(n: u64, m: u64) -> u64 {
  if n == 0 {
    return 0;
  }
  if m == 0 {
    return u64::MAX;
  }
  let dec = |v: u64| Decimal::from_integer(Integer::from(i64::try_from(v).unwrap_or(i64::MAX)));
  let ratio = dec(n.saturating_add(m)).div(&dec(m)).unwrap_or_default();
  let product = dec(m).mul(&ln(&ratio));
  let ceil = product.round_with(kda_pact_num::Rounding::Ceiling, 0);
  sat_u64(ceil.mantissa()).saturating_mul(200)
}

fn sat_u64(i: &Integer) -> u64 {
  i.to_i64().map_or(u64::MAX, |v| u64::try_from(v).unwrap_or(0))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn pow_cost_matches_double_arithmetic() {
    // L = 1: no multiplications.
    assert_eq!(int_pow_cost(&Integer::from(2), &Integer::from(1)), 0);
    // base 2 (2 bits), power 3 (L = 2): 2 * ceiling((2 * ceiling(2 ** 0.5)) ** 2) = 2 * 16.
    assert_eq!(int_pow_cost(&Integer::from(2), &Integer::from(3)), 32);
    // power 255 (L = 8): 14 * ceiling((2 * ceiling(2 ** 3.5)) ** 2) = 14 * 24^2.
    assert_eq!(int_pow_cost(&Integer::from(2), &Integer::from(255)), 14 * 576);
    assert_eq!(ceil_pow2_half(105), 6_369_051_672_525_773);
  }

  #[test]
  fn logarithms() {
    assert_eq!(ceil_ln(1), 0);
    assert_eq!(ceil_ln(2), 1);
    assert_eq!(ceil_ln(3), 2);
    assert_eq!(ceil_ln(8), 3);
    // ceiling (3 * log (5 / 3 + 1)) = ceiling 2.94 = 3.
    assert_eq!(restrict_keys_cost(5, 3), 600);
    // ceiling (1 * log 2) = 1.
    assert_eq!(restrict_keys_cost(1, 1), 200);
  }

  #[test]
  fn rounding_to_double() {
    assert_eq!(round_to_double((1 << 53) + 1), 1 << 53);
    assert_eq!(round_to_double((1 << 53) + 3), (1 << 53) + 4);
  }
}

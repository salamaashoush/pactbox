//! Natives, in the reference's `CoreBuiltin` constructor order: a module
//! hash encodes a builtin by its position in this list.

use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Builtin {
  Add,
  Sub,
  Multiply,
  Divide,
  Negate,
  Abs,
  Pow,
  Not,
  Eq,
  Neq,
  Gt,
  Geq,
  Lt,
  Leq,
  BitwiseAnd,
  BitwiseOr,
  BitwiseXor,
  BitwiseFlip,
  BitShift,
  Round,
  Ceiling,
  Floor,
  RoundPrec,
  CeilingPrec,
  FloorPrec,
  Exp,
  Ln,
  Sqrt,
  LogBase,
  Length,
  Take,
  Drop,
  Concat,
  Reverse,
  Contains,
  Sort,
  SortObject,
  Remove,
  Mod,
  Map,
  Filter,
  Zip,
  IntToStr,
  StrToInt,
  StrToIntBase,
  Fold,
  Distinct,
  Format,
  Enumerate,
  EnumerateStepN,
  Show,
  ReadMsg,
  ReadMsgDefault,
  ReadInteger,
  ReadDecimal,
  ReadString,
  ReadKeyset,
  EnforceGuard,
  EnforceKeyset,
  KeysetRefGuard,
  At,
  MakeList,
  Base64Encode,
  Base64Decode,
  StrToList,
  Yield,
  YieldToChain,
  Resume,
  Bind,
  RequireCapability,
  ComposeCapability,
  InstallCapability,
  EmitEvent,
  CreateCapabilityGuard,
  CreateCapabilityPactGuard,
  CreateModuleGuard,
  CreateDefPactGuard,
  CreateTable,
  DescribeKeyset,
  DescribeModule,
  DescribeTable,
  DefineKeySet,
  DefineKeysetData,
  FoldDb,
  Insert,
  Keys,
  Read,
  Select,
  SelectWithFields,
  Update,
  WithDefaultRead,
  WithRead,
  Write,
  TxHash,
  AndQ,
  OrQ,
  Where,
  NotQ,
  Hash,
  Continue,
  ParseTime,
  FormatTime,
  Time,
  AddTime,
  DiffTime,
  Hours,
  Minutes,
  Days,
  Compose,
  CreatePrincipal,
  IsPrincipal,
  TypeOfPrincipal,
  ValidatePrincipal,
  Namespace,
  DefineNamespace,
  DescribeNamespace,
  ChainData,
  IsCharset,
  PactId,
  ZkPairingCheck,
  ZkScalarMult,
  ZkPointAdd,
  PoseidonHashHackachain,
  TypeOf,
  Dec,
  Cond,
  Identity,
  VerifySPV,
  EnforceVerifier,
  AcquireModuleAdmin,
  HyperlaneMessageId,
  HyperlaneDecodeMessage,
  HyperlaneEncodeMessage,
  ReadWithFields,
  ListModules,
  StaticRedeploy,
  HashKeccak256,
  HashPoseidon,
}

/// Name and arity of each builtin, indexed by ordinal.
const TABLE: [(&str, u8); 138] = [
  ("+", 2),
  ("-", 2),
  ("*", 2),
  ("/", 2),
  ("negate", 1),
  ("abs", 1),
  ("^", 2),
  ("not", 1),
  ("=", 2),
  ("!=", 2),
  (">", 2),
  (">=", 2),
  ("<", 2),
  ("<=", 2),
  ("&", 2),
  ("|", 2),
  ("xor", 2),
  ("~", 1),
  ("shift", 2),
  ("round", 1),
  ("ceiling", 1),
  ("floor", 1),
  ("round-prec", 2),
  ("ceiling-prec", 2),
  ("floor-prec", 2),
  ("exp", 1),
  ("ln", 1),
  ("sqrt", 1),
  ("log", 2),
  ("length", 1),
  ("take", 2),
  ("drop", 2),
  ("concat", 1),
  ("reverse", 1),
  ("contains", 2),
  ("sort", 1),
  ("sort-object", 2),
  ("remove", 2),
  ("mod", 2),
  ("map", 2),
  ("filter", 2),
  ("zip", 3),
  ("int-to-str", 2),
  ("str-to-int", 1),
  ("str-to-int-base", 2),
  ("fold", 3),
  ("distinct", 1),
  ("format", 2),
  ("enumerate", 2),
  ("enumerate-step", 3),
  ("show", 1),
  ("read-msg", 1),
  ("read-msg-default", 0),
  ("read-integer", 1),
  ("read-decimal", 1),
  ("read-string", 1),
  ("read-keyset", 1),
  ("enforce-guard", 1),
  ("enforce-keyset", 1),
  ("keyset-ref-guard", 1),
  ("at", 2),
  ("make-list", 2),
  ("base64-encode", 1),
  ("base64-decode", 1),
  ("str-to-list", 1),
  ("yield", 1),
  ("yield-to-chain", 2),
  ("resume", 1),
  ("bind", 2),
  ("require-capability", 1),
  ("compose-capability", 1),
  ("install-capability", 1),
  ("emit-event", 1),
  ("create-capability-guard", 1),
  ("create-capability-pact-guard", 1),
  ("create-module-guard", 1),
  ("create-pact-guard", 1),
  ("create-table", 1),
  ("describe-keyset", 1),
  ("describe-module", 1),
  ("describe-table", 1),
  ("define-keyset", 2),
  ("define-read-keyset", 1),
  ("fold-db", 3),
  ("insert", 3),
  ("keys", 1),
  ("read", 2),
  ("select", 2),
  ("select-with-fields", 3),
  ("update", 3),
  ("with-default-read", 4),
  ("with-read", 3),
  ("write", 3),
  ("tx-hash", 0),
  ("and?", 3),
  ("or?", 3),
  ("where", 3),
  ("not?", 2),
  ("hash", 1),
  ("continue", 1),
  ("parse-time", 2),
  ("format-time", 2),
  ("time", 1),
  ("add-time", 2),
  ("diff-time", 2),
  ("hours", 1),
  ("minutes", 1),
  ("days", 1),
  ("compose", 3),
  ("create-principal", 1),
  ("is-principal", 1),
  ("typeof-principal", 1),
  ("validate-principal", 2),
  ("namespace", 1),
  ("define-namespace", 3),
  ("describe-namespace", 1),
  ("chain-data", 0),
  ("is-charset", 2),
  ("pact-id", 0),
  ("pairing-check", 2),
  ("scalar-mult", 3),
  ("point-add", 3),
  ("poseidon-hash-hack-a-chain", 1),
  ("typeof", 1),
  ("dec", 1),
  ("cond", 1),
  ("identity", 1),
  ("verify-spv", 2),
  ("enforce-verifier", 1),
  ("acquire-module-admin", 1),
  ("hyperlane-message-id", 1),
  ("hyperlane-decode-token-message", 1),
  ("hyperlane-encode-token-message", 1),
  ("read-with-fields", 3),
  ("list-modules", 0),
  ("static-redeploy", 1),
  ("hash-keccak256", 1),
  ("hash-poseidon", 1),
];

impl Builtin {
  pub const ALL: [Self; 138] = [
    Self::Add,
    Self::Sub,
    Self::Multiply,
    Self::Divide,
    Self::Negate,
    Self::Abs,
    Self::Pow,
    Self::Not,
    Self::Eq,
    Self::Neq,
    Self::Gt,
    Self::Geq,
    Self::Lt,
    Self::Leq,
    Self::BitwiseAnd,
    Self::BitwiseOr,
    Self::BitwiseXor,
    Self::BitwiseFlip,
    Self::BitShift,
    Self::Round,
    Self::Ceiling,
    Self::Floor,
    Self::RoundPrec,
    Self::CeilingPrec,
    Self::FloorPrec,
    Self::Exp,
    Self::Ln,
    Self::Sqrt,
    Self::LogBase,
    Self::Length,
    Self::Take,
    Self::Drop,
    Self::Concat,
    Self::Reverse,
    Self::Contains,
    Self::Sort,
    Self::SortObject,
    Self::Remove,
    Self::Mod,
    Self::Map,
    Self::Filter,
    Self::Zip,
    Self::IntToStr,
    Self::StrToInt,
    Self::StrToIntBase,
    Self::Fold,
    Self::Distinct,
    Self::Format,
    Self::Enumerate,
    Self::EnumerateStepN,
    Self::Show,
    Self::ReadMsg,
    Self::ReadMsgDefault,
    Self::ReadInteger,
    Self::ReadDecimal,
    Self::ReadString,
    Self::ReadKeyset,
    Self::EnforceGuard,
    Self::EnforceKeyset,
    Self::KeysetRefGuard,
    Self::At,
    Self::MakeList,
    Self::Base64Encode,
    Self::Base64Decode,
    Self::StrToList,
    Self::Yield,
    Self::YieldToChain,
    Self::Resume,
    Self::Bind,
    Self::RequireCapability,
    Self::ComposeCapability,
    Self::InstallCapability,
    Self::EmitEvent,
    Self::CreateCapabilityGuard,
    Self::CreateCapabilityPactGuard,
    Self::CreateModuleGuard,
    Self::CreateDefPactGuard,
    Self::CreateTable,
    Self::DescribeKeyset,
    Self::DescribeModule,
    Self::DescribeTable,
    Self::DefineKeySet,
    Self::DefineKeysetData,
    Self::FoldDb,
    Self::Insert,
    Self::Keys,
    Self::Read,
    Self::Select,
    Self::SelectWithFields,
    Self::Update,
    Self::WithDefaultRead,
    Self::WithRead,
    Self::Write,
    Self::TxHash,
    Self::AndQ,
    Self::OrQ,
    Self::Where,
    Self::NotQ,
    Self::Hash,
    Self::Continue,
    Self::ParseTime,
    Self::FormatTime,
    Self::Time,
    Self::AddTime,
    Self::DiffTime,
    Self::Hours,
    Self::Minutes,
    Self::Days,
    Self::Compose,
    Self::CreatePrincipal,
    Self::IsPrincipal,
    Self::TypeOfPrincipal,
    Self::ValidatePrincipal,
    Self::Namespace,
    Self::DefineNamespace,
    Self::DescribeNamespace,
    Self::ChainData,
    Self::IsCharset,
    Self::PactId,
    Self::ZkPairingCheck,
    Self::ZkScalarMult,
    Self::ZkPointAdd,
    Self::PoseidonHashHackachain,
    Self::TypeOf,
    Self::Dec,
    Self::Cond,
    Self::Identity,
    Self::VerifySPV,
    Self::EnforceVerifier,
    Self::AcquireModuleAdmin,
    Self::HyperlaneMessageId,
    Self::HyperlaneDecodeMessage,
    Self::HyperlaneEncodeMessage,
    Self::ReadWithFields,
    Self::ListModules,
    Self::StaticRedeploy,
    Self::HashKeccak256,
    Self::HashPoseidon,
  ];

  /// The name the reference prints for this builtin.
  #[must_use]
  pub fn name(self) -> &'static str {
    TABLE[self as usize].0
  }

  #[must_use]
  pub fn arity(self) -> usize {
    usize::from(TABLE[self as usize].1)
  }

  /// `coreBuiltinOverloads`: reached only by the argument count of a call
  /// to another native, never by its own name.
  #[must_use]
  pub fn is_overload(self) -> bool {
    self.overload_of().is_some()
  }

  /// The native whose call selects this overload by argument count.
  #[must_use]
  pub fn overload_of(self) -> Option<Self> {
    Some(match self {
      Self::EnumerateStepN => Self::Enumerate,
      Self::SelectWithFields => Self::Select,
      Self::SortObject => Self::Sort,
      Self::RoundPrec => Self::Round,
      Self::CeilingPrec => Self::Ceiling,
      Self::FloorPrec => Self::Floor,
      Self::StrToIntBase => Self::StrToInt,
      Self::ReadMsgDefault => Self::ReadMsg,
      Self::DefineKeysetData => Self::DefineKeySet,
      Self::YieldToChain => Self::Yield,
      Self::ReadWithFields => Self::Read,
      _ => return None,
    })
  }

  /// The native a name refers to: every builtin but the overloads, which
  /// only [`for_arity`](Self::for_arity) reaches (`coreBuiltinMap`).
  #[must_use]
  pub fn from_name(name: &str) -> Option<Self> {
    static NATIVES: LazyLock<Vec<(&'static str, Builtin)>> = LazyLock::new(|| {
      let mut v: Vec<_> = Builtin::ALL
        .iter()
        .filter(|b| !b.is_overload())
        .map(|&b| (b.name(), b))
        .collect();
      v.sort_unstable_by_key(|&(n, _)| n);
      v
    });
    let i = NATIVES.binary_search_by_key(&name, |&(n, _)| n).ok()?;
    Some(NATIVES[i].1)
  }

  /// `desugarAppArity`: the native an application of this one to `argc`
  /// arguments calls.
  #[must_use]
  pub fn for_arity(self, argc: usize) -> Self {
    match (self, argc) {
      (Self::Sub, 1) => Self::Negate,
      (Self::Enumerate, 3) => Self::EnumerateStepN,
      (Self::Select, 3) => Self::SelectWithFields,
      (Self::Sort, 2) => Self::SortObject,
      (Self::Round, 2) => Self::RoundPrec,
      (Self::Ceiling, 2) => Self::CeilingPrec,
      (Self::Floor, 2) => Self::FloorPrec,
      (Self::StrToInt, 2) => Self::StrToIntBase,
      (Self::ReadMsg, 0) => Self::ReadMsgDefault,
      (Self::DefineKeySet, 1) => Self::DefineKeysetData,
      (Self::Yield, 2) => Self::YieldToChain,
      (Self::Read, 3) => Self::ReadWithFields,
      _ => self,
    }
  }

  /// Applied to any number of arguments, which `desugarAppArity` passes as
  /// one list.
  #[must_use]
  pub fn takes_arguments_as_list(self) -> bool {
    matches!(self, Self::PoseidonHashHackachain | Self::HashPoseidon)
  }

  /// The position the module hash encodes.
  #[must_use]
  pub fn ordinal(self) -> u8 {
    self as u8
  }

  #[must_use]
  pub fn from_ordinal(ordinal: u8) -> Option<Self> {
    Self::ALL.get(usize::from(ordinal)).copied()
  }
}

#[cfg(test)]
mod tests {
  use super::Builtin;

  #[test]
  fn ordinals_round_trip() {
    for (i, b) in Builtin::ALL.iter().enumerate() {
      assert_eq!(usize::from(b.ordinal()), i);
      assert_eq!(Builtin::from_ordinal(b.ordinal()), Some(*b));
    }
  }

  #[test]
  fn overloads_are_the_references_eleven() {
    let names: Vec<&str> = Builtin::ALL
      .iter()
      .filter(|b| b.is_overload())
      .map(|b| b.name())
      .collect();
    assert_eq!(
      names,
      [
        "round-prec",
        "ceiling-prec",
        "floor-prec",
        "sort-object",
        "str-to-int-base",
        "enumerate-step",
        "read-msg-default",
        "yield-to-chain",
        "define-read-keyset",
        "select-with-fields",
        "read-with-fields",
      ]
    );
    assert!(!Builtin::Negate.is_overload());
  }
}

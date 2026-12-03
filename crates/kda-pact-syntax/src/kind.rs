use std::fmt;

/// Token and node kinds. The token kinds come first, in the order the
/// reference grammar declares its tokens, because that order is the order of
/// every expected-token list in an on-chain parse error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum SyntaxKind {
  Let,
  LetStar,
  Lambda,
  ModuleKw,
  InterfaceKw,
  UseKw,
  DefunKw,
  DefcapKw,
  DefconstKw,
  DefschemaKw,
  DeftableKw,
  DefpactKw,
  BlessKw,
  ImplementsKw,
  True,
  False,
  DocAnn,
  ModelAnn,
  EventAnn,
  ManagedAnn,
  StepKw,
  StepWithRollbackKw,
  LBrace,
  RBrace,
  LParen,
  RParen,
  LBracket,
  RBracket,
  Comma,
  DynAcc,
  Colon,
  BindAssign,
  Dot,
  Ident,
  Number,
  String,
  Tick,
  // Trivia and lexer errors.
  Whitespace,
  Comment,
  LexError,
  // Nodes.
  SourceFile,
  Module,
  Interface,
  Use,
  ImportList,
  Implements,
  Bless,
  Governance,
  Defun,
  Defcap,
  Defconst,
  Defschema,
  Deftable,
  Defpact,
  Step,
  StepWithRollback,
  ParamList,
  Param,
  TypeAnn,
  TypeList,
  TypeModRef,
  TypeObject,
  TypeName,
  ModuleRef,
  Name,
  DocAnnotation,
  DocString,
  ModelAnnotation,
  Managed,
  Event,
  LambdaExpr,
  LetExpr,
  BinderList,
  Binder,
  App,
  List,
  Object,
  Field,
  Binding,
  BindPair,
  Var,
  Integer,
  Decimal,
  StringLit,
  Bool,
  Unit,
  PropSeq,
  PropList,
  PropAtom,
  Error,
  // Opt-in extended syntax nodes (must remain strictly after Error).
  TypeApp,
  WitnessParamGroup,
  Defcircuit,
  Defledger,
  Definit,
  Defenum,
  MatchExpr,
  MatchArm,
  PunnedField,
}

pub(crate) const TOKEN_COUNT: u8 = SyntaxKind::Tick as u8 + 1;

impl SyntaxKind {
  #[must_use]
  pub fn is_trivia(self) -> bool {
    matches!(self, Self::Whitespace | Self::Comment)
  }

  #[must_use]
  pub fn is_token(self) -> bool {
    self <= Self::LexError
  }

  /// The token's name as the reference grammar's `%token` block spells it.
  #[must_use]
  pub fn grammar_name(self) -> &'static str {
    use SyntaxKind as K;
    match self {
      K::Let => "let",
      K::LetStar => "letstar",
      K::Lambda => "lam",
      K::ModuleKw => "module",
      K::InterfaceKw => "interface",
      K::UseKw => "import",
      K::DefunKw => "defun",
      K::DefcapKw => "defcap",
      K::DefconstKw => "defconst",
      K::DefschemaKw => "defschema",
      K::DeftableKw => "deftable",
      K::DefpactKw => "defpact",
      K::BlessKw => "bless",
      K::ImplementsKw => "implements",
      K::True => "true",
      K::False => "false",
      K::DocAnn => "docAnn",
      K::ModelAnn => "modelAnn",
      K::EventAnn => "eventAnn",
      K::ManagedAnn => "managedAnn",
      K::StepKw => "step",
      K::StepWithRollbackKw => "steprb",
      K::LBrace => "'{'",
      K::RBrace => "'}'",
      K::LParen => "'('",
      K::RParen => "')'",
      K::LBracket => "'['",
      K::RBracket => "']'",
      K::Comma => "','",
      K::DynAcc => "'::'",
      K::Colon => "':'",
      K::BindAssign => "':='",
      K::Dot => "'.'",
      K::Ident => "IDENT",
      K::Number => "NUM",
      K::String => "STR",
      K::Tick => "TICK",
      _ => "",
    }
  }

  /// The canonical spelling of a keyword or punctuation token. The lexer
  /// accepts some non-ASCII spellings (`l\u{165}t` is `let`), and the
  /// reference renders the kind, not the source text.
  #[must_use]
  pub fn canonical_text(self) -> &'static str {
    use SyntaxKind as K;
    match self {
      K::Let => "let",
      K::LetStar => "let*",
      K::Lambda => "lambda",
      K::ModuleKw => "module",
      K::InterfaceKw => "interface",
      K::UseKw => "use",
      K::DefunKw => "defun",
      K::DefcapKw => "defcap",
      K::DefconstKw => "defconst",
      K::DefschemaKw => "defschema",
      K::DeftableKw => "deftable",
      K::DefpactKw => "defpact",
      K::BlessKw => "bless",
      K::ImplementsKw => "implements",
      K::True => "true",
      K::False => "false",
      K::DocAnn => "@doc",
      K::ModelAnn => "@model",
      K::EventAnn => "@event",
      K::ManagedAnn => "@managed",
      K::StepKw => "step",
      K::StepWithRollbackKw => "step-with-rollback",
      K::LBrace => "{",
      K::RBrace => "}",
      K::LParen => "(",
      K::RParen => ")",
      K::LBracket => "[",
      K::RBracket => "]",
      K::Comma => ",",
      K::DynAcc => "::",
      K::Colon => ":",
      K::BindAssign => ":=",
      K::Dot => ".",
      _ => "",
    }
  }

  pub(crate) fn from_token_index(i: u8) -> Self {
    debug_assert!(i < TOKEN_COUNT);
    TOKEN_KINDS[usize::from(i)]
  }
}

const TOKEN_KINDS: [SyntaxKind; TOKEN_COUNT as usize] = {
  use SyntaxKind as K;
  [
    K::Let,
    K::LetStar,
    K::Lambda,
    K::ModuleKw,
    K::InterfaceKw,
    K::UseKw,
    K::DefunKw,
    K::DefcapKw,
    K::DefconstKw,
    K::DefschemaKw,
    K::DeftableKw,
    K::DefpactKw,
    K::BlessKw,
    K::ImplementsKw,
    K::True,
    K::False,
    K::DocAnn,
    K::ModelAnn,
    K::EventAnn,
    K::ManagedAnn,
    K::StepKw,
    K::StepWithRollbackKw,
    K::LBrace,
    K::RBrace,
    K::LParen,
    K::RParen,
    K::LBracket,
    K::RBracket,
    K::Comma,
    K::DynAcc,
    K::Colon,
    K::BindAssign,
    K::Dot,
    K::Ident,
    K::Number,
    K::String,
    K::Tick,
  ]
};

/// A set of grammar tokens.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TokenSet(u64);

impl TokenSet {
  pub const EMPTY: Self = Self(0);

  #[must_use]
  pub const fn new(kinds: &[SyntaxKind]) -> Self {
    let mut bits = 0u64;
    let mut i = 0;
    while i < kinds.len() {
      bits |= 1 << kinds[i] as u8;
      i += 1;
    }
    Self(bits)
  }

  #[must_use]
  pub const fn contains(self, kind: SyntaxKind) -> bool {
    (kind as u8) < 64 && self.0 & (1 << kind as u8) != 0
  }

  #[must_use]
  pub const fn union(self, other: Self) -> Self {
    Self(self.0 | other.0)
  }

  /// Members in grammar declaration order.
  pub fn iter(self) -> impl Iterator<Item = SyntaxKind> {
    (0..TOKEN_COUNT)
      .filter(move |&i| self.0 & (1 << i) != 0)
      .map(SyntaxKind::from_token_index)
  }
}

impl fmt::Debug for TokenSet {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_set().entries(self.iter()).finish()
  }
}

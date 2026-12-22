//! Input generators: character soup aimed at the lexer, and random
//! derivations of the reference grammar (`Parser.y`), mutated at the token
//! level, aimed at the parser's error sites.

use std::collections::BTreeMap;

/// Fragments on the lexer's edges: rule-order ties, the low-byte truncation
/// of non-Latin-1 characters, and every string escape.
const PIECES: &[&str] = &[
  "(",
  ")",
  "{",
  "}",
  "[",
  "]",
  ",",
  ".",
  ":",
  "::",
  ":=",
  "'",
  "\"",
  "\\",
  ";",
  "\n",
  " ",
  "\t",
  "\r",
  "-",
  "1",
  "42",
  "a",
  "x-y",
  "let",
  "let*",
  "letx",
  "lambda",
  "@doc",
  "@docs",
  "@model",
  "step",
  "step-with-rollback",
  "true",
  "`",
  "\u{141}",
  "\u{120}",
  "\u{10A}",
  "\u{122}",
  "\u{128}",
  "\u{130}",
  "\u{12D}",
  "\u{252D}",
  "\u{252D}1",
  "\u{13B}",
  "\u{165}",
  "\u{E9}",
  "\u{A0}",
  "\u{85}",
  "\u{2003}",
  "\u{2028}",
  "\u{1F600}",
  "\\n",
  "\\t",
  "\\r",
  "\\q",
  "\\\"",
  "\\ \\",
  "\\\n  \\",
  "\\\u{2003}\\",
  "'a-b_",
  "'1",
  "-5",
  "-5x",
  "1.5",
  "\"ok\"",
  "; c\n",
  "\0",
];

/// Pieces that lex cleanly on their own, so a case built mostly from them
/// reaches its one error late in the input.
const CLEAN: &[&str] = &[
  "(",
  ")",
  "{",
  "}",
  "[",
  "]",
  ",",
  ".",
  ":",
  "::",
  ":=",
  " ",
  "\n",
  "\t",
  "-",
  "1",
  "42",
  "a",
  "x-y",
  "let",
  "let*",
  "@doc",
  "step",
  "true",
  "\u{141}",
  "\u{120}",
  "\u{10A}",
  "\u{165}",
  "\u{252D}",
  "'a-b_",
  "-5",
  "1.5",
  "\"ok\"",
  "\"a\\nb\"",
  "; c\n",
  "\"x\\\n   \\y\"",
];

pub(crate) fn chars(rng: &mut fastrand::Rng) -> String {
  let n = rng.usize(1..14);
  if rng.bool() {
    let mut out: String = (0..n).map(|_| CLEAN[rng.usize(..CLEAN.len())]).collect();
    if rng.bool() {
      let at = out
        .char_indices()
        .map(|(i, _)| i)
        .nth(rng.usize(..out.chars().count()))
        .unwrap_or(0);
      out.insert_str(at, PIECES[rng.usize(..PIECES.len())]);
    }
    out
  } else {
    (0..n).map(|_| PIECES[rng.usize(..PIECES.len())]).collect()
  }
}

fn lexeme(terminal: &str, rng: &mut fastrand::Rng) -> &'static str {
  const IDENTS: &[&str] = &[
    "a", "x", "foo", "free", "coin", "integer", "string", "decimal", "bool", "object", "table", "list", "keyset",
    "guard", "time", "unit", "bogus", "+", "enforce",
  ];
  const NUMS: &[&str] = &["1", "0", "-2", "123", "007"];
  const STRS: &[&str] = &["\"s\"", "\"\"", "\"a b\"", "\"esc\\n\""];
  const TICKS: &[&str] = &["'t", "'k-1", "'a_b"];
  let pick = |xs: &'static [&'static str], rng: &mut fastrand::Rng| xs[rng.usize(..xs.len())];
  match terminal {
    "IDENT" => pick(IDENTS, rng),
    "NUM" => pick(NUMS, rng),
    "STR" => pick(STRS, rng),
    "TICK" => pick(TICKS, rng),
    "letstar" => "let*",
    "lam" => "lambda",
    "import" => "use",
    "docAnn" => "@doc",
    "modelAnn" => "@model",
    "eventAnn" => "@event",
    "managedAnn" => "@managed",
    "steprb" => "step-with-rollback",
    quoted if quoted.starts_with('\'') => {
      let inner = &quoted[1..quoted.len() - 1];
      match inner {
        "{" => "{",
        "}" => "}",
        "(" => "(",
        ")" => ")",
        "[" => "[",
        "]" => "]",
        "," => ",",
        "::" => "::",
        ":" => ":",
        ":=" => ":=",
        _ => ".",
      }
    },
    keyword => TERMINALS.iter().find(|&&t| t == keyword).copied().unwrap_or("x"),
  }
}

struct Derivation {
  by_lhs: BTreeMap<&'static str, Vec<&'static [&'static str]>>,
  /// For each nonterminal, the rule that terminates in the fewest steps.
  shortest: BTreeMap<&'static str, &'static [&'static str]>,
}

impl Derivation {
  fn new() -> Self {
    let mut by_lhs: BTreeMap<&str, Vec<&[&str]>> = BTreeMap::new();
    for &(lhs, rhs) in RULES {
      by_lhs.entry(lhs).or_default().push(rhs);
    }
    let mut height: BTreeMap<&str, usize> = BTreeMap::new();
    let mut shortest = BTreeMap::new();
    loop {
      let mut changed = false;
      for (&lhs, alts) in &by_lhs {
        for &rhs in alts {
          let h = rhs.iter().try_fold(0, |acc, s| {
            if by_lhs.contains_key(s) {
              height.get(s).map(|h| acc.max(h + 1))
            } else {
              Some(acc)
            }
          });
          if let Some(h) = h
            && height.get(lhs).is_none_or(|&old| h < old)
          {
            height.insert(lhs, h);
            shortest.insert(lhs, rhs);
            changed = true;
          }
        }
      }
      if !changed {
        break;
      }
    }
    Self { by_lhs, shortest }
  }

  fn expand(&self, sym: &'static str, depth: usize, rng: &mut fastrand::Rng, out: &mut Vec<&'static str>) {
    let Some(alts) = self.by_lhs.get(sym) else {
      out.push(sym);
      return;
    };
    let rhs = if depth == 0 {
      self.shortest[sym]
    } else {
      alts[rng.usize(..alts.len())]
    };
    for s in rhs {
      self.expand(s, depth.saturating_sub(1), rng, out);
    }
  }
}

pub(crate) fn grammar(rng: &mut fastrand::Rng) -> String {
  thread_local! {
    static DERIVATION: Derivation = Derivation::new();
  }
  let mut terminals = Vec::new();
  DERIVATION.with(|d| d.expand("ReplProgram", rng.usize(3..12), rng, &mut terminals));
  for _ in 0..rng.usize(0..3) {
    if terminals.is_empty() {
      break;
    }
    let at = rng.usize(..terminals.len());
    match rng.u8(..4) {
      0 => {
        terminals.remove(at);
      },
      1 => terminals.insert(at, TERMINALS[rng.usize(..TERMINALS.len())]),
      2 => {
        let other = rng.usize(..terminals.len());
        terminals.swap(at, other);
      },
      _ => terminals.insert(at, terminals[at]),
    }
  }
  let mut out = String::new();
  for t in terminals {
    out.push_str(lexeme(t, rng));
    out.push(if rng.u8(..8) == 0 { '\n' } else { ' ' });
  }
  out
}

/// Token names as `%token` spells them.
const TERMINALS: &[&str] = &[
  "let",
  "letstar",
  "lam",
  "module",
  "interface",
  "import",
  "defun",
  "defcap",
  "defconst",
  "defschema",
  "deftable",
  "defpact",
  "bless",
  "implements",
  "true",
  "false",
  "docAnn",
  "modelAnn",
  "eventAnn",
  "managedAnn",
  "step",
  "steprb",
  "'{'",
  "'}'",
  "'('",
  "')'",
  "'['",
  "']'",
  "','",
  "'::'",
  "':'",
  "':='",
  "'.'",
  "IDENT",
  "NUM",
  "STR",
  "TICK",
];

/// The productions of `Parser.y`, in source order.
#[rustfmt::skip]
const RULES: &[(&str, &[&str])] = &[
  ("Program", &["ProgramList"]),
  ("ProgramList", &["ProgramList", "TopLevel"]),
  ("ProgramList", &[]),
  ("ReplProgram", &["ReplProgramList"]),
  ("ReplProgramList", &["ReplProgramList", "ReplTopLevel"]),
  ("ReplProgramList", &[]),
  ("TopLevel", &["Module"]),
  ("TopLevel", &["Interface"]),
  ("TopLevel", &["Expr"]),
  ("TopLevel", &["Use"]),
  ("ReplTopLevel", &["TopLevel"]),
  ("ReplTopLevel", &["'('", "Defun", "')'"]),
  ("ReplTopLevel", &["'('", "DefConst", "')'"]),
  ("Governance", &["StringRaw"]),
  ("Governance", &["IDENT"]),
  ("StringRaw", &["STR"]),
  ("StringRaw", &["TICK"]),
  ("Module", &["'('", "module", "IDENT", "Governance", "MDocOrModel", "ExtOrDefs", "')'"]),
  ("Interface", &["'('", "interface", "IDENT", "MDocOrModel", "ImportOrIfDef", "')'"]),
  ("Ext", &["Use"]),
  ("Ext", &["'('", "implements", "ModQual", "')'"]),
  ("Ext", &["'('", "bless", "StringRaw", "')'"]),
  ("Use", &["'('", "import", "ModQual", "ImportList", "')'"]),
  ("Use", &["'('", "import", "ModQual", "STR", "ImportList", "')'"]),
  ("ExtOrDefs", &["ExtOrDefList"]),
  ("ExtOrDefList", &["ExtOrDefList", "Def"]),
  ("ExtOrDefList", &["ExtOrDefList", "Ext"]),
  ("ExtOrDefList", &["Def"]),
  ("ExtOrDefList", &["Ext"]),
  ("Def", &["'('", "Defun", "')'"]),
  ("Def", &["'('", "DefConst", "')'"]),
  ("Def", &["'('", "Defcap", "')'"]),
  ("Def", &["'('", "Defschema", "')'"]),
  ("Def", &["'('", "Deftable", "')'"]),
  ("Def", &["'('", "DefPact", "')'"]),
  ("ImportOrIfDef", &["ImportOrIfDef", "IfDef"]),
  ("ImportOrIfDef", &["ImportOrIfDef", "Use"]),
  ("ImportOrIfDef", &["IfDef"]),
  ("ImportOrIfDef", &["Use"]),
  ("IfDef", &["'('", "IfDefun", "')'"]),
  ("IfDef", &["'('", "DefConst", "')'"]),
  ("IfDef", &["'('", "IfDefCap", "')'"]),
  ("IfDef", &["'('", "Defschema", "')'"]),
  ("IfDef", &["'('", "IfDefPact", "')'"]),
  ("IfDefun", &["defun", "IDENT", "MTypeAnn", "'('", "MArgs", "')'", "MDocOrModel"]),
  ("IfDefCap", &["defcap", "IDENT", "MTypeAnn", "'('", "MArgs", "')'", "MDocOrModel", "MDCapMeta"]),
  ("IfDefPact", &["defpact", "IDENT", "MTypeAnn", "'('", "MArgs", "')'", "MDocOrModel"]),
  ("ImportList", &["'['", "ImportNames", "']'"]),
  ("ImportList", &[]),
  ("ImportNames", &["ImportNames", "IDENT"]),
  ("ImportNames", &[]),
  ("DefConst", &["defconst", "IDENT", "MTypeAnn", "Expr", "MDoc"]),
  ("Defun", &["defun", "IDENT", "MTypeAnn", "'('", "MArgs", "')'", "MDocOrModel", "Block"]),
  ("Defschema", &["defschema", "IDENT", "MDocOrModel", "SchemaArgList"]),
  ("Deftable", &["deftable", "IDENT", "':'", "'{'", "ParsedName", "'}'", "MDoc"]),
  ("Defcap", &["defcap", "IDENT", "MTypeAnn", "'('", "MArgs", "')'", "MDocOrModel", "MDCapMeta", "Block"]),
  ("DefPact", &["defpact", "IDENT", "MTypeAnn", "'('", "MArgs", "')'", "MDocOrModel", "DefPactSteps"]),
  ("DefPactSteps", &["Steps"]),
  ("Steps", &["Steps", "Step"]),
  ("Steps", &["Step"]),
  ("Step", &["'('", "step", "Expr", "MModel", "')'"]),
  ("Step", &["'('", "step", "Expr", "Expr", "MModel", "')'"]),
  ("Step", &["'('", "steprb", "Expr", "Expr", "MModel", "')'"]),
  ("Step", &["'('", "steprb", "Expr", "Expr", "Expr", "MModel", "')'"]),
  ("MDCapMeta", &["Managed"]),
  ("MDCapMeta", &["Event"]),
  ("MDCapMeta", &[]),
  ("Managed", &["managedAnn"]),
  ("Managed", &["managedAnn", "IDENT", "ParsedName"]),
  ("Event", &["eventAnn"]),
  ("MArgs", &["MArgs", "MArg"]),
  ("MArgs", &[]),
  ("MArg", &["IDENT", "':'", "Type"]),
  ("MArg", &["IDENT"]),
  ("SchemaArgList", &["SchemaArgList", "IDENT", "':'", "Type"]),
  ("SchemaArgList", &["SchemaArgList", "IDENT"]),
  ("SchemaArgList", &[]),
  ("Type", &["'['", "Type", "']'"]),
  ("Type", &["module", "'{'", "ModuleNames", "'}'"]),
  ("Type", &["IDENT", "'{'", "ParsedTyName", "'}'"]),
  ("Type", &["IDENT"]),
  ("ModuleNames", &["ModuleNames", "','", "ModQual"]),
  ("ModuleNames", &["ModQual"]),
  ("DocAnn", &["docAnn", "STR"]),
  ("DocStr", &["STR"]),
  ("MModel", &["ModelAnn"]),
  ("MModel", &[]),
  ("ModelAnn", &["modelAnn", "'['", "PactFVModels", "']'"]),
  ("MDocOrModel", &["DocAnn", "ModelAnn"]),
  ("MDocOrModel", &["ModelAnn", "DocAnn"]),
  ("MDocOrModel", &["DocAnn"]),
  ("MDocOrModel", &["ModelAnn"]),
  ("MDocOrModel", &["DocStr"]),
  ("MDocOrModel", &[]),
  ("MDoc", &["DocAnn"]),
  ("MDoc", &["DocStr"]),
  ("MDoc", &[]),
  ("MTypeAnn", &["':'", "Type"]),
  ("MTypeAnn", &[]),
  ("Block", &["BlockBody"]),
  ("BlockBody", &["BlockBody", "Expr"]),
  ("BlockBody", &["Expr"]),
  ("Expr", &["'('", "SExpr", "')'"]),
  ("Expr", &["Atom"]),
  ("SExpr", &["LamExpr"]),
  ("SExpr", &["LetExpr"]),
  ("SExpr", &["GenAppExpr"]),
  ("List", &["'['", "ListExprs", "']'"]),
  ("ListExprs", &["Expr", "MCommaExpr"]),
  ("ListExprs", &[]),
  ("MCommaExpr", &["','", "ExprCommaSep"]),
  ("MCommaExpr", &["AppList"]),
  ("ExprCommaSep", &["ExprCommaSep", "','", "Expr"]),
  ("ExprCommaSep", &["Expr"]),
  ("LamExpr", &["lam", "'('", "LamArgs", "')'", "Block"]),
  ("LamArgs", &["LamArgs", "IDENT", "':'", "Type"]),
  ("LamArgs", &["LamArgs", "IDENT"]),
  ("LamArgs", &[]),
  ("LetExpr", &["let", "'('", "Binders", "')'", "Block"]),
  ("LetExpr", &["letstar", "'('", "Binders", "')'", "Block"]),
  ("Binders", &["Binders", "'('", "IDENT", "MTypeAnn", "Expr", "')'"]),
  ("Binders", &["'('", "IDENT", "MTypeAnn", "Expr", "')'"]),
  ("GenAppExpr", &["Expr", "AppBindList"]),
  ("AppList", &["AppList", "Expr"]),
  ("AppList", &[]),
  ("AppBindList", &["AppBindList", "Expr"]),
  ("AppBindList", &["AppBindList", "BindingForm"]),
  ("AppBindList", &[]),
  ("BindingForm", &["'{'", "BindPairs", "'}'"]),
  ("BindPair", &["STR", "':='", "MArg"]),
  ("BindPair", &["TICK", "':='", "MArg"]),
  ("BindPairs", &["BindPairs", "','", "BindPair"]),
  ("BindPairs", &["BindPair"]),
  ("Atom", &["Var"]),
  ("Atom", &["Number"]),
  ("Atom", &["String"]),
  ("Atom", &["List"]),
  ("Atom", &["Bool"]),
  ("Atom", &["Object"]),
  ("Atom", &["'('", "')'"]),
  ("Bool", &["true"]),
  ("Bool", &["false"]),
  ("Var", &["IDENT", "'.'", "ModQual"]),
  ("Var", &["IDENT"]),
  ("Var", &["IDENT", "'::'", "IDENT"]),
  ("ParsedName", &["IDENT", "'.'", "ModQual"]),
  ("ParsedName", &["IDENT"]),
  ("ParsedName", &["IDENT", "'::'", "IDENT"]),
  ("ParsedTyName", &["IDENT", "'.'", "ModQual"]),
  ("ParsedTyName", &["IDENT"]),
  ("ModQual", &["IDENT", "'.'", "IDENT"]),
  ("ModQual", &["IDENT"]),
  ("Number", &["NUM", "'.'", "NUM"]),
  ("Number", &["NUM"]),
  ("String", &["STR"]),
  ("String", &["TICK"]),
  ("Object", &["'{'", "ObjectBody", "'}'"]),
  ("ObjectBody", &["FieldPairs"]),
  ("FieldPair", &["STR", "':'", "Expr"]),
  ("FieldPair", &["TICK", "':'", "Expr"]),
  ("FieldPairs", &["FieldPairs", "','", "FieldPair"]),
  ("FieldPairs", &["FieldPair"]),
  ("FieldPairs", &[]),
  ("PactFVModels", &["PropExprList"]),
  ("PropExprList", &["PropExprList", "PropExpr"]),
  ("PropExprList", &[]),
  ("PropExpr", &["PropAtom"]),
  ("PropExpr", &["'('", "PropExprList", "')'"]),
  ("PropExpr", &["'['", "PropExprList", "']'"]),
  ("PropAtom", &["FVVar"]),
  ("PropAtom", &["FVNumber"]),
  ("PropAtom", &["FVString"]),
  ("PropAtom", &["FVKeyword"]),
  ("PropAtom", &["FVDelim"]),
  ("PropAtom", &["FVBool"]),
  ("FVKeyword", &["let"]),
  ("FVKeyword", &["lam"]),
  ("FVDelim", &["'{'"]),
  ("FVDelim", &["'}'"]),
  ("FVDelim", &["':'"]),
  ("FVDelim", &["','"]),
  ("FVBool", &["true"]),
  ("FVBool", &["false"]),
  ("FVNumber", &["NUM", "'.'", "NUM"]),
  ("FVNumber", &["NUM"]),
  ("FVString", &["STR"]),
  ("FVString", &["TICK"]),
  ("FVVar", &["IDENT", "'.'", "ModQual"]),
  ("FVVar", &["IDENT"]),
  ("FVVar", &["IDENT", "'::'", "IDENT"]),
];

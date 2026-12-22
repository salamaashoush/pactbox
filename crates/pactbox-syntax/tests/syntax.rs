//! Expected errors were checked against the reference Pact 5.4.1 binary.
//! Messages are the on-chain wording; positions are zero-based.

use pactbox_syntax::{
  Entry, LexErrorKind, LineCol, LineIndex, StringError, SyntaxErrorKind, SyntaxKind, lex, parse, string_value,
};

fn kinds(src: &str) -> Vec<SyntaxKind> {
  let (tokens, errors) = lex(src);
  assert_eq!(errors, [], "{src:?}");
  tokens.kinds.into_iter().filter(|k| !k.is_trivia()).collect()
}

fn texts(src: &str) -> Vec<&str> {
  let (tokens, _) = lex(src);
  (0..tokens.len())
    .filter(|&i| !tokens.kinds[i].is_trivia())
    .map(|i| tokens.text(src, i))
    .collect()
}

fn at(line: u32, col: u32) -> LineCol {
  LineCol { line, col }
}

/// The consensus error's on-chain message and position.
fn error(src: &str) -> (String, LineCol) {
  let p = parse(src, Entry::Repl);
  let Some(e) = p.consensus_error() else {
    panic!("{src:?} parsed cleanly")
  };
  (
    e.message(src, &p.tokens),
    e.position(src, &p.tokens, &LineIndex::new(src)),
  )
}

fn lex_error(src: &str) -> (LexErrorKind, LineCol) {
  let p = parse(src, Entry::Repl);
  match p.consensus_error().map(|e| e.kind) {
    Some(SyntaxErrorKind::Lex(k)) => (k, p.errors[0].position(src, &p.tokens, &LineIndex::new(src))),
    other => panic!("{src:?}: {other:?}"),
  }
}

#[test]
fn tokens_and_tree_cover_the_input() {
  for src in [
    "(defun f (x:integer) @doc \"d\" (+ x 1)) ; tail\n",
    "\"unterminated",
    "(+ 1 `)",
    "'",
    "(let ((x 1) x)",
  ] {
    let p = parse(src, Entry::Repl);
    let joined: String = (0..p.tokens.len()).map(|i| p.tokens.text(src, i)).collect();
    assert_eq!(joined, src);
    let root = p.tree.token_range(pactbox_syntax::Tree::ROOT);
    assert_eq!((root.start as usize, root.end as usize), (0, p.tokens.len()));
  }
}

#[test]
fn keywords_lose_to_longer_identifiers() {
  use SyntaxKind::{DocAnn, Ident, Let, LetStar, StepKw, StepWithRollbackKw};
  assert_eq!(kinds("let let* letx let*x"), [Let, LetStar, Ident, Ident]);
  assert_eq!(
    kinds("step step-with-rollback step-x"),
    [StepKw, StepWithRollbackKw, Ident]
  );
  assert_eq!(kinds("@doc @docs"), [DocAnn, Ident]);
}

#[test]
fn negative_integers_tie_with_identifiers() {
  use SyntaxKind::{Ident, Number};
  assert_eq!(kinds("-5 -5x -5- - 5a"), [Number, Ident, Ident, Ident, Number, Ident]);
}

#[test]
fn character_classes_use_the_low_byte() {
  assert_eq!(kinds("l\u{165}t"), [SyntaxKind::Let]);
  assert_eq!(texts("a\u{120}b"), ["a", "b"]);
  assert_eq!(kinds("\u{122}abc\""), [SyntaxKind::String]);
  assert_eq!(kinds("; c\u{10A}x"), [SyntaxKind::Ident]);
  assert_eq!(texts("\u{141}x"), ["\u{141}x"]);
}

#[test]
fn a_wide_character_can_stand_for_the_minus_sign() {
  use SyntaxKind::{Ident, Number};
  assert_eq!(kinds("\u{252D}"), [Ident]);
  assert_eq!(kinds("\u{252D}a"), [Ident]);
  assert_eq!(kinds("\u{252D}1"), [Number]);
  assert_eq!(kinds("\u{252D}\u{131}"), [Number]);
}

#[test]
fn lexer_errors() {
  use LexErrorKind::{OutOfInput, String as Str, UnexpectedChar};
  assert_eq!(
    lex_error("(+ 1 `)"),
    (UnexpectedChar { found: '`', last: ' ' }, at(0, 5))
  );
  assert_eq!(
    lex_error("(+ '1)"),
    (UnexpectedChar { found: '1', last: '\'' }, at(0, 3))
  );
  assert_eq!(lex_error("'"), (OutOfInput { last: '\'' }, at(0, 0)));
  assert_eq!(lex_error("\"a\\qb\""), (Str(StringError::InvalidEscape), at(0, 1)));
  assert_eq!(lex_error("(+ 1\n  \"x\ny\")"), (Str(StringError::Newline), at(1, 3)));
  assert_eq!(lex_error("\"a\\\u{2028}\\b\"").0, Str(StringError::InvalidEscape));
  // A lexer error anywhere wins over an earlier parse error.
  assert!(matches!(
    parse("(defun f ()) `", Entry::Repl).consensus_error().map(|e| e.kind),
    Some(SyntaxErrorKind::Lex(_))
  ));
}

#[test]
fn string_values() {
  assert_eq!(string_value("\"a\\nb\\t\\\\\\\"\\'\"").as_deref(), Some("a\nb\t\\\"'"));
  assert_eq!(string_value("\"x\\\n   \\y\"").as_deref(), Some("xy"));
  assert_eq!(string_value("\u{122}ab\"").as_deref(), Some("ab"));
  assert_eq!(string_value("\"a\\q\""), None);
}

#[test]
fn expected_sets_follow_token_declaration_order() {
  assert_eq!(
    error("(defun f ())"),
    (
      "ParseError: Expected: [true, false, '{', '(', '[', IDENT, NUM, STR, TICK]".into(),
      at(0, 11)
    )
  );
  assert_eq!(error("(let (x 1) x)"), ("ParseError: Expected: ['(']".into(), at(0, 6)));
  assert_eq!(
    error("(defun f (x:object{a b}) 1)"),
    ("ParseError: Expected: ['}']".into(), at(0, 21))
  );
  assert_eq!(
    error("(defcap c () @managed a b c)").0,
    "ParseError: Expected: [let, letstar, lam, module, interface, import, defun, defconst, true, false, ...]"
  );
}

#[test]
fn a_string_after_the_parameters_is_a_docstring() {
  assert_eq!(error("(defun f () \"a\")").1, at(0, 15));
}

#[test]
fn trailing_input() {
  assert_eq!(
    error("(+ 1 2) ) 'abc \"s\" x"),
    (
      "ParseError: Too many closing parentheses. Remaining tokens: [''abc, \"s\", ident<x>]".into(),
      at(0, 8)
    )
  );
  assert_eq!(
    error("1 ]").0,
    "ParseError: Unexpected input after expression. Remaining tokens: []]"
  );
}

#[test]
fn checks_that_fail_the_parse() {
  assert_eq!(
    error("(defun f:foo () 1)"),
    ("ParseError: No such type: foo".into(), at(0, 9))
  );
  assert_eq!(
    error("(module m g (use x))"),
    (
      "ParseError: Expected: at least one of [defun, defcap, defschema, deftable, defpact, defconst]".into(),
      at(0, 12)
    )
  );
  let wide = format!("1.{}", "0".repeat(256));
  assert_eq!(
    error(&wide),
    (
      "ParseError: Precision overflow (>=255 decimal places):  256 decimals".into(),
      at(0, 0)
    )
  );
}

#[test]
fn bad_digits_parse() {
  assert_eq!(parse("1.-5", Entry::Expr).errors, []);
  assert_eq!(parse("\u{130}", Entry::Expr).errors, []);
  assert_eq!(error("(\u{130} ").0, "ParseError: Expected: [')']");
}

#[test]
fn errors_at_end_of_input_report_the_origin() {
  assert_eq!(error("(+ 1"), ("ParseError: Expected: [')']".into(), at(0, 0)));
}

#[test]
fn parsing_continues_after_an_error() {
  let p = parse("(defun f (x:foo) 1) (let (x 1) x) (+ 1 2", Entry::Repl);
  assert_eq!(p.errors.len(), 3, "{:?}", p.errors);
}

#[test]
fn tree_shape() {
  let src = "(defun f (x:integer) @doc \"d\" (+ x 1.5))";
  let p = parse(src, Entry::Repl);
  assert_eq!(p.errors, []);
  let expected = "\
SourceFile
  Defun
    LParen \"(\"
    DefunKw \"defun\"
    Ident \"f\"
    ParamList
      LParen \"(\"
      Param
        Ident \"x\"
        TypeAnn
          Colon \":\"
          TypeName
            Ident \"integer\"
      RParen \")\"
    DocAnnotation
      DocAnn \"@doc\"
      String \"\\\"d\\\"\"
    App
      LParen \"(\"
      Var
        Ident \"+\"
      Var
        Ident \"x\"
      Decimal
        Number \"1\"
        Dot \".\"
        Number \"5\"
      RParen \")\"
    RParen \")\"
";
  assert_eq!(p.tree.debug_dump(src, &p.tokens), expected);
}

#[test]
fn deep_nesting_does_not_overflow_the_stack() {
  let depth = 50_000;
  let src = format!("{}1{}", "(+ ".repeat(depth), " 1)".repeat(depth));
  assert_eq!(parse(&src, Entry::Expr).errors, []);
}

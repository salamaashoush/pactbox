use kda_pact_syntax::ast::{self, Expr, Item, ModuleItem, ObjectEntry, Param, SourceFile, SyntaxToken, Type, TypeArg};
use kda_pact_syntax::{Entry, ParseOptions, SyntaxKind, parse, parse_with};

#[test]
fn default_options_reject_all_extended_syntax() {
  let cases = [
    "(module m 'k (defun f:u64 (x:u64) x))",
    "(module m 'k (defun f:(vec 4 u64) (x:(bytes 32)) [x]))",
    "(module m 'k (defcircuit c:bool (a:u64 (witness b:u64)) (= a b)))",
    "(module m 'k (defledger tally:counter))",
    "(module m 'k (definit (owner:string) owner))",
    "(module m 'k (defenum choice yes no))",
    "(module m 'k (defun f (x) { 'x }))",
  ];
  for src in cases {
    let parsed = parse(src, Entry::Program);
    assert!(
      !parsed.errors.is_empty(),
      "standard parse() must reject extended syntax: {src}"
    );
  }

  // `match` in standard Pact is just a regular application, not MatchExpr.
  let parsed = parse("(match x (a 1))", Entry::Expr);
  assert_eq!(parsed.errors, []);
  let root = SourceFile::new("(match x (a 1))", &parsed);
  let Some(Item::Expr(expr)) = root.items().next() else {
    panic!("expected expr");
  };
  assert!(matches!(expr, Expr::App(_)));
}

#[test]
fn token_discriminants_and_error_ordering_preserved() {
  assert_eq!(SyntaxKind::Let as u8, 0);
  assert_eq!(SyntaxKind::Tick as u8, 36);
  assert!(!SyntaxKind::Error.is_token());
  assert!(SyntaxKind::TypeApp > SyntaxKind::Error);
  assert!(SyntaxKind::PunnedField > SyntaxKind::Error);
}

#[test]
fn extended_types_parse_cleanly() {
  let src = r"
    (module ext 'k
      (defschema note
        owner:pubkey
        amount:u64
        salt:(bytes 32)
        tags:(vec 4 u16)
        opt:(maybe u128)
        alt:(either pubkey contract-addr)
        pt:jubjub-point
        f:field)
      (defun id:(bytes 32) (x:bytes32) x))
  ";
  let parsed = parse_with(src, Entry::Program, ParseOptions::extended());
  assert!(parsed.errors.is_empty(), "unexpected errors: {:?}", parsed.errors);

  let sf = SourceFile::new(src, &parsed);
  let Some(Item::Module(m)) = sf.items().next() else {
    panic!("expected module");
  };
  let items: Vec<_> = m.items().collect();
  assert_eq!(items.len(), 2);
  let ModuleItem::Defschema(schema) = items[0] else {
    panic!("expected defschema");
  };
  let fields: Vec<_> = schema.fields().collect();
  assert_eq!(fields.len(), 8);

  // Check TypeApp args for `(vec 4 u16)`.
  let Some(Type::App(vec_app)) = fields[3].ty() else {
    panic!("expected TypeApp for vec");
  };
  assert_eq!(vec_app.head().map(SyntaxToken::text), Some("vec"));
  let args: Vec<_> = vec_app.args().collect();
  assert_eq!(args.len(), 2);
  assert!(matches!(args[0], TypeArg::Int(_)));
  assert!(matches!(args[1], TypeArg::Type(Type::Named(t)) if t.text() == "u16"));
}

#[test]
fn extended_module_forms_and_sugars_parse_cleanly() {
  let src = r"
    (module vote 'k
      (defenum vote-choice yes no abstain)
      (defledger tally:counter)
      (defledger spent:nullifier)
      (defledger balances:(map pubkey u128))
      (defledger notes:(private-tree 20 object{note}))
      (defledger phase:vote-choice)
      (definit (owner:pubkey)
        (ledger.set phase vote-choice.yes))
      (defcircuit cast:u64 (c:vote-choice (witness secret:bytes32 amt:u64))
        (let ((obj { 'secret, 'amt: amt }))
          (match c
            (vote-choice.yes amt)
            (vote-choice.no 0)
            (_ 1)))))
  ";
  let parsed = parse_with(src, Entry::Program, ParseOptions::extended());
  assert!(parsed.errors.is_empty(), "unexpected errors: {:?}", parsed.errors);

  let sf = SourceFile::new(src, &parsed);
  let Some(Item::Module(m)) = sf.items().next() else {
    panic!("expected module");
  };
  let items: Vec<_> = m.items().collect();
  assert_eq!(items.len(), 8);

  let ModuleItem::Defenum(e) = items[0] else {
    panic!("expected defenum");
  };
  assert_eq!(e.name().map(SyntaxToken::text), Some("vote-choice"));
  let variants: Vec<_> = e.variants().map(SyntaxToken::text).collect();
  assert_eq!(variants, vec!["yes", "no", "abstain"]);

  let ModuleItem::Defledger(l) = items[4] else {
    panic!("expected defledger");
  };
  assert_eq!(l.name().map(SyntaxToken::text), Some("notes"));
  assert!(matches!(l.ty(), Some(Type::App(_))));

  let ModuleItem::Definit(init) = items[6] else {
    panic!("expected definit");
  };
  assert_eq!(init.params().count(), 1);
  assert_eq!(init.body().count(), 1);

  let ModuleItem::Defcircuit(c) = items[7] else {
    panic!("expected defcircuit");
  };
  assert_eq!(c.name().map(SyntaxToken::text), Some("cast"));
  let pub_params: Vec<_> = c
    .public_params()
    .filter_map(Param::name)
    .map(SyntaxToken::text)
    .collect();
  let wit_params: Vec<_> = c
    .witness_params()
    .filter_map(Param::name)
    .map(SyntaxToken::text)
    .collect();
  assert_eq!(pub_params, vec!["c"]);
  assert_eq!(wit_params, vec!["secret", "amt"]);

  let Some(Expr::Let(let_expr)) = c.body().next() else {
    panic!("expected let");
  };
  let Some(binder) = let_expr.binders().next() else {
    panic!("expected binder");
  };
  let Some(Expr::Object(obj)) = binder.value() else {
    panic!("expected object");
  };
  let entries: Vec<_> = obj.entries().collect();
  assert_eq!(entries.len(), 2);
  assert!(matches!(entries[0], ObjectEntry::Punned(_)));
  assert!(matches!(entries[1], ObjectEntry::Field(_)));

  let Some(Expr::Match(match_expr)) = let_expr.body().next() else {
    panic!("expected match");
  };
  assert_eq!(match_expr.arms().count(), 3);
}

#[test]
fn punned_object_in_app_vs_binding() {
  let src = "(foo { 'a, 'b })";
  let parsed = parse_with(src, Entry::Expr, ParseOptions::extended());
  assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
  let sf = SourceFile::new(src, &parsed);
  let Some(Item::Expr(Expr::App(app))) = sf.items().next() else {
    panic!("expected app");
  };
  assert!(matches!(app.args().next(), Some(Expr::Object(_))));

  let bind_src = "(with-read t k { 'a := x, 'b := y } (+ x y))";
  let parsed_bind = parse_with(bind_src, Entry::Expr, ParseOptions::extended());
  assert!(parsed_bind.errors.is_empty(), "{:?}", parsed_bind.errors);
  let sf_bind = SourceFile::new(bind_src, &parsed_bind);
  let Some(Item::Expr(Expr::App(app_bind))) = sf_bind.items().next() else {
    panic!("expected app");
  };
  let args: Vec<ast::Expr<'_>> = app_bind.args().collect();
  assert!(matches!(args[2], Expr::Binding(_)));
}

#[test]
fn extended_form_names_the_first_construct_and_none_for_pact_5() {
  let cases = [
    ("(module m 'k (defun f:u64 (x:u64) x))", Some("u64")),
    (
      "(module m 'k (defcircuit c:bool (a:integer (witness b:integer)) (= a b)))",
      Some("defcircuit"),
    ),
    ("(module m 'k (defledger tally:counter))", Some("defledger")),
    ("(module m 'k (defun f (x) (match x (_ 1))))", Some("match")),
    ("(module m 'k (defun f (x) (when x 1)))", Some("when")),
    ("(module m 'k (defun f (x) (ledger.read x)))", Some("ledger")),
    ("(module m 'k (defun f () none))", Some("none")),
    ("(module m 'k (defun when (x) x) (defun f (x) (when x)))", None),
    ("(module m 'k (defun f:integer (x:integer) (+ x 1)))", None),
  ];
  for (src, expected) in cases {
    let parsed = parse_with(src, Entry::Program, ParseOptions::extended());
    assert_eq!(parsed.extended_form(src), expected, "{src}");
  }
}

#[test]
fn references_module_reads_tokens_not_comments_or_strings() {
  let cases = [
    ("(zk.witness \"s\")", true),
    ("(use zk)", true),
    ("( use ;; why\n zk [witness])", true),
    ("; zk.witness\n(+ 1 2)", false),
    ("\"zk.witness\"", false),
    ("(free.zk.witness 1)", false),
    ("(zkx.witness 1)", false),
    ("(use zkx)", false),
  ];
  for (src, expected) in cases {
    let (tokens, _) = kda_pact_syntax::lex(src);
    assert_eq!(tokens.references_module(src, "zk"), expected, "{src}");
  }
}

#[test]
fn quote_string_is_the_inverse_of_string_value() {
  for value in ["", "plain", "a \"quoted\" \\ path", "two\nlines\tand tab", "caf\u{e9}"] {
    let Some(literal) = kda_pact_syntax::quote_string(value) else {
      panic!("{value:?} has a literal");
    };
    assert_eq!(
      kda_pact_syntax::string_value(&literal).as_deref(),
      Some(value),
      "{literal}"
    );
    assert!(parse(&literal, Entry::Repl).errors.is_empty(), "{literal}");
  }
  assert_eq!(kda_pact_syntax::quote_string("a\rb"), None);
}

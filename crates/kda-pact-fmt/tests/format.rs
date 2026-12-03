use std::path::Path;

use kda_pact_fmt::{FormatError, FormatOptions, format};
use kda_pact_syntax::{Entry, ParseOptions, SyntaxKind, lex};

fn fmt_with(src: &str, width: usize, entry: Entry) -> String {
  let options = FormatOptions {
    width,
    entry,
    ..FormatOptions::default()
  };
  let out = format(src, &options).unwrap_or_else(|e| panic!("{e}\n{src}"));
  assert_eq!(significant(src), significant(&out), "tokens changed:\n{out}");
  assert_eq!(comments(src), comments(&out), "comments changed:\n{out}");
  assert_eq!(format(&out, &options).as_deref(), Ok(out.as_str()), "not idempotent");
  out
}

fn fmt(src: &str) -> String {
  fmt_with(src, 100, Entry::Program)
}

fn significant(src: &str) -> Vec<(SyntaxKind, &str)> {
  let (tokens, _) = lex(src);
  (0..tokens.len())
    .filter(|&i| !tokens.kinds[i].is_trivia())
    .map(|i| (tokens.kinds[i], tokens.text(src, i)))
    .collect()
}

fn comments(src: &str) -> Vec<&str> {
  let (tokens, _) = lex(src);
  (0..tokens.len())
    .filter(|&i| tokens.kinds[i] == SyntaxKind::Comment)
    .map(|i| tokens.text(src, i).trim_end())
    .collect()
}

#[test]
fn definitions_put_annotations_and_body_on_their_own_lines() {
  let src = r#"(module coin GOVERNANCE @doc "the coin" (defcap TRANSFER:bool (sender:string amount:decimal) @managed amount TRANSFER-mgr (enforce (> amount 0.0) "positive")) (defun gas-only () "Predicate." (require-capability (GAS))) (defconst MIN 12 "docs") (defschema s balance:decimal guard:guard) (deftable t:{s}))"#;
  assert_eq!(
    fmt(src),
    r#"(module coin GOVERNANCE
  @doc "the coin"
  (defcap TRANSFER:bool (sender:string amount:decimal)
    @managed amount TRANSFER-mgr
    (enforce (> amount 0.0) "positive"))
  (defun gas-only ()
    "Predicate."
    (require-capability (GAS)))
  (defconst MIN 12
    "docs")
  (defschema s
    balance:decimal
    guard:guard)
  (deftable t:{s}))
"#
  );
}

#[test]
fn applications_fit_on_a_line_or_break_with_body_indentation() {
  let src =
    "(foo (bar 1 2) (baz 3))\n(transfer-create-with-a-long-name sender-account receiver-account receiver-guard amount)";
  assert_eq!(
    fmt_with(src, 60, Entry::Program),
    "(foo (bar 1 2) (baz 3))
(transfer-create-with-a-long-name
  sender-account
  receiver-account
  receiver-guard
  amount)
"
  );
}

#[test]
fn known_forms_keep_their_leading_arguments_on_the_head_line() {
  let src = r#"(defun f () (enforce (>= balance amount) (format "Insufficient funds: {}" [balance])) (with-read accounts id { 'balance := b, 'guard := g } (enforce-guard g) (update accounts id { 'balance: (- b amount) })) (if (= a b) (do-something-long a) (do-something-else b)))"#;
  assert_eq!(
    fmt_with(src, 50, Entry::Repl),
    r#"(defun f ()
  (enforce (>= balance amount)
    (format "Insufficient funds: {}" [balance]))
  (with-read accounts id
    { 'balance := b, 'guard := g }
    (enforce-guard g)
    (update accounts id
      { 'balance: (- b amount) }))
  (if (= a b)
    (do-something-long a)
    (do-something-else b)))
"#
  );
}

#[test]
fn statement_bodies_always_break() {
  assert_eq!(
    fmt("(with-capability (C) (a) (b))\n(with-capability (C) (a))\n(let ((x 1)) (a) (b))\n(let ((x 1)) x)"),
    "(with-capability (C)
  (a)
  (b))
(with-capability (C) (a))
(let ((x 1))
  (a)
  (b))
(let ((x 1)) x)
"
  );
}

#[test]
fn binders_and_parameters_align() {
  let src = "(defun transfer:string (sender:string receiver:string amount:decimal) (let* ((fee (read-decimal \"fee\")) (refund (- total fee))) refund))";
  assert_eq!(
    fmt_with(src, 40, Entry::Repl),
    r#"(defun transfer:string (sender:string
                        receiver:string
                        amount:decimal)
  (let* ((fee (read-decimal "fee"))
         (refund (- total fee)))
    refund))
"#
  );
}

#[test]
fn lists_and_objects() {
  let src = r#"[1, 2,3] [ ] { 'a : 1 ,"b":2} [(a) (b)] [100000 200000 300000 400000 500000 600000] {'key-one: value-one, 'key-two: value-two}"#;
  assert_eq!(
    fmt_with(src, 30, Entry::Program),
    r#"[1, 2, 3]
[]
{ 'a: 1, "b": 2 }
[(a) (b)]
[100000 200000 300000 400000
 500000 600000]
{ 'key-one: value-one,
  'key-two: value-two }
"#
  );
}

#[test]
fn steps_and_models() {
  let src = "(module m g (defpact p () @model [(property (> 1 0)) (property (valid a))] (step 'alice (foo)) (step-with-rollback (a) (b))))";
  assert_eq!(
    fmt_with(src, 40, Entry::Program),
    "(module m g
  (defpact p ()
    @model [(property (> 1 0))
            (property (valid a))]
    (step 'alice
      (foo))
    (step-with-rollback
      (a)
      (b))))
"
  );
}

#[test]
fn comments_stay_where_they_were() {
  let src = "; header\n\n\n(module m g ; governance\n  ; before the definition\n  (defun f (a ; first\n b)\n    (+ a b) ; sum\n    ; at the end\n  )\n)\n; trailer\n";
  assert_eq!(
    fmt(src),
    "; header

(module m g ; governance
  ; before the definition
  (defun f (a ; first
            b)
    (+ a b) ; sum
    ; at the end
  ))
; trailer
"
  );
}

#[test]
fn comments_after_an_opening_bracket_keep_the_alignment() {
  assert_eq!(fmt("{ ; obj\n 'k ; key\n : 1 }"), "{ ; obj\n  'k ; key\n  : 1 }\n");
}

#[test]
fn blank_lines_collapse_to_one_and_go_after_heads() {
  let src = "(module m g\n\n\n  (defun f ()\n\n    (a)\n\n\n\n    (b))\n\n\n\n  (defun g () 1))\n\n\n\n(c)";
  assert_eq!(
    fmt(src),
    "(module m g
  (defun f ()
    (a)

    (b))

  (defun g ()
    1))

(c)
"
  );
}

#[test]
fn literals_keep_their_written_form() {
  let src = "(f \"tab\\t \\\"q\\\" \\\\ ünï\" 1.000 -12 'sym true)\n(g \"one\\\n    \\two\")";
  assert_eq!(fmt(src), format!("{src}\n"));
  assert_eq!(fmt("(+ 1 . 5 1. 0)"), "(+ 1.5 1.0)\n");
}

#[test]
fn keyword_spellings_are_preserved() {
  let src = "(l\u{165}t ((x 1)) x)";
  assert_eq!(fmt(src), format!("{src}\n"));
}

#[test]
fn whitespace_is_normalised() {
  assert_eq!(fmt("(a   b)\t \r\n\r\n(c)   \r\n"), "(a b)\n\n(c)\n");
  assert_eq!(fmt(""), "");
  assert_eq!(fmt("  \n\n"), "");
  assert_eq!(fmt(";; only a comment   \n"), ";; only a comment\n");
}

#[test]
fn broken_source_is_rejected() {
  let options = FormatOptions::default();
  let e: FormatError = format("(module m g (defun f () 1)", &options)
    .err()
    .unwrap_or_else(|| panic!("formatted"));
  assert_eq!(e.count, 1);
  assert!(e.to_string().contains("Expected"), "{e}");
  assert!(format("(defun f () 1)", &options).is_err());
  assert!(
    format(
      "(defun f () 1)",
      &FormatOptions {
        entry: Entry::Repl,
        ..options
      }
    )
    .is_ok()
  );
}

#[test]
fn repository_pact_files_round_trip() {
  let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
  let mut files = Vec::new();
  collect(&root, &mut files);
  assert_ne!(files.len(), 0);
  for path in files {
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let entry = if path.extension().is_some_and(|e| e == "repl") {
      Entry::Repl
    } else {
      Entry::Program
    };
    if format(
      &src,
      &FormatOptions {
        width: 100,
        entry,
        ..FormatOptions::default()
      },
    )
    .is_ok()
    {
      for width in [40, 100] {
        fmt_with(&src, width, entry);
      }
    }
  }
}

fn collect(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
  let Ok(entries) = std::fs::read_dir(dir) else { return };
  for entry in entries.flatten() {
    let path = entry.path();
    if path.file_name().is_some_and(|n| n == "target") {
      continue;
    }
    if path.is_dir() {
      collect(&path, out);
    } else if path.extension().is_some_and(|e| e == "pact" || e == "repl") {
      out.push(path);
    }
  }
}

#[test]
fn extended_syntax_formats_cleanly_and_idempotently() {
  let src = r"(module vote 'k (defenum choice yes no abstain) (defledger tally:counter) (defledger balances:(map pubkey u128)) (definit (owner:pubkey) (ledger.put balances owner 1)) (defcircuit cast:u64 (c:choice (witness amt:u64 salt:(bytes 32))) (when (> amt 0) (ledger.inc tally 1) (let ((rec { 'amt, 'salt })) (match c (choice.yes amt) (choice.no 0) (_ (-> amt (+ 1) (* 2))))))))";
  let opts = FormatOptions {
    width: 100,
    entry: Entry::Program,
    parse_options: ParseOptions::extended(),
  };
  let out = format(src, &opts).unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(significant(src), significant(&out), "tokens changed:\n{out}");
  assert_eq!(format(&out, &opts).as_deref(), Ok(out.as_str()), "not idempotent");
  assert_eq!(
    out,
    "(module vote 'k\n  (defenum choice yes no abstain)\n  (defledger tally:counter)\n  (defledger balances:(map pubkey u128))\n  (definit (owner:pubkey)\n    (ledger.put balances owner 1))\n  (defcircuit cast:u64 (c:choice (witness amt:u64 salt:(bytes 32)))\n    (when (> amt 0)\n      (ledger.inc tally 1)\n      (let ((rec { 'amt, 'salt }))\n        (match c\n          (choice.yes amt)\n          (choice.no 0)\n          (_\n            (-> amt\n              (+ 1)\n              (* 2))))))))\n"
  );
}

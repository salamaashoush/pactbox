//! The shape lowering gives each form, printed as an s-expression: locals
//! as `name#index`, members as `module.name`, module references as `<m>`.
//! The module hash tests pin the same shapes against the reference.

use std::sync::Arc;

use kda_pact_ir::{Body, Def, Expr, ExprId, Form, HostNativeId, LineCol, Literal, LowerError, NameKind, TopLevel};
use kda_pact_value::{NamespaceName, Text, Type};

use crate::env::{TestEnv, run};

fn ty(t: &Type) -> String {
  match t {
    Type::Prim(p) => format!("{p:?}").to_lowercase(),
    Type::List(t) => format!("[{}]", ty(t)),
    Type::Object(s) => format!("object{{{}}}", s.name),
    other => format!("{other:?}"),
  }
}

fn show(body: &Body, id: ExprId) -> String {
  let s = |x: &ExprId| show(body, *x);
  let all = |xs: &[ExprId]| xs.iter().map(s).collect::<Vec<_>>().join(" ");
  match body.expr(id) {
    Expr::Var(n) => match &n.kind {
      NameKind::Bound(i) => format!("{}#{i}", n.text),
      NameKind::TopLevel(m, _) => format!("{m}.{}", n.text),
      NameKind::ModRef(m, _) => format!("<{m}>"),
      NameKind::Dynamic { member, index } => format!("{}::{member}#{index}", n.text),
    },
    Expr::Lam { args, body: inner } => {
      let args: Vec<String> = args
        .iter()
        .map(|a| match &a.ty {
          Some(t) => format!("{}:{}", a.name, ty(t)),
          None => a.name.to_string(),
        })
        .collect();
      format!("(lambda ({}) {})", args.join(" "), s(inner))
    },
    Expr::Let {
      arg,
      value,
      body: inner,
    } => format!("(let ({} {}) {})", arg.name, s(value), s(inner)),
    Expr::App { func, args } if args.is_empty() => format!("({})", s(func)),
    Expr::App { func, args } => format!("({} {})", s(func), all(args)),
    Expr::Sequence(first, rest) => format!("(seq {} {})", s(first), s(rest)),
    Expr::Nullary(x) => format!("(suspend {})", s(x)),
    Expr::Form(f) => match f {
      Form::And(x, y) => format!("(and {} {})", s(x), s(y)),
      Form::Or(x, y) => format!("(or {} {})", s(x), s(y)),
      Form::If(cond, then, other) => format!("(if {} {} {})", s(cond), s(then), s(other)),
      Form::EnforceOne(x, y) => format!("(enforce-one {} {})", s(x), s(y)),
      Form::Enforce(x, y) => format!("(enforce {} {})", s(x), s(y)),
      Form::WithCapability(x, y) => format!("(with-capability {} {})", s(x), s(y)),
      Form::Try(x, y) => format!("(try {} {})", s(x), s(y)),
      Form::CreateUserGuard(x) => format!("(create-user-guard {})", s(x)),
      Form::Error(x) => format!("(error {})", s(x)),
      Form::Pure(x) => format!("(pure {})", s(x)),
    },
    Expr::Builtin(n) => n.name().to_owned(),
    Expr::HostNative(HostNativeId(i)) => format!("host{i}"),
    Expr::Const(l) => match l {
      Literal::String(t) => format!("{t:?}"),
      Literal::Integer(i) => i.to_string(),
      Literal::Decimal(d) => d.to_string(),
      Literal::Unit => "()".to_owned(),
      Literal::Bool(v) => v.to_string(),
    },
    Expr::List(xs) => format!("[{}]", all(xs)),
    Expr::Object(fs) => {
      let fs: Vec<String> = fs.iter().map(|(k, x)| format!("{:?}: {}", &*k.0, s(x))).collect();
      format!("{{{}}}", fs.join(", "))
    },
    Expr::Value(v) => v.to_string(),
  }
}

fn body(b: &Body) -> String {
  show(b, b.root())
}

/// The last form of `src`, which must be a term.
fn term_in(env: &mut TestEnv, src: &str) -> Result<String, LowerError> {
  let out = run(env, src)?;
  match out.last() {
    Some(TopLevel::Term(b)) => Ok(body(b)),
    other => panic!("not a term: {other:?}"),
  }
}

fn term(src: &str) -> String {
  term_in(&mut TestEnv::default(), src).unwrap_or_else(|e| panic!("{src}: {}", e.message()))
}

fn defs(src: &str) -> Vec<(String, String)> {
  let out = run(&mut TestEnv::default(), src).unwrap_or_else(|e| panic!("{}", e.message()));
  let Some(TopLevel::Module(m)) = out.last() else {
    panic!("not a module")
  };
  m.defs
    .iter()
    .map(|d| {
      let shape = match d {
        Def::Defun(f) => body(&f.body),
        Def::Cap(c) => body(&c.body),
        Def::Pact(p) => p
          .steps
          .iter()
          .map(|s| match s {
            kda_pact_ir::Step::Plain(b) => body(b),
            kda_pact_ir::Step::WithRollback(b, r) => format!("{} / {}", body(b), body(r)),
            kda_pact_ir::Step::LegacyEntity { entity, body: b } => format!("@{} {}", body(entity), body(b)),
            kda_pact_ir::Step::LegacyEntityWithRollback {
              entity,
              body: b,
              rollback,
            } => format!("@{} {} / {}", body(entity), body(b), body(rollback)),
          })
          .collect::<Vec<_>>()
          .join(" ; "),
        Def::Const(_) | Def::Schema(_) | Def::Table(_) => String::new(),
      };
      (d.name().to_owned(), shape)
    })
    .collect()
}

#[test]
fn special_forms() {
  assert_eq!(term("(if true 1 2)"), "(if true 1 2)");
  assert_eq!(term("(do 1 2 3)"), "(seq 1 (seq 2 3))");
  assert_eq!(term("(and true false)"), "(and true false)");
  assert_eq!(
    term("(or true false true)"),
    "((lambda (#condArg1:bool #condArg2:bool) (or #condArg1#1 #condArg2#0)) true false true)"
  );
  assert_eq!(
    term("(enforce true)"),
    "((lambda (#condArg1:bool #condArg2:bool) (enforce #condArg1#1 #condArg2#0)) true)"
  );
  assert_eq!(term("(enforce-one \"m\" [true])"), "(enforce-one \"m\" [true])");
  assert_eq!(term("(try 1 2)"), "(try 1 2)");
  assert_eq!(term("(suspend 1)"), "(suspend 1)");
  assert_eq!(term("(error \"e\")"), "(error \"e\")");
  assert_eq!(term("(pure 1)"), "(pure 1)");
  assert_eq!(
    term("(cond ((= 1 2) \"a\") ((= 1 1) \"b\") \"c\")"),
    "(cond (suspend (if (= 1 2) \"a\" (if (= 1 1) \"b\" \"c\"))))"
  );
}

#[test]
fn natives_pick_overloads_by_arity() {
  assert_eq!(term("(- 1)"), "(negate 1)");
  assert_eq!(term("(- 2 1)"), "(- 2 1)");
  assert_eq!(term("(round 1.5 2)"), "(round-prec 1.5 2)");
  assert_eq!(term("(enumerate 0 10 2)"), "(enumerate-step 0 10 2)");
  assert_eq!(term("(str-to-int 16 \"ff\")"), "(str-to-int-base 16 \"ff\")");
  assert_eq!(term("(read-msg)"), "(read-msg-default)");
  assert_eq!(term("(hash-poseidon 1 2)"), "(hash-poseidon [1 2])");
  assert_eq!(term("(yield {} \"1\")"), "(yield-to-chain {} \"1\")");
  assert_eq!(
    term("[(constantly 1) CHARSET_ASCII CHARSET_LATIN1]"),
    "[((lambda (#constantlyA1 #constantlyA2) #constantlyA1#1) 1) 0 1]"
  );
}

#[test]
fn map_eta_expands_any_application() {
  assert_eq!(term("(map (+ 1) [1])"), "(map (lambda (:ijHO1) (+ 1 :ijHO1#0)) [1])");
  assert_eq!(
    term("(map (identity) [1])"),
    "(map (lambda (:ijHO1) (identity :ijHO1#0)) [1])"
  );
  assert_eq!(term("(fold (+) 0 [1])"), "(fold (+) 0 [1])");
}

#[test]
fn binders_and_de_bruijn_indices() {
  assert_eq!(term("(lambda (x y) [x y])"), "(lambda (x y) [x#1 y#0])");
  assert_eq!(term("(lambda (x x) x)"), "(lambda (x x) x#0)");
  assert_eq!(term("(lambda () 1)"), "(suspend 1)");
  assert_eq!(term("(let ((a 1) (b a)) [a b])"), "(let (a 1) (let (b a#0) [a#1 b#0]))");
  assert_eq!(term("(let* ((a 1)) a)"), "(let (a 1) a#0)");
  // Natives win over every local.
  assert_eq!(term("(lambda (length) (length [1]))"), "(lambda (length) (length [1]))");
}

#[test]
fn binding_pairs_bind_in_reverse_order() {
  assert_eq!(
    term("(bind {\"a\": 1, \"b\": 2} {'a := x, 'b := y} [x y])"),
    "(bind {\"a\": 1, \"b\": 2} (lambda (#bindObject) (let (y (at \"b\" #bindObject#0)) (let (x (at \"a\" #bindObject#1)) [x#0 y#1]))))"
  );
  assert_eq!(
    term("(bind {\"a\": 1} {'a := x, 'a := x} x)"),
    "(bind {\"a\": 1} (lambda (#bindObject) (let (x (at \"a\" #bindObject#0)) (let (x (at \"a\" #bindObject#1)) x#0))))"
  );
}

#[test]
fn dynamic_calls_and_module_references() {
  assert_eq!(term("(lambda (m) (m::f 1))"), "(lambda (m) (m::f#0 1))");
  let src = "(module m GOV (defcap GOV () true) (defun f () 1))\n[m (m.f) m.GOV]";
  assert_eq!(term(src), "[<m> (m.f) m.GOV]");
}

#[test]
fn defcap_and_defpact_parameters_bind_without_a_lambda() {
  let shapes = defs(
    "(module m GOV (defcap GOV () true)
       (defcap C (a b) [a b])
       (defpact p (a) (step a) (step-with-rollback (+ a 1) a) (step 1))
       (defun f (a) (with-capability (C a a) a)))",
  );
  assert!(shapes.contains(&("C".to_owned(), "[a#1 b#0]".to_owned())));
  assert!(shapes.contains(&("p".to_owned(), "a#0 ; (+ a#0 1) / a#0 ; 1".to_owned())));
  assert!(shapes.contains(&(
    "f".to_owned(),
    "(lambda (a) (with-capability (m.C a#0 a#0) a#0))".to_owned()
  )));
}

#[test]
fn definitions_come_in_dependency_order() {
  let names: Vec<String> = defs(
    "(module m GOV (defcap GOV () true)
       (defun c () 1) (defun a () (c)) (defun b () (a)) (defun d () 4))",
  )
  .into_iter()
  .map(|(n, _)| n)
  .collect();
  assert_eq!(names, ["d", "c", "a", "b", "GOV"]);
}

#[test]
fn repl_definitions_see_themselves() {
  let mut env = TestEnv::default();
  let out = run(&mut env, "(defun f (x) (f x))\n(f 1)").unwrap_or_else(|e| panic!("{}", e.message()));
  let [TopLevel::ReplDefun(f), TopLevel::Term(t)] = out.as_slice() else {
    panic!("{out:?}")
  };
  assert_eq!(body(&f.body), "(lambda (x) (#repl.f x#0))");
  assert_eq!(body(t), "(#repl.f 1)");
}

#[test]
fn host_natives_follow_core_natives() {
  let mut env = TestEnv {
    host: Some(Arc::new(|n: &str| (n == "expect").then_some(HostNativeId(7)))),
    ..TestEnv::default()
  };
  assert_eq!(
    term_in(&mut env, "(expect \"d\" 1 (length [1]))").map_err(|e| e.message()),
    Ok("(host7 \"d\" 1 (length [1]))".to_owned())
  );
  // A core native still wins over a host native of the same name.
  let mut env = TestEnv {
    host: Some(Arc::new(|_: &str| Some(HostNativeId(1)))),
    ..TestEnv::default()
  };
  assert_eq!(
    term_in(&mut env, "(length [])").map_err(|e| e.message()),
    Ok("(length [])".to_owned())
  );
}

#[test]
fn host_natives_take_their_overload_and_suspend_arguments() {
  let cases = [
    (
      "(expect \"d\" 1 (length [1]))",
      "(host0 \"d\" (suspend 1) (suspend (length [1])))",
    ),
    ("(expect \"d\" 1 (lambda () 2))", "(host0 \"d\" 1 (suspend 2))"),
    ("(expect \"d\" 1 (suspend 2))", "(host0 \"d\" 1 (suspend 2))"),
    (
      "(expect \"d\" (lambda () 1) 2)",
      "(host0 \"d\" (suspend (suspend 1)) (suspend 2))",
    ),
    ("(expect-failure \"d\" (+ 1 2))", "(host1 \"d\" (suspend (+ 1 2)))"),
    ("(expect-failure \"d\" (lambda () 1))", "(host1 \"d\" (suspend 1))"),
    (
      "(expect-failure \"d\" \"m\" (+ 1 2))",
      "(host2 \"d\" \"m\" (suspend (+ 1 2)))",
    ),
    ("(expect-failure \"d\" (lambda () 1) 2)", "(host1 \"d\" (suspend 1) 2)"),
    ("(continue-pact 1)", "(host28 1)"),
    ("(continue-pact 1 true)", "(host29 1 true)"),
    ("(continue-pact 1 true \"c\")", "(host30 1 true \"c\")"),
    ("(continue-pact 1 true \"c\" {})", "(host31 1 true \"c\" {})"),
    ("(begin-tx)", "(host12)"),
    ("(begin-tx \"n\")", "(host13 \"n\")"),
    ("(env-gas 1)", "(host21 1)"),
    ("(map print [1])", "(map host4 [1])"),
  ];
  for (src, expected) in cases {
    assert_eq!(
      term_in(&mut TestEnv::repl(), src).map_err(|e| e.message()),
      Ok(expected.to_owned()),
      "{src}"
    );
  }
}

#[test]
fn host_natives_take_the_application_span() {
  let src = "(+ 1\n  (expect \"d\" 1 (length [1])))";
  let out = run(&mut TestEnv::repl(), src).unwrap_or_else(|e| panic!("{}", e.message()));
  let Some(TopLevel::Term(b)) = out.last() else {
    panic!("{out:?}")
  };
  let Expr::App { args, .. } = b.expr(b.root()) else {
    panic!("not an application")
  };
  let app = args[1];
  let Expr::App { func, args } = b.expr(app) else {
    panic!("not an application")
  };
  assert_eq!(b.span(*func), b.span(app));
  assert_eq!(b.span(app).start, LineCol { line: 1, col: 2 });
  let Expr::Nullary(inner) = b.expr(args[2]) else {
    panic!("not suspended")
  };
  assert_eq!(b.span(args[2]), b.span(*inner));
  assert_eq!(b.span(*inner).start, LineCol { line: 1, col: 16 });
}

#[test]
fn flags_change_natives_and_forms() {
  let mut env = TestEnv::default();
  env.flags.disable_pact51 = true;
  assert_eq!(
    term_in(&mut env, "(hash-poseidon 1)").map_err(|e| e.message()),
    Err("Cannot find module:  hash-poseidon".to_owned())
  );
  let mut env = TestEnv::default();
  env.flags.disable_pact53 = true;
  assert_eq!(
    term_in(&mut env, "(error \"e\")").map_err(|e| e.message()),
    Err("Cannot find module:  error".to_owned())
  );
}

#[test]
fn namespaced_module_names_and_qualified_references() {
  let mut env = TestEnv {
    namespace: Some(NamespaceName(Text::from("ns"))),
    ..TestEnv::default()
  };
  let src = "(module m GOV (defcap GOV () true) (defun f () 1) (defun g () [(ns.m.f) (m.f) m]))";
  let out = run(&mut env, src).unwrap_or_else(|e| panic!("{}", e.message()));
  let Some(TopLevel::Module(m)) = out.last() else {
    panic!()
  };
  assert_eq!(m.name.to_string(), "ns.m");
  let Some(Def::Defun(g)) = m.defs.iter().find(|d| d.name() == "g") else {
    panic!()
  };
  assert_eq!(body(&g.body), "(suspend [(ns.m.f) (ns.m.f) <ns.m>])");
}

#[test]
fn deps_name_other_modules_used() {
  let mut env = TestEnv::default();
  run(&mut env, "(module a GOV (defcap GOV () true) (defun f () 1))").unwrap_or_else(|e| panic!("{}", e.message()));
  let src = "(module b GOV (defcap GOV () true) (defun g () (a.f)))";
  let parse = kda_pact_syntax::parse(src, kda_pact_syntax::Entry::Repl);
  let lines = kda_pact_syntax::LineIndex::new(src);
  let item = kda_pact_syntax::ast::SourceFile::new(src, &parse).items().next();
  let source = kda_pact_ir::SourceText {
    name: &kda_pact_ir::SourceName::default(),
    text: src,
    lines: &lines,
  };
  let lowered = kda_pact_ir::lower(item.expect("item"), source, &mut env).unwrap_or_else(|e| panic!("{}", e.message()));
  let deps: Vec<String> = lowered.deps.iter().map(ToString::to_string).collect();
  assert_eq!(deps, ["a"]);
}

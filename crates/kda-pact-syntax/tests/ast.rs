use kda_pact_syntax::ast::{
  CapMeta, Expr, Item, ModuleItem, ModuleRef, Name, NameParts, Param, SourceFile, SyntaxToken, Type,
};
use kda_pact_syntax::{Entry, parse};

const SRC: &str = r#"
(namespace 'free)
(module coin GOV
  @doc "the coin"
  (implements fungible-v2)
  (use util.guards [enforce-guard-any])
  (defschema account balance:decimal guard:guard)
  (deftable accounts:{account})
  (defcap TRANSFER:bool (from:string to:string amount:decimal)
    @managed amount TRANSFER-mgr
    (enforce (!= from to) "same"))
  (defun transfer (from:string to:string amount:decimal)
    "move funds"
    (with-read accounts from { 'balance := b }
      (update accounts from { 'balance: (- b amount) })))
  (defpact swap (a)
    (step (let ((x 1) (y 2)) (+ x y)))
    (step-with-rollback (lambda (z) z) 0))
)
"#;

fn text(token: Option<SyntaxToken<'_>>) -> Option<&str> {
  token.map(SyntaxToken::text)
}

fn string(token: Option<SyntaxToken<'_>>) -> Option<String> {
  token.and_then(SyntaxToken::string_value)
}

#[test]
fn module_views() {
  let parsed = parse(SRC, Entry::Program);
  assert_eq!(parsed.errors, []);
  let top: Vec<Item<'_>> = SourceFile::new(SRC, &parsed).items().collect();
  assert!(matches!(top[0], Item::Expr(Expr::App(_))));
  let Item::Module(module) = top[1] else {
    panic!("{top:?}")
  };
  assert_eq!(text(module.name()), Some("coin"));
  assert_eq!(text(module.governance()), Some("GOV"));
  assert_eq!(string(module.docs()).as_deref(), Some("the coin"));

  let items: Vec<ModuleItem<'_>> = module.items().collect();
  assert_eq!(items.len(), 7);

  let ModuleItem::Use(import) = items[1] else {
    panic!("{items:?}")
  };
  let (namespace, name) = import.module().map(ModuleRef::parts).unwrap_or_default();
  assert_eq!((text(namespace), text(name)), (Some("util"), Some("guards")));
  let imported: Vec<&str> = import.imports().into_iter().flatten().map(SyntaxToken::text).collect();
  assert_eq!(imported, ["enforce-guard-any"]);

  let ModuleItem::Defschema(schema) = items[2] else {
    panic!("{items:?}")
  };
  let fields: Vec<&str> = schema.fields().filter_map(Param::name).map(SyntaxToken::text).collect();
  assert_eq!(fields, ["balance", "guard"]);

  let ModuleItem::Defcap(cap) = items[4] else {
    panic!("{items:?}")
  };
  assert!(matches!(cap.return_type(), Some(Type::Named(t)) if t.text() == "bool"));
  let Some(CapMeta::Managed { param, manager }) = cap.meta() else {
    panic!("{:?}", cap.meta())
  };
  assert_eq!(text(param), Some("amount"));
  assert!(matches!(manager.and_then(Name::parts), Some(NameParts::Bare(t)) if t.text() == "TRANSFER-mgr"));
  assert_eq!(cap.body().count(), 1);

  let ModuleItem::Defun(transfer) = items[5] else {
    panic!("{items:?}")
  };
  assert_eq!(string(transfer.docs()).as_deref(), Some("move funds"));
  assert_eq!(transfer.params().count(), 3);
  let Some(Expr::App(read)) = transfer.body().next() else {
    panic!("no body")
  };
  assert!(read.args().any(|a| matches!(a, Expr::Binding(_))));

  let ModuleItem::Defpact(pact) = items[6] else {
    panic!("{items:?}")
  };
  assert_eq!(pact.steps().count(), 2);
}

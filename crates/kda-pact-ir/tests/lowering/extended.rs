use std::sync::Arc;

use kda_pact_ir::cbor::{Locations, decode_module_data, encode_module_data};
use kda_pact_ir::hash::module_hash;
use kda_pact_ir::{
  Def, ExtType, LedgerKind, LowerErrorKind, LowerOptions, Module, ModuleData, ModuleExtended, SourceName, SourceText,
  TopLevel, lower_with,
};
use kda_pact_syntax::ast::SourceFile;
use kda_pact_syntax::{Entry, LineIndex, ParseOptions, parse_with};
use kda_pact_value::Text;

use crate::env::TestEnv;

fn lower_ext_module(src: &str) -> Result<Module, LowerErrorKind> {
  let parsed = parse_with(src, Entry::Program, ParseOptions::extended());
  assert!(parsed.errors.is_empty(), "parse errors: {:?}", parsed.errors);
  let sf = SourceFile::new(src, &parsed);
  let Some(item) = sf.items().next() else {
    panic!("expected module item");
  };
  let lines = LineIndex::new(src);
  let name = SourceName::from("ext.pact");
  let source = SourceText {
    name: &name,
    text: src,
    lines: &lines,
  };
  let mut env = TestEnv::default();
  match lower_with(item, source, &mut env, LowerOptions::extended()) {
    Ok(lowered) => match lowered.top_level {
      TopLevel::Module(m) => Ok(m),
      other => panic!("expected module, got {other:?}"),
    },
    Err(e) => Err(e.kind),
  }
}

const FULL_CONTRACT: &str = r#"
  (module vote 'k
    (defenum vote-phase open closed)
    (defschema note
      owner:pubkey
      amount:u64
      salt:(bytes 32)
      tags:(vec 4 u16))
    (defledger tally:counter)
    (defledger spent:nullifier)
    (defledger members:(set pubkey))
    (defledger balances:(map pubkey u128))
    (defledger root:(merkle-tree 16 bytes32))
    (defledger hist:(historic-merkle-tree 16 bytes32))
    (defledger notes:(private-tree 20 object{note}))
    (defledger items:(list bytes32))
    (defledger phase:vote-phase)
    (defledger cfg:(cell u32))

    (definit (admin:pubkey)
      (ledger.set phase vote-phase.open)
      (ledger.set cfg 7)
      (ledger.put balances admin 100))

    (defcircuit cast:u64 (choice:vote-phase (witness secret:bytes32 amt:u64))
      (let* ((owner "alice")
             (salt secret)
             (amount amt)
             (tags [1 2 3 4])
             (n { 'owner, 'amount, 'salt, 'tags }))
        (when (> amt 0)
          (ledger.inc tally 1)
          (ledger.spend! spent secret)
          (ledger.commit! notes n)
          (ledger.commit! root secret)
          (ledger.commit! hist secret)
          (ledger.commit! items secret)
          (ledger.commit! members owner))
        (unless (ledger.has? spent secret)
          (ledger.set cfg 8))
        (let* ((has-bal (ledger.has? balances owner))
               (has-mem (ledger.has? members owner))
               (cur (ledger.read tally))
               (bal (ledger.get balances owner))
               (doubled (-> amt (+ 1) (* 2)))
               (pipe (->> [1 2 3] (map (+ 1))))
               (opt:(maybe u64) (if has-bal (some doubled) none))
               (alt:(either u64 u64) (if has-mem (left cur) (right bal))))
          (let ((v1 (match opt
                      ((some x) x)
                      (none 0)))
                (v2 (match alt
                      ((left a) a)
                      ((right b) b)))
                (v3 (match choice
                      (vote-phase.open 1)
                      (vote-phase.closed 0))))
            (+ (+ v1 v2) (+ v3 (length pipe))))))))
"#;

#[test]
fn full_extended_module_lowers_and_records_metadata() {
  let m = lower_ext_module(FULL_CONTRACT).unwrap_or_else(|e| panic!("unexpected error: {e:?}"));
  assert!(!m.extended.is_empty());
  assert_eq!(m.extended.constructor.as_deref(), Some("init"));
  assert_eq!(
    m.extended.enums.get("vote-phase"),
    Some(&vec![Text::from("open"), Text::from("closed")])
  );
  let circuit = m
    .extended
    .circuits
    .get("cast")
    .unwrap_or_else(|| panic!("missing circuit"));
  assert_eq!(circuit.public_params, vec![Text::from("choice")]);
  assert_eq!(circuit.witness_params, vec![Text::from("secret"), Text::from("amt")]);

  assert_eq!(m.extended.ledger_decls.get("tally"), Some(&LedgerKind::Counter));
  assert_eq!(
    m.extended.ledger_decls.get("spent"),
    Some(&LedgerKind::Nullifier(ExtType::Bytes(32)))
  );
  assert_eq!(
    m.extended.ledger_decls.get("phase"),
    Some(&LedgerKind::Cell(ExtType::Enum(Text::from("vote-phase"))))
  );
  assert_eq!(
    m.extended.ledger_decls.get("notes"),
    Some(&LedgerKind::PrivateTree {
      depth: 20,
      value: ExtType::Object(Text::from("note")),
    })
  );

  // User schema `note` is reused directly by `notes` table without synthesizing `__ledger_notes`.
  assert!(m.defs.iter().any(|d| matches!(d, Def::Table(t) if &*t.name == "notes")));
  assert!(
    !m.defs
      .iter()
      .any(|d| matches!(d, Def::Schema(s) if &*s.name == "__ledger_notes"))
  );
  assert!(
    m.defs
      .iter()
      .any(|d| matches!(d, Def::Schema(s) if &*s.name == "__ledger_tally"))
  );
  assert!(
    m.defs
      .iter()
      .any(|d| matches!(d, Def::Defun(f) if &*f.spec.name == "init"))
  );
  assert!(
    m.defs
      .iter()
      .any(|d| matches!(d, Def::Defun(f) if &*f.spec.name == "cast"))
  );

  // ModuleExtended is NOT hashed and NOT CBOR-encoded.
  let h_with = module_hash(&m);
  let mut cleared = m.clone();
  cleared.extended = ModuleExtended::default();
  assert_eq!(h_with, module_hash(&cleared));

  let bytes = encode_module_data(
    &ModuleData::Module(Arc::new(m.clone())),
    std::iter::empty(),
    Locations::Line,
  );
  let Some((ModuleData::Module(decoded), _)) = decode_module_data(&bytes, Locations::Line) else {
    panic!("cbor decode failed");
  };
  assert!(decoded.extended.is_empty());
  assert_eq!(module_hash(&decoded), h_with);
}

#[test]
fn non_exhaustive_matches_and_invalid_types_rejected() {
  let non_exhaustive_enum = r"
    (module m 'k
      (defenum color red green blue)
      (defun f:integer (c:color)
        (match c
          (color.red 1)
          (color.green 2))))
  ";
  assert!(matches!(
    lower_ext_module(non_exhaustive_enum),
    Err(LowerErrorKind::InvalidSyntax(_))
  ));

  let non_exhaustive_maybe = r"
    (module m 'k
      (defun f:integer (x:(maybe u64))
        (match x
          ((some v) v))))
  ";
  assert!(matches!(
    lower_ext_module(non_exhaustive_maybe),
    Err(LowerErrorKind::InvalidSyntax(_))
  ));

  let unknown_type = r"
    (module m 'k
      (defun f:integer (x:nonexistent-type) 1))
  ";
  assert!(matches!(
    lower_ext_module(unknown_type),
    Err(LowerErrorKind::UnboundTypeVariable(name)) if &*name == "nonexistent-type"
  ));

  let unknown_variant = r"
    (module m 'k
      (defenum color red green)
      (defun f:string () color.purple))
  ";
  assert!(matches!(
    lower_ext_module(unknown_variant),
    Err(LowerErrorKind::InvalidSyntax(_))
  ));

  let dup_definit = r"
    (module m 'k
      (definit () ())
      (definit () ()))
  ";
  assert!(matches!(
    lower_ext_module(dup_definit),
    Err(LowerErrorKind::InvalidSyntax(_))
  ));
}

#[test]
fn local_shadowing_preserves_locals_over_sugars() {
  let src = r"
    (module shadow 'k
      (defun f:integer (none:integer)
        (+ none 1)))
  ";
  let m = lower_ext_module(src).unwrap_or_else(|e| panic!("unexpected error: {e:?}"));
  assert!(
    m.defs
      .iter()
      .any(|d| matches!(d, Def::Defun(f) if &*f.spec.name == "f"))
  );
}

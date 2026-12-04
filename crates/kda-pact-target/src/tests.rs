//! Comprehensive unit tests for `kda-pact-target`.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_ir::{
  DefKind, LowerEnv, LowerError, LowerOptions, Module, ModuleData, SourceName, SourceText, Span, TopLevel,
  is_target_directive, lower_with,
};
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{Entry, LineIndex, ParseOptions, parse_with};
use kda_pact_typecheck::{ModuleSource, check_module};
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};

use crate::meta::{TableAdt, TableRole, ZkSystem, parse_module_meta};
use crate::profile::{
  CurveKind, DIAG_TARGET_INCOMPATIBLE, DIAG_ZK_META_SYNTAX, DIAG_ZK_TAINT_LEAK, DIAG_ZK_UNBOUNDED, DiagnosticSeverity,
  NumericModel, StorageModel, TargetId, TargetRegistry, kadena_profile, kadena_zk_profile, midnight_profile,
  zk_circuit_profile,
};
use crate::stdlib::{ZK_MODULE_NAME, ZK_MODULE_SOURCE, ZK_VIRTUAL_URI, module_needs_zk_stdlib, module_uses_zk};
use crate::taint::analyze_taint;
use crate::validate::validate_module_for_target;

#[derive(Default)]
struct TestLoader {
  modules: BTreeMap<ModuleName, ModuleData>,
  top: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
}

impl TestLoader {
  fn load_module(&mut self, file: &str, text: &str) -> Arc<Module> {
    self.load_module_with(file, text, ParseOptions::default(), LowerOptions::default())
  }

  fn load_module_extended(&mut self, file: &str, text: &str) -> Arc<Module> {
    self.load_module_with(file, text, ParseOptions::extended(), LowerOptions::extended())
  }

  fn load_module_with(
    &mut self,
    file: &str,
    text: &str,
    parse_opts: ParseOptions,
    lower_opts: LowerOptions,
  ) -> Arc<Module> {
    let parsed = parse_with(text, Entry::Program, parse_opts);
    if let Some(err) = parsed.consensus_error() {
      panic!("syntax error in {file}: {}", err.message(text, &parsed.tokens));
    }
    let lines = LineIndex::new(text);
    let source_name = SourceName::new(file);
    let source = SourceText {
      name: &source_name,
      text,
      lines: &lines,
    };
    let mut last_module: Option<Arc<Module>> = None;
    for item in SourceFile::new(text, &parsed).items() {
      match item {
        Item::Module(_) | Item::Interface(_) | Item::Use(_) => {
          let lowered = match lower_with(item, source, self, lower_opts) {
            Ok(l) => l,
            Err(err) => panic!("lowering error in {file}: {err}"),
          };
          match lowered.top_level {
            TopLevel::Module(m) => {
              let m = Arc::new(m);
              for def in &m.defs {
                self.top.insert(
                  Text::from(def.name()),
                  (
                    FullyQualifiedName {
                      module: m.name.clone(),
                      name: Text::from(def.name()),
                      hash: m.hash.clone(),
                    },
                    def.kind(),
                  ),
                );
              }
              self.modules.insert(m.name.clone(), ModuleData::Module(m.clone()));
              last_module = Some(m);
            },
            TopLevel::Interface(i) => {
              let i = Arc::new(i);
              self.modules.insert(i.name.clone(), ModuleData::Interface(i));
            },
            _ => {},
          }
        },
        Item::Expr(_) | Item::Defun(_) | Item::Defconst(_) => {},
      }
    }
    match last_module {
      Some(m) => m,
      None => panic!("no module found in {file}"),
    }
  }

  fn with_zk() -> Self {
    let mut loader = Self::default();
    let _ = loader.load_module(ZK_VIRTUAL_URI, ZK_MODULE_SOURCE);
    loader
  }
}

impl LowerEnv for TestLoader {
  type Error = LowerError;

  fn namespace(&self) -> Option<NamespaceName> {
    None
  }

  fn tx_hash(&self) -> Hash {
    Hash(Arc::from(&[0_u8; 32][..]))
  }

  fn lookup_module_data(&mut self, name: &ModuleName, _span: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.modules.get(name).cloned())
  }

  fn lookup_module(&mut self, name: &ModuleName, _span: &Span) -> Result<Option<ModuleData>, LowerError> {
    Ok(self.modules.get(name).cloned())
  }

  fn top_level(&self, name: &str) -> Option<(FullyQualifiedName, DefKind)> {
    self.top.get(name).cloned()
  }

  fn bind_top_level(&mut self, name: Text, fqn: FullyQualifiedName, kind: DefKind) {
    self.top.insert(name, (fqn, kind));
  }
}

impl ModuleSource for TestLoader {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.modules.get(name).cloned()
  }
}

#[test]
fn zk_stdlib_parses_lowers_and_typechecks_cleanly() {
  let mut loader = TestLoader::default();
  let zk_mod = loader.load_module(ZK_VIRTUAL_URI, ZK_MODULE_SOURCE);
  assert_eq!(zk_mod.name.name.as_ref(), ZK_MODULE_NAME);

  let report = check_module(&zk_mod, &loader);
  assert!(
    report.is_ok(),
    "ZK_MODULE_SOURCE failed typechecking: {:?}",
    report.diagnostics
  );

  // Verify a consumer module calling every zk.* intrinsic lowers and typechecks cleanly.
  let consumer_src = r#"
    (module consumer GOV
      (defcap GOV () true)
      (defun check-all:bool (root:integer)
        (let ((secret:integer (zk.witness 'spend-secret))
              (nonce:integer (zk.witness "nonce")))
          (zk.checkpoint)
          (let ((c (zk.commit secret nonce))
                (ph (zk.persistent-hash [secret nonce]))
                (th (zk.transient-hash [secret nonce])))
            (let ((pub-c (zk.disclose c)))
              (and (= ph th)
                   (zk.merkle-member root pub-c)))))))
  "#;
  let consumer = loader.load_module("consumer.pact", consumer_src);
  let consumer_report = check_module(&consumer, &loader);
  assert!(
    consumer_report.is_ok(),
    "consumer using zk.* failed typechecking: {:?}",
    consumer_report.diagnostics
  );
  assert!(module_uses_zk(consumer_src));
  let (meta, diags) = parse_module_meta(&consumer);
  assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
  assert!(module_needs_zk_stdlib(&consumer, &meta, &kadena_zk_profile()));
}

#[test]
fn registry_and_builtin_profiles() {
  let reg = TargetRegistry::with_builtins();
  let ids: Vec<&str> = reg.ids().map(TargetId::as_str).collect();
  assert_eq!(ids, vec!["kadena", "kadena-zk", "midnight", "zk-circuit"]);

  assert_eq!(reg.resolve("kadena"), Some(&kadena_profile()));
  assert_eq!(reg.resolve("MIDNIGHT"), Some(&midnight_profile()));
  assert_eq!(reg.resolve("kadena-zk"), Some(&kadena_zk_profile()));
  assert_eq!(reg.resolve("zk-circuit"), Some(&zk_circuit_profile()));

  let midnight = midnight_profile();
  assert_eq!(
    midnight.numeric_model,
    NumericModel::FixedField {
      bits: 255,
      curve: CurveKind::Bls12_381
    }
  );
  assert_eq!(midnight.storage_model, StorageModel::AdtDag);
  assert!(midnight.is_builtin_unsupported("hash-poseidon"));
  assert!(midnight.is_builtin_unsupported("poseidon-hash-hack-a-chain"));
  assert!(midnight.is_builtin_unsupported("poseidon-hash-hackachain"));
}

#[test]
fn parse_model_directives_with_braces_and_smt_coexistence() {
  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module shielded GOV
      @model [
        (targets ['kadena 'kadena-zk 'midnight])
        (zk-system 'groth16-bn254)
        (ledger-table notes { 'adt: 'historic-merkle-tree, 'depth: 20 })
        (private-table local-notes { 'adt: 'map })
        (nullifier-table nullifiers { 'adt: 'set })
        (property (>= 1 0))
      ]
      (defcap GOV () true)

      (defschema note
        @model [
          (private amount nonce)
          (public commitment)
          (field-bits { 'amount: 64, 'nonce: 254 })
          (invariant (>= amount 0))
        ]
        amount:integer
        nonce:integer
        commitment:integer)

      (deftable notes:{note})
      (deftable local-notes:{note})
      (deftable nullifiers:{note})

      (defun spend:bool (amount:integer root:integer)
        @model [
          (zk)
          (witness amount)
          (public root)
          (circuit-bound { 'max-steps: 16, 'max-constraints: 4096, 'max-list-len: 32 })
          (field-bits 'amount 64)
          (property (= result true))
        ]
        (enforce (> amount 0) "amount must be positive")
        true)
    )
  "#;
  let module = loader.load_module("shielded.pact", src);
  let (meta, diags) = parse_module_meta(&module);
  assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");

  assert_eq!(
    meta.targets,
    vec![TargetId::kadena(), TargetId::kadena_zk(), TargetId::midnight()]
  );
  assert_eq!(meta.zk_system, Some(ZkSystem::Groth16Bn254));

  let Some(notes_tbl) = meta.tables.get("notes") else {
    panic!("missing notes table metadata");
  };
  assert_eq!(notes_tbl.role, TableRole::Ledger);
  assert_eq!(notes_tbl.adt, Some(TableAdt::HistoricMerkleTree { depth: 20 }));

  let Some(priv_tbl) = meta.tables.get("local-notes") else {
    panic!("missing local-notes table metadata");
  };
  assert_eq!(priv_tbl.role, TableRole::Private);
  assert_eq!(priv_tbl.adt, Some(TableAdt::Map));
  assert!(meta.is_table_private("local-notes"));

  let Some(null_tbl) = meta.tables.get("nullifiers") else {
    panic!("missing nullifiers table metadata");
  };
  assert_eq!(null_tbl.role, TableRole::Nullifier);
  assert_eq!(null_tbl.adt, Some(TableAdt::Set));

  let Some(note_schema) = meta.schemas.get("note") else {
    panic!("missing note schema metadata");
  };
  assert!(note_schema.is_field_private("amount"));
  assert!(note_schema.is_field_private("nonce"));
  assert!(!note_schema.is_field_private("commitment"));
  assert_eq!(note_schema.field_bits.get("amount"), Some(&64));
  assert_eq!(note_schema.field_bits.get("nonce"), Some(&254));

  let Some(spend_fn) = meta.functions.get("spend") else {
    panic!("missing spend function metadata");
  };
  assert!(spend_fn.is_zk);
  assert!(spend_fn.witness_params.contains("amount"));
  assert!(spend_fn.public_params.contains("root"));
  assert_eq!(spend_fn.field_bits.get("amount"), Some(&64));
  let Some(bounds) = &spend_fn.circuit_bounds else {
    panic!("missing circuit_bounds");
  };
  assert_eq!(bounds.max_steps, Some(16));
  assert_eq!(bounds.max_constraints, Some(4096));
  assert_eq!(bounds.max_list_len, Some(32));

  assert!(is_target_directive("ledger-table"));
  assert!(is_target_directive("circuit-bound"));
  assert!(!is_target_directive("property"));
  assert!(!is_target_directive("invariant"));
}

#[test]
fn malformed_model_directives_emit_zk_meta_syntax() {
  let mut loader = TestLoader::default();
  let src = r"
    (module bad-meta GOV
      @model [
        (zk-system 'unknown-prover)
        (ledger-table t { 'adt: 'nonexistent-adt })
        (circuit-bound 100)
      ]
      (defcap GOV () true)
      (defschema s
        @model [ (field-bits 'x 999) ]
        x:integer)
      (deftable t:{s})
      (defun f:integer () 1)
    )
  ";
  let module = loader.load_module("bad_meta.pact", src);
  let (_meta, diags) = parse_module_meta(&module);
  assert!(
    diags.len() >= 4,
    "expected at least 4 syntax diagnostics, got: {diags:?}"
  );
  assert!(diags.iter().all(|d| d.code == DIAG_ZK_META_SYNTAX));
}

#[test]
fn taint_direct_leak_to_public_insert() {
  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module m GOV
      (defcap GOV () true)
      (defschema row v:integer)
      (deftable pub:{row})
      (defun leak:bool ()
        (let ((s:integer (zk.witness 'spend-secret)))
          (insert pub "k" {"v": s})
          true))
    )
  "#;
  let module = loader.load_module("direct_leak.pact", src);
  let (meta, _) = parse_module_meta(&module);
  let diags = analyze_taint(&module, &meta, &kadena_zk_profile());
  assert!(
    diags.iter().any(|d| d.code == DIAG_ZK_TAINT_LEAK),
    "expected zk-taint-leak, got: {diags:?}"
  );
  assert!(
    diags
      .iter()
      .all(|d| d.hint.as_deref().is_some_and(|h| h.contains("zk.disclose"))),
    "expected zk.disclose hint in diagnostics: {diags:?}"
  );

  // Standard kadena profile has privacy_taint = false, so zero taint diagnostics.
  let kadena_diags = analyze_taint(&module, &meta, &kadena_profile());
  assert!(
    kadena_diags.is_empty(),
    "expected no taint diagnostics for standard kadena profile: {kadena_diags:?}"
  );
}

#[test]
fn taint_implicit_flow_branch_leak() {
  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module m GOV
      (defcap GOV () true)
      (defschema row v:integer)
      (deftable pub:{row})
      (defun branch-leak:bool ()
        (let ((secret:integer (zk.witness 's)))
          (if (> secret 0)
            (insert pub "k" {"v": 1})
            "ok")
          true))
    )
  "#;
  let module = loader.load_module("branch_leak.pact", src);
  let (meta, _) = parse_module_meta(&module);
  let diags = analyze_taint(&module, &meta, &kadena_zk_profile());
  assert!(
    diags.iter().any(|d| d.code == DIAG_ZK_TAINT_LEAK),
    "expected implicit-flow zk-taint-leak, got: {diags:?}"
  );
}

#[test]
fn taint_public_table_read_with_private_key() {
  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module m GOV
      (defcap GOV () true)
      (defschema row v:integer)
      (deftable pub:{row})
      (defun read-leak:integer ()
        (let ((secret-key:string (zk.witness 'key)))
          (at "v" (read pub secret-key))))
    )
  "#;
  let module = loader.load_module("read_key_leak.pact", src);
  let (meta, _) = parse_module_meta(&module);
  let diags = analyze_taint(&module, &meta, &midnight_profile());
  assert!(
    diags.iter().any(|d| d.code == DIAG_ZK_TAINT_LEAK),
    "expected public table read with private key to emit zk-taint-leak, got: {diags:?}"
  );
}

#[test]
fn taint_object_field_sensitivity() {
  let mut loader = TestLoader::with_zk();
  let ok_src = r#"
    (module m GOV
      (defcap GOV () true)
      (defun read-pub-field:integer ()
        (let ((obj {"pub": 42, "priv": (zk.witness 'secret)}))
          (at "pub" obj)))
      (defun bind-pub-field:integer ()
        (let ((obj {"pub": 7, "priv": (zk.witness 'secret)}))
          (bind obj { "pub" := p } p)))
    )
  "#;
  let ok_mod = loader.load_module("field_ok.pact", ok_src);
  let (ok_meta, _) = parse_module_meta(&ok_mod);
  let ok_diags = analyze_taint(&ok_mod, &ok_meta, &kadena_zk_profile());
  assert!(
    ok_diags.is_empty(),
    "reading public sibling field should not false-positive: {ok_diags:?}"
  );

  let leak_src = r#"
    (module m GOV
      (defcap GOV () true)
      (defun read-priv-field:integer ()
        (let ((obj {"pub": 42, "priv": (zk.witness 'secret)}))
          (at "priv" obj)))
    )
  "#;
  let leak_mod = loader.load_module("field_leak.pact", leak_src);
  let (leak_meta, _) = parse_module_meta(&leak_mod);
  let leak_diags = analyze_taint(&leak_mod, &leak_meta, &kadena_zk_profile());
  assert!(
    leak_diags.iter().any(|d| d.code == DIAG_ZK_TAINT_LEAK),
    "reading private sibling field must trigger zk-taint-leak, got: {leak_diags:?}"
  );
}

#[test]
fn taint_hash_poseidon_preserves_taint_until_disclosed() {
  let mut loader = TestLoader::with_zk();
  let leak_src = r#"
    (module m GOV
      (defcap GOV () true)
      (defschema row h:integer)
      (deftable pub:{row})
      (defun hash-without-disclose:bool ()
        (let ((s:integer (zk.witness 'secret)))
          (insert pub "k" {"h": (hash-poseidon s 1)})
          true))
    )
  "#;
  let leak_mod = loader.load_module("hash_leak.pact", leak_src);
  let (leak_meta, _) = parse_module_meta(&leak_mod);
  let leak_diags = analyze_taint(&leak_mod, &leak_meta, &kadena_zk_profile());
  assert!(
    leak_diags.iter().any(|d| d.code == DIAG_ZK_TAINT_LEAK),
    "hash-poseidon of Private without zk.disclose must trigger zk-taint-leak, got: {leak_diags:?}"
  );

  let clean_src = r#"
    (module m GOV
      (defcap GOV () true)
      (defschema row h:integer)
      (deftable pub:{row})
      (defun hash-with-disclose:bool ()
        (let ((s:integer (zk.witness 'secret)))
          (insert pub "k" {"h": (zk.disclose (hash-poseidon s 1))})
          true))
    )
  "#;
  let clean_mod = loader.load_module("hash_clean.pact", clean_src);
  let (clean_meta, _) = parse_module_meta(&clean_mod);
  let clean_diags = analyze_taint(&clean_mod, &clean_meta, &kadena_zk_profile());
  assert!(
    clean_diags.is_empty(),
    "wrapping hash-poseidon in zk.disclose should clear diagnostics, got: {clean_diags:?}"
  );
}

#[test]
fn validate_hash_poseidon_on_midnight_and_targets_mismatch() {
  let mut loader = TestLoader::with_zk();
  let src = r"
    (module m GOV
      @model [ (targets ['kadena 'kadena-zk]) ]
      (defcap GOV () true)
      (defun compute:integer (x:integer)
        (hash-poseidon x 1))
    )
  ";
  let module = loader.load_module("midnight_incompat.pact", src);
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "unexpected meta diagnostics: {meta_diags:?}");

  let midnight_diags = validate_module_for_target(&module, &meta, &midnight_profile());
  assert!(
    midnight_diags
      .iter()
      .any(|d| d.code == DIAG_TARGET_INCOMPATIBLE && d.message.contains("hash-poseidon")),
    "expected hash-poseidon on midnight to emit target-incompatible, got: {midnight_diags:?}"
  );
  assert!(
    midnight_diags
      .iter()
      .any(|d| d.code == DIAG_TARGET_INCOMPATIBLE && d.message.contains("declares targets")),
    "expected targets mismatch on midnight to emit target-incompatible, got: {midnight_diags:?}"
  );

  let kadena_zk_diags = validate_module_for_target(&module, &meta, &kadena_zk_profile());
  assert!(
    kadena_zk_diags.is_empty(),
    "expected zero validation errors on kadena-zk, got: {kadena_zk_diags:?}"
  );
}

#[test]
fn taint_private_table_event_enforce_and_helper_summaries() {
  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module m GOV
      @model [ (private-table vault { 'adt: 'map }) ]
      (defcap GOV () true)
      (defcap LEAK_EVENT (x:integer)
        @event
        true)
      (defschema row v:integer)
      (deftable vault:{row})
      (deftable pub:{row})

      (defun store-private:bool ()
        (let ((s:integer (zk.witness 's)))
          (enforce (> s 0) "must be positive")
          (insert vault "k" {"v": s})
          true))

      (defun leak-via-event:bool ()
        (let ((s:integer (zk.witness 's)))
          (emit-event (LEAK_EVENT s))))

      (defun leak-via-enforce-msg:bool ()
        (let ((s:string (zk.witness 'msg)))
          (enforce false s)))

      (defun helper-writes:bool (x:integer)
        (insert pub "k" {"v": x})
        true)

      (defun caller-leaks-via-helper:bool ()
        (helper-writes (zk.witness 's)))
    )
  "#;
  let module = loader.load_module("extra_sinks.pact", src);
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "meta diags: {meta_diags:?}");

  let diags = analyze_taint(&module, &meta, &kadena_zk_profile());
  assert!(
    diags.iter().any(|d| d.message.contains("LEAK_EVENT")),
    "expected @event leak diagnostic, got: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.message.contains("`enforce` error message")),
    "expected enforce error message leak diagnostic, got: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.message.contains("helper-writes")),
    "expected interprocedural helper leak diagnostic, got: {diags:?}"
  );
  assert!(
    !diags.iter().any(|d| d.message.contains("vault")),
    "writing witness to private-table `vault` should not emit leak: {diags:?}"
  );
}

#[test]
fn module_uses_zk_ignores_comments_and_strings() {
  assert!(!module_uses_zk(
    "; zk.witness\n(module m g (defcap g () true) (defun f () \"zk.witness\"))"
  ));
  assert!(!module_uses_zk(
    "(module m g (defcap g () true) (defun my-zk.foo () 1))"
  ));
  assert!(module_uses_zk(
    "(module m g (defcap g () true) (defun f () (zk.witness 'x)))"
  ));
  assert!(module_uses_zk(
    "(module m g (use zk) (defcap g () true) (defun f () (witness 'x)))"
  ));
  assert!(module_uses_zk(
    "(module m g (use ; comment\n zk) (defcap g () true) (defun f () (witness 'x)))"
  ));
  assert!(module_uses_zk(
    "(module m g ( ; c1\n use;c2\n zk) (defcap g () true) (defun f () (witness 'x)))"
  ));
}

#[test]
fn taint_catches_closure_and_higher_order_combinator_leaks() {
  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module ho_leaks GOV
      (defcap GOV () true)
      (defschema row v:integer)
      (deftable pub:{row})

      (defun closure-sink:bool ()
        (let ((s:integer (zk.witness 's))
              (f (lambda (x:integer) (insert pub "k" {"v": x}))))
          (f s)
          true))

      (defun compose-sink:bool ()
        (let ((s:integer (zk.witness 's))
              (id (lambda (x:integer) x))
              (sink (lambda (y:integer) (insert pub "k" {"v": y}))))
          (compose id sink s)
          true))

      (defun partial-compose-sink:bool ()
        (let ((s:integer (zk.witness 's))
              (pipe (compose (lambda (x:integer) (+ x 1))
                             (lambda (y:integer) (insert pub "k" {"v": y})))))
          (pipe s)
          true))

      (defun combinator-pred-leak:bool ()
        (let ((obj {"pub": 1, "priv": (zk.witness 's)}))
          (and? (where "pub" (> 0)) (where "priv" (> 0)) obj)))

      (defun notq-pred-leak:bool ()
        (let ((obj {"priv": (zk.witness 's)}))
          (not? (where "priv" (> 0)) obj)))
    )
  "#;
  let module = loader.load_module("ho_leaks.pact", src);
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "{meta_diags:?}");
  let diags = analyze_taint(&module, &meta, &kadena_zk_profile());

  let count = diags.iter().filter(|d| d.code == DIAG_ZK_TAINT_LEAK).count();
  assert!(
    count >= 5,
    "expected at least 5 leaks across closure/compose/and?/not?, got {count}: {diags:?}"
  );
  assert!(diags.iter().any(|d| d.message.contains("combinator-pred-leak")));
  assert!(diags.iter().any(|d| d.message.contains("notq-pred-leak")));
}

#[test]
fn taint_catches_select_select_with_fields_and_fold_db_private_schema_leaks() {
  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module db_leaks GOV
      (defcap GOV () true)
      (defschema mixed
        @model [(private secret) (public pub-val)]
        secret:integer
        pub-val:integer)
      (deftable tbl:{mixed})
      (defschema out v:integer)
      (deftable sink:{out})

      (defun leak-select:[object{mixed}] ()
        (select tbl (constantly true)))

      (defun leak-select-pred:[object{mixed}] ()
        (select tbl ["pub-val"] (where "secret" (> 0))))

      (defun clean-select-pub:[object{mixed}] ()
        (select tbl ["pub-val"] (where "pub-val" (> 0))))

      (defun leak-fold-db-consumer:[string] ()
        (fold-db tbl
          (lambda (k:string r:object{mixed}) (> (at "secret" r) 0))
          (lambda (k:string r:object{mixed}) (insert sink k {"v": 1}))))
    )
  "#;
  let module = loader.load_module("db_leaks.pact", src);
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "{meta_diags:?}");
  let diags = analyze_taint(&module, &meta, &kadena_zk_profile());

  assert!(
    diags.iter().any(|d| d.message.contains("leak-select`")),
    "expected select return leak: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.message.contains("leak-select-pred")),
    "expected select-with-fields private predicate leak: {diags:?}"
  );
  assert!(
    !diags.iter().any(|d| d.message.contains("clean-select-pub")),
    "select-with-fields on public field + public predicate must not false-positive: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.message.contains("write to public table `sink`")),
    "expected fold-db consumer implicit-flow sink leak: {diags:?}"
  );
}

#[test]
fn taint_catches_unmanaged_defcap_body_and_external_module_calls() {
  let mut loader = TestLoader::with_zk();
  let ext_src = r"
    (module ext GOV
      (defcap GOV () true)
      (defun publish:integer (x:integer) x)
      (defun ping:integer () 1)
    )
  ";
  let _ = loader.load_module("ext.pact", ext_src);

  let src = r#"
    (module cap_ext_leaks GOV
      (defcap GOV () true)
      (defschema row v:integer)
      (deftable pub:{row})

      (defcap UNMANAGED_SINK (x:integer)
        (insert pub "k" {"v": x})
        true)

      (defun leak-via-unmanaged-cap:bool ()
        (with-capability (UNMANAGED_SINK (zk.witness 's))
          true))

      (defun leak-via-ext-arg:integer ()
        (ext.publish (zk.witness 's))
        1)

      (defun leak-via-ext-pc:integer ()
        (if (> (zk.witness 's) 0)
          (ext.ping)
          0)
        1)
    )
  "#;
  let module = loader.load_module("cap_ext_leaks.pact", src);
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "{meta_diags:?}");
  let diags = analyze_taint(&module, &meta, &kadena_zk_profile());

  assert!(
    diags.iter().any(|d| d.message.contains("UNMANAGED_SINK")),
    "expected unmanaged defcap body leak: {diags:?}"
  );
  assert!(
    diags
      .iter()
      .any(|d| d.message.contains("argument 1 to external module call `ext.publish`")),
    "expected external call arg leak: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d
      .message
      .contains("external module call `ext.ping` (implicit control-flow)")),
    "expected external call implicit-flow leak: {diags:?}"
  );
}

#[test]
fn taint_catches_try_enforce_implicit_flows_tainted_table_list_len_and_sink_builtins() {
  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module implicit_leaks GOV
      (defcap GOV () true)
      (defschema row v:integer)
      (deftable pub1:{row})
      (deftable pub2:{row})

      (defun helper-enforce:bool (x:integer)
        (enforce (> x 0) "bad"))

      (defun leak-try-helper-enforce:integer ()
        (try 0
          (let ((_ (helper-enforce (zk.witness 's))))
            1)))

      (defun leak-try-branch-enforce:integer ()
        (try 0
          (if (> (zk.witness 's) 0)
            (let ((_ (enforce false "boom"))) 1)
            1)))

      (defun leak-pub-read-under-pc:integer ()
        (if (> (zk.witness 's) 0)
          (at "v" (read pub1 "k"))
          0)
        1)

      (defun leak-tainted-table-ref:bool ()
        (let ((t (if (> (zk.witness 's) 0) pub1 pub2)))
          (insert t "k" {"v": 1})
          true))

      (defun leak-private-list-len-map:bool ()
        (let ((s:integer (zk.witness 's)))
          (let ((xs:[integer] (filter (lambda (x:integer) (> x s)) [1 2 3])))
            (map (lambda (x:integer) (insert pub1 "k" {"v": 1})) xs)
            true)))

      (defun leak-sink-builtins:bool ()
        (let ((s:string (zk.witness 's))
              (g:guard (zk.witness 'g)))
          (enforce-keyset s)
          (enforce-guard g)
          (enforce-verifier s)
          (define-keyset s g)
          (define-namespace s g g)
          (verify-spv s {})
          (static-redeploy s)
          true))
    )
  "#;
  let module = loader.load_module("implicit_leaks.pact", src);
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "{meta_diags:?}");
  let diags = analyze_taint(&module, &meta, &kadena_zk_profile());

  for expected in [
    "leak-try-helper-enforce",
    "leak-try-branch-enforce",
    "read from public table `pub1` (implicit control-flow)",
    "table reference",
    "write to public table `pub1` (implicit control-flow)",
    "argument to `enforce-keyset`",
    "argument to `enforce-guard`",
    "argument to `enforce-verifier`",
    "argument to `define-keyset`",
    "argument to `define-namespace`",
    "argument to `verify-spv`",
    "argument to `static-redeploy`",
  ] {
    assert!(
      diags.iter().any(|d| d.message.contains(expected)),
      "expected diagnostic containing `{expected}`, got: {diags:?}"
    );
  }
}

#[test]
fn taint_scc_reverse_topological_order_handles_deep_call_chain() {
  let mut loader = TestLoader::with_zk();
  // 20-function chain exceeds MAX_FIXPOINT_ITERS (16); reverse-topological SCC
  // order converges in 1 pass instead of truncating optimistically.
  let mut body = String::from(
    "(module deep_chain GOV\n  (defcap GOV () true)\n  (defschema row v:integer)\n  (deftable pub:{row})\n",
  );
  body.push_str("  (defun f0:integer (x:integer) (insert pub \"k\" {\"v\": x}) x)\n");
  for i in 1..=20 {
    use std::fmt::Write as _;
    let _ = writeln!(body, "  (defun f{i}:integer (x:integer) (f{} x))", i - 1);
  }
  body.push_str("  (defun entry:integer () (f20 (zk.witness 'deep)) 1)\n)\n");

  let module = loader.load_module("deep_chain.pact", &body);
  let (meta, _) = parse_module_meta(&module);
  let diags = analyze_taint(&module, &meta, &kadena_zk_profile());
  assert!(
    diags.iter().any(|d| d.message.contains("f20")),
    "expected 20-deep call chain leak to be caught: {diags:?}"
  );
}

#[test]
fn taint_tracks_defpact_yield_to_resume_with_field_sensitivity() {
  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module pact_flow GOV
      (defcap GOV () true)
      (defpact leak-resume ()
        (step
          (let ((s:integer (zk.witness 's)))
            (yield {"secret": s, "pub": 42}))
          @model [(private)])
        (step
          (resume { "secret" := x } x)))

      (defpact clean-resume ()
        (step
          (let ((s:integer (zk.witness 's)))
            (yield {"secret": s, "pub": 42}))
          @model [(private)])
        (step
          (resume { "pub" := p } p)))
    )
  "#;
  let module = loader.load_module("pact_flow.pact", src);
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "{meta_diags:?}");
  let diags = analyze_taint(&module, &meta, &kadena_zk_profile());

  assert!(
    diags.iter().any(|d| d.message.contains("leak-resume[1]")),
    "expected resumed secret in step 1 to leak: {diags:?}"
  );
  assert!(
    !diags.iter().any(|d| d.message.contains("clean-resume[1]")),
    "resuming public sibling field in step 1 must not false-positive: {diags:?}"
  );
}

#[test]
fn taint_preserves_object_precision_for_take_drop_helpers_and_isolated_param_blame() {
  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module precision GOV
      (defcap GOV () true)
      (defschema row v:integer)
      (deftable pub:{row})

      (defun ok-take:object ()
        (let ((obj {"pub": 1, "priv": (zk.witness 's)}))
          (take ["pub"] obj)))

      (defun ok-drop:object ()
        (let ((obj {"pub": 1, "priv": (zk.witness 's)}))
          (drop ["priv"] obj)))

      (defun leak-take:object ()
        (let ((obj {"pub": 1, "priv": (zk.witness 's)}))
          (take ["priv"] obj)))

      (defun id-obj:object (o:object) o)

      (defun wrap-obj:object (x:integer)
        {"pub": 7, "priv": x})

      (defun ok-via-id:integer ()
        (let ((obj {"pub": 1, "priv": (zk.witness 's)}))
          (at "pub" (id-obj obj))))

      (defun ok-via-wrap:integer ()
        (at "pub" (wrap-obj (zk.witness 's))))

      (defun internal-leaker:integer (unused:integer)
        (insert pub "k" {"v": (zk.witness 'internal)})
        1)

      (defun caller-of-internal-leaker:integer ()
        (internal-leaker (zk.witness 'caller-secret)))
    )
  "#;
  let module = loader.load_module("precision.pact", src);
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "{meta_diags:?}");
  let diags = analyze_taint(&module, &meta, &kadena_zk_profile());

  assert!(!diags.iter().any(|d| d.message.contains("ok-take")), "{diags:?}");
  assert!(!diags.iter().any(|d| d.message.contains("ok-drop")), "{diags:?}");
  assert!(diags.iter().any(|d| d.message.contains("leak-take")), "{diags:?}");
  assert!(!diags.iter().any(|d| d.message.contains("ok-via-id")), "{diags:?}");
  assert!(!diags.iter().any(|d| d.message.contains("ok-via-wrap")), "{diags:?}");
  // `caller-of-internal-leaker` passes `caller-secret` to `unused` param; it
  // must NOT be falsely blamed for `internal-leaker`'s own internal witness.
  assert!(
    !diags.iter().any(|d| d.message.contains("caller-secret")),
    "must not falsely blame unrelated parameter for callee's internal witness: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.message.contains("zk.witness('internal)")),
    "callee's own internal witness leak must still be reported: {diags:?}"
  );
}

#[test]
fn taint_pinpoints_tail_expr_and_object_field_spans_and_wrappable_flag() {
  let mut loader = TestLoader::with_zk();
  let src = r#"(module spans GOV
  (defcap GOV () true)
  (defschema row v:integer)
  (deftable pub:{row})
  (defun ret-tail:integer (secret:integer)
    @model [(witness secret)]
    (let ((x:integer (+ secret 1)))
      x))
  (defun write-field:bool (secret:integer)
    @model [(witness secret)]
    (insert pub "k" {"v": secret})
    true)
  (defun implicit-write:bool (secret:integer)
    @model [(witness secret)]
    (if (> secret 0)
      (insert pub "k" {"v": 1})
      "ok")
    true)
)"#;
  let module = loader.load_module("spans.pact", src);
  let (meta, _) = parse_module_meta(&module);
  let diags = analyze_taint(&module, &meta, &kadena_zk_profile());

  let ret_diag = diags
    .iter()
    .find(|d| d.message.contains("ret-tail"))
    .unwrap_or_else(|| panic!("missing ret-tail diag: {diags:?}"));
  assert!(ret_diag.wrappable_value);
  let ret_span = ret_diag.span.as_ref().unwrap_or_else(|| panic!("missing span"));
  assert_eq!(ret_span.start.line, 7); // points to `x`, not `(defun ...)` or `(let ...)`

  let field_diag = diags
    .iter()
    .find(|d| d.message.contains("public field `v`"))
    .unwrap_or_else(|| panic!("missing field diag: {diags:?}"));
  assert!(field_diag.wrappable_value);
  let field_span = field_diag.span.as_ref().unwrap_or_else(|| panic!("missing span"));
  assert_eq!(field_span.start.line, 10);
  // Column points to `secret` inside `{"v": secret}`, not `(insert ...)` (col 4).
  assert!(
    field_span.start.col > 20,
    "expected field value span, got {field_span:?}"
  );

  let imp_diag = diags
    .iter()
    .find(|d| d.message.contains("implicit control-flow"))
    .unwrap_or_else(|| panic!("missing implicit diag: {diags:?}"));
  assert!(!imp_diag.wrappable_value);
}

#[test]
fn meta_validates_typos_conflicts_braces_and_transitive_unbounded_scans() {
  let mut loader = TestLoader::with_zk();
  let typo_src = r"
    (module meta_checks GOV
      @model [
        (private-table missing_tbl)
      ]
      (defcap GOV () true)
      (defschema s
        @model [(private missing_field)]
        real_field:integer)
      (deftable real_tbl:{s})
      (defun fn-conflict:integer (x:integer)
        @model [(private x) (public x) (witness nonexistent_param)]
        x)
      (defun bad-braces:integer (x:integer)
        @model [(circuit-bound { 'max-steps: 10 )]
        x)
    )
  ";
  let typo_mod = loader.load_module("meta_checks.pact", typo_src);
  let (_, diags) = parse_module_meta(&typo_mod);
  assert!(
    diags
      .iter()
      .any(|d| d.code == DIAG_ZK_META_SYNTAX && d.message.contains("missing_tbl")),
    "expected unknown table diag: {diags:?}"
  );
  assert!(
    diags
      .iter()
      .any(|d| d.code == DIAG_ZK_META_SYNTAX && d.message.contains("missing_field")),
    "expected unknown schema field diag: {diags:?}"
  );
  assert!(
    diags
      .iter()
      .any(|d| d.code == DIAG_ZK_META_SYNTAX && d.message.contains("nonexistent_param")),
    "expected unknown param diag: {diags:?}"
  );
  assert!(
    diags
      .iter()
      .any(|d| d.code == DIAG_ZK_META_SYNTAX && d.message.contains("cannot be both `private`/`witness` and `public`")),
    "expected private/public param conflict diag: {diags:?}"
  );
  assert!(
    diags
      .iter()
      .any(|d| d.code == DIAG_ZK_META_SYNTAX && d.message.contains("unclosed `{`")),
    "expected unclosed brace diag: {diags:?}"
  );

  // Transitive unbounded table scan via unannotated helper and defcap.
  let unbounded_src = r"
    (module transitive_unbounded GOV
      (defcap GOV () true)
      (defschema s v:integer)
      (deftable t:{s})

      (defcap SCAN_CAP ()
        (let ((_ (keys t))) true))

      (defun unannotated-helper:[object{s}] ()
        (with-capability (SCAN_CAP)
          (select t (constantly true))))

      (defun zk-entry:[object{s}] ()
        @model [(zk)]
        (unannotated-helper))
    )
  ";
  let unbounded_mod = loader.load_module("transitive_unbounded.pact", unbounded_src);
  let (meta, meta_diags) = parse_module_meta(&unbounded_mod);
  assert!(meta_diags.is_empty(), "{meta_diags:?}");
  let val_diags = validate_module_for_target(&unbounded_mod, &meta, &kadena_zk_profile());
  assert!(
    val_diags
      .iter()
      .any(|d| d.code == DIAG_ZK_UNBOUNDED && d.message.contains("`select`")),
    "expected transitive unbounded `select` in unannotated helper: {val_diags:?}"
  );
  assert!(
    val_diags
      .iter()
      .any(|d| d.code == DIAG_ZK_UNBOUNDED && d.message.contains("`keys`")),
    "expected transitive unbounded `keys` in defcap: {val_diags:?}"
  );
}

#[test]
fn zk_stdlib_extended_intrinsics_typecheck_and_taint_own_public_key() {
  let mut loader = TestLoader::with_zk();

  // Verify consumer calling own-public-key, verify-ed25519, verify-p256, and hash-to-curve
  // parses, lowers, and typechecks cleanly.
  let clean_src = r"
    (module ext_consumer GOV
      (defcap GOV () true)
      (defun check-crypto:bool (msg:string sig:string pk:string x:integer)
        (let ((caller:string (zk.own-public-key))
              (pt:integer (zk.hash-to-curve x)))
          (and (and (zk.verify-ed25519 msg sig pk)
                    (zk.verify-p256 msg sig (zk.disclose caller)))
               (>= pt 0))))
    )
  ";
  let clean_mod = loader.load_module("ext_consumer.pact", clean_src);
  let tc = check_module(&clean_mod, &loader);
  assert!(
    tc.is_ok(),
    "extended zk.* intrinsics failed typechecking: {:?}",
    tc.diagnostics
  );
  let (clean_meta, meta_diags) = parse_module_meta(&clean_mod);
  assert!(meta_diags.is_empty(), "unexpected meta diags: {meta_diags:?}");
  let clean_taint = analyze_taint(&clean_mod, &clean_meta, &midnight_profile());
  assert!(
    clean_taint.is_empty(),
    "disclosed own-public-key should have zero taint leaks: {clean_taint:?}"
  );

  // Leaking zk.own-public-key without zk.disclose must trigger zk-taint-leak.
  let leak_src = r#"
    (module pk_leak GOV
      (defcap GOV () true)
      (defschema row owner:string)
      (deftable pub:{row})
      (defun leak-return:string ()
        (zk.own-public-key))
      (defun leak-insert:bool ()
        (insert pub "k" {"owner": (zk.own-public-key)})
        true)
      (defun leak-sig-taint:bool (msg:string)
        (zk.verify-ed25519 msg (zk.witness "sig") (zk.own-public-key)))
      (defun leak-h2c-taint:integer ()
        (zk.hash-to-curve (zk.witness "secret")))
    )
  "#;
  let leak_mod = loader.load_module("pk_leak.pact", leak_src);
  let (leak_meta, _) = parse_module_meta(&leak_mod);
  let diags = analyze_taint(&leak_mod, &leak_meta, &midnight_profile());
  assert!(
    diags.iter().any(|d| d.code == DIAG_ZK_TAINT_LEAK
      && d.message.contains("zk.own-public-key")
      && d.message.contains("leak-return")),
    "expected zk.own-public-key return leak: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.code == DIAG_ZK_TAINT_LEAK
      && d.message.contains("zk.own-public-key")
      && d.message.contains("public field `owner`")),
    "expected zk.own-public-key table insert leak: {diags:?}"
  );
  assert!(
    diags
      .iter()
      .any(|d| d.code == DIAG_ZK_TAINT_LEAK && d.message.contains("leak-sig-taint")),
    "expected verify-ed25519 taint preservation leak: {diags:?}"
  );
  assert!(
    diags
      .iter()
      .any(|d| d.code == DIAG_ZK_TAINT_LEAK && d.message.contains("leak-h2c-taint")),
    "expected hash-to-curve taint preservation leak: {diags:?}"
  );
}

#[test]
fn parse_list_and_merkle_tree_table_adts() {
  let mut loader = TestLoader::default();
  let src = r"
    (module all_adts GOV
      @model [
        (ledger-table queue { 'adt: 'list })
        (ledger-table tree { 'adt: 'merkle-tree, 'depth: 12 })
        (ledger-table default-tree { 'adt: 'merkle-tree })
      ]
      (defcap GOV () true)
      (defschema item val:integer)
      (deftable queue:{item})
      (deftable tree:{item})
      (deftable default-tree:{item})
      (defun noop:bool () true)
    )
  ";
  let module = loader.load_module("all_adts.pact", src);
  let (meta, diags) = parse_module_meta(&module);
  assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
  assert_eq!(meta.tables.get("queue").and_then(|t| t.adt), Some(TableAdt::List));
  assert_eq!(
    meta.tables.get("tree").and_then(|t| t.adt),
    Some(TableAdt::MerkleTree { depth: 12 })
  );
  assert_eq!(
    meta.tables.get("default-tree").and_then(|t| t.adt),
    Some(TableAdt::MerkleTree { depth: 32 })
  );
}

#[test]
fn constructor_model_directive_validation() {
  assert!(is_target_directive("constructor"));
  let mut loader = TestLoader::default();

  let ok_src = r"
    (module ctor_ok GOV
      (defcap GOV () true)
      (defun init:unit ()
        @model [(constructor)]
        ())
    )
  ";
  let m = loader.load_module("ctor_ok.pact", ok_src);
  let (meta, diags) = parse_module_meta(&m);
  assert!(diags.is_empty(), "{diags:?}");
  assert_eq!(meta.constructor.as_deref(), Some("init"));

  let bad_src = r"
    (module ctor_bad GOV
      (defcap GOV ()
        @model [(constructor)]
        true)
      (defun c1:unit ()
        @model [(constructor) (zk)]
        ())
      (defun c2:unit ()
        @model [(constructor)]
        ())
    )
  ";
  let bad = loader.load_module("ctor_bad.pact", bad_src);
  let (_, diags) = parse_module_meta(&bad);
  assert!(
    diags.iter().any(|d| d.message.contains("only valid on a `defun`")),
    "expected non-defun constructor diagnostic: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.message.contains("multiple constructors")),
    "expected duplicate constructor diagnostic: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.message.contains("cannot also be marked `(zk)`")),
    "expected constructor+zk conflict diagnostic: {diags:?}"
  );
}

#[test]
#[expect(
  clippy::too_many_lines,
  reason = "end-to-end test covers full extended contract syntax, typecheck, meta merge, and taint"
)]
fn extended_contract_typechecks_merges_meta_and_runs_taint() {
  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module shielded_vote GOV
      (defcap GOV () true)
      (defenum vote-phase open closed)
      (defschema note
        owner:pubkey
        amount:u64
        small:u8
        salt:bytes32)
      (defledger tally:counter)
      (defledger spent:nullifier)
      (defledger balances:(map pubkey u128))
      (defledger notes:(private-tree 20 object{note}))
      (defledger phase:vote-phase)
      (defledger limit:(cell u32))

      (definit (admin:pubkey cap:u32)
        (ledger.set phase vote-phase.open)
        (ledger.set limit cap)
        (ledger.put balances admin 100))

      (defcircuit cast:u64 (choice:vote-phase (witness secret:bytes32 amt:u64))
        (let* ((owner "alice")
               (amount amt)
               (small 1)
               (salt secret)
               (n { 'owner, 'amount, 'small, 'salt })
               (h (zk.persistent-hash [amt]))
               (opt:(maybe u64) (if (> h 0) (some amt) none))
               (alt:(either u64 u64) (left 5)))
          (when (> amt 0)
            (ledger.inc tally 1)
            (ledger.spend! spent secret)
            (ledger.commit! notes n))
          (unless (ledger.has? spent secret)
            (ledger.set limit 9))
          (let ((step1 (-> 10 (+ 1) (* 2)))
                (step2 (->> [1 2 3] (map (+ 1))))
                (a (match alt ((left x) x) ((right y) y)))
                (b (match choice (vote-phase.open 1) (vote-phase.closed 0)))
                (c (match opt ((some v) (zk.disclose v)) (none 0))))
            (+ (+ step1 (length step2)) (+ (+ a b) c)))))
    )
  "#;

  let module = loader.load_module_extended("shielded_vote.pact", src);

  // Full Pact typecheck must pass cleanly on the desugared IR!
  let tc = check_module(&module, &loader);
  assert!(
    tc.is_ok(),
    "extended contract failed typechecking: {:?}",
    tc.diagnostics
  );

  // parse_module_meta merges all ModuleExtended declarations automatically.
  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "unexpected meta diags: {meta_diags:?}");
  assert_eq!(meta.constructor.as_deref(), Some("init"));

  let cast = meta
    .functions
    .get("cast")
    .unwrap_or_else(|| panic!("missing cast meta"));
  assert!(cast.is_zk);
  assert!(cast.public_params.contains("choice"));
  assert!(cast.witness_params.contains("secret"));
  assert!(cast.witness_params.contains("amt"));
  assert_eq!(cast.field_bits.get("amt"), Some(&64));

  let init_meta = meta
    .functions
    .get("init")
    .unwrap_or_else(|| panic!("missing init meta"));
  assert_eq!(init_meta.field_bits.get("cap"), Some(&32));

  let note_meta = meta
    .schemas
    .get("note")
    .unwrap_or_else(|| panic!("missing note schema meta"));
  assert_eq!(note_meta.field_bits.get("amount"), Some(&64));
  assert_eq!(note_meta.field_bits.get("small"), Some(&8));

  assert_eq!(
    meta.tables.get("tally").map(|t| (t.role, t.adt)),
    Some((TableRole::Ledger, Some(TableAdt::Counter)))
  );
  assert_eq!(
    meta.tables.get("spent").map(|t| (t.role, t.adt)),
    Some((TableRole::Nullifier, Some(TableAdt::Set)))
  );
  assert_eq!(
    meta.tables.get("balances").map(|t| (t.role, t.adt)),
    Some((TableRole::Ledger, Some(TableAdt::Map)))
  );
  assert_eq!(
    meta.tables.get("notes").map(|t| (t.role, t.adt)),
    Some((TableRole::Private, Some(TableAdt::HistoricMerkleTree { depth: 20 })))
  );
  assert_eq!(
    meta.tables.get("phase").map(|t| (t.role, t.adt)),
    Some((TableRole::Ledger, Some(TableAdt::Cell)))
  );

  // Witness `amt` flowed into `(when (> amt 0) (ledger.inc tally 1) ...)` or
  // return; taint analysis must run cleanly and catch leaks when undisclosed.
  let leak_src = r"
    (module wit_leak GOV
      (defcap GOV () true)
      (defcircuit leak:u64 (pub_x:u64 (witness priv_y:u64))
        (+ pub_x priv_y))
    )
  ";
  let leak_mod = loader.load_module_extended("wit_leak.pact", leak_src);
  let (leak_meta, leak_meta_diags) = parse_module_meta(&leak_mod);
  assert!(leak_meta_diags.is_empty(), "{leak_meta_diags:?}");
  let taint_diags = analyze_taint(&leak_mod, &leak_meta, &midnight_profile());
  assert!(
    taint_diags
      .iter()
      .any(|d| d.code == DIAG_ZK_TAINT_LEAK && d.message.contains("priv_y")),
    "expected witness taint leak from defcircuit witness param: {taint_diags:?}"
  );
}

#[test]
fn validate_constructor_rules_and_own_public_key_auth_footgun() {
  let mut loader = TestLoader::with_zk();

  // 1. Constructor forbidding emit-event, @event cap, create-table, dynamic ModRef,
  //    zk.caller-contract, and warning on zk.witness.
  let bad_ctor_src = r#"
    (interface token-v1
      (defun ping:bool ()))
    (module bad_ctor GOV
      (defcap GOV () true)
      (defcap AUDIT (msg:string)
        @event
        true)
      (defschema row v:integer)
      (deftable tbl:{row})

      (definit (tok:module{token-v1} upgrade:string)
        (tok::ping)
        (emit-event (AUDIT "init"))
        (with-capability (AUDIT "init2") true)
        (create-table tbl)
        (let ((_ (zk.caller-contract))
              (w (zk.witness "seed")))
          (insert tbl "k" { "v": (zk.disclose w) })))
    )
  "#;
  let bad_ctor = loader.load_module_extended("bad_ctor.pact", bad_ctor_src);
  let (meta, meta_diags) = parse_module_meta(&bad_ctor);
  assert!(meta_diags.is_empty(), "{meta_diags:?}");

  let mid_diags = validate_module_for_target(&bad_ctor, &meta, &midnight_profile());
  for expected in [
    "dynamic `ModRef` call",
    "`emit-event` is not allowed inside constructor",
    "`@event` capability `AUDIT` cannot be acquired inside constructor",
    "`create-table` is not allowed inside constructor",
    "`zk.caller-contract` is not allowed inside constructor",
  ] {
    assert!(
      mid_diags
        .iter()
        .any(|d| d.severity == DiagnosticSeverity::Error && d.message.contains(expected)),
      "expected error containing `{expected}`, got: {mid_diags:?}"
    );
  }
  assert!(
    mid_diags
      .iter()
      .any(|d| { d.severity == DiagnosticSeverity::Warning && d.message.contains("`zk.witness` inside constructor") }),
    "expected warning for zk.witness inside constructor: {mid_diags:?}"
  );
  // `upgrade` parameter is NOT an error on Midnight, ONLY on Kadena / Kadena-ZK.
  assert!(
    !mid_diags.iter().any(|d| d.message.contains("parameter `upgrade`")),
    "unexpected upgrade param error on midnight: {mid_diags:?}"
  );

  let kda_diags = validate_module_for_target(&bad_ctor, &meta, &kadena_profile());
  assert!(
    kda_diags
      .iter()
      .any(|d| { d.severity == DiagnosticSeverity::Error && d.message.contains("parameter `upgrade`") }),
    "expected upgrade param error on kadena: {kda_diags:?}"
  );
  let kda_zk_diags = validate_module_for_target(&bad_ctor, &meta, &kadena_zk_profile());
  assert!(
    kda_zk_diags
      .iter()
      .any(|d| { d.severity == DiagnosticSeverity::Error && d.message.contains("parameter `upgrade`") }),
    "expected upgrade param error on kadena-zk: {kda_zk_diags:?}"
  );

  // 2. Constructor body taint analysis: undisclosed zk.witness -> public ledger write leaks.
  let ctor_taint_src = r#"
    (module ctor_taint GOV
      (defcap GOV () true)
      (defledger cfg:(cell u64))
      (definit ()
        (ledger.set cfg (zk.witness "secret_cfg")))
    )
  "#;
  let ctor_taint_mod = loader.load_module_extended("ctor_taint.pact", ctor_taint_src);
  let (ctor_taint_meta, _) = parse_module_meta(&ctor_taint_mod);
  let ctor_taint = analyze_taint(&ctor_taint_mod, &ctor_taint_meta, &midnight_profile());
  assert!(
    ctor_taint
      .iter()
      .any(|d| d.code == DIAG_ZK_TAINT_LEAK && d.message.contains("zk.witness('secret_cfg)")),
    "expected taint leak for undisclosed zk.witness in definit: {ctor_taint:?}"
  );
}

#[test]
fn validate_own_public_key_auth_footgun_on_midnight() {
  let mut loader = TestLoader::with_zk();
  let footgun_src = r#"
    (module auth_footgun GOV
      (defcap GOV () true)
      (defun bad-direct:bool (admin:string)
        (enforce (= (zk.own-public-key) admin) "not admin"))
      (defun bad-let:bool (admin:string)
        (let ((caller:string (zk.disclose (zk.own-public-key))))
          (enforce (= caller admin) "not admin")))
      (defun ok-ed25519:bool (msg:string sig:string pk:string)
        (let ((caller:string (zk.disclose (zk.own-public-key)))
              (digest:string (hash-keccak256 [msg caller])))
          (enforce (zk.verify-ed25519 digest sig pk) "bad sig")))
    )
  "#;
  let module = loader.load_module("auth_footgun.pact", footgun_src);
  let (meta, _) = parse_module_meta(&module);
  let midnight_diags = validate_module_for_target(&module, &meta, &midnight_profile());
  let warnings: Vec<_> = midnight_diags
    .iter()
    .filter(|d| d.severity == DiagnosticSeverity::Warning && d.message.contains("ownPublicKey()"))
    .collect();
  assert_eq!(
    warnings.len(),
    2,
    "expected exactly 2 own-public-key enforce warnings (direct + let, not verify-ed25519): {midnight_diags:?}"
  );
  // No warning on Kadena target.
  let kadena_diags = validate_module_for_target(&module, &meta, &kadena_profile());
  assert!(
    !kadena_diags.iter().any(|d| d.message.contains("ownPublicKey()")),
    "must not emit Midnight ownPublicKey warning on kadena: {kadena_diags:?}"
  );
}

#[test]
fn taint_enforce_returns_public_true_and_account_id_caller_contract_classification() {
  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module enforce_and_intrinsics GOV
      (defcap GOV () true)

      ;; `enforce` over a private condition only returns constant `true` on success;
      ;; it must NOT falsely taint the return value.
      (defun check-preimage:bool (expected:string)
        (enforce (= (zk.account-id (zk.witness "sk")) expected) "unauthorized"))

      ;; `zk.caller-contract` is an authenticated public value.
      (defun who-called:object ()
        (zk.caller-contract))

      ;; `zk.account-id` is taint-preserving: returning it directly leaks unless disclosed.
      (defun leak-account-id:string ()
        (zk.account-id (zk.witness "sk")))

      (defun ok-disclosed-account-id:string ()
        (zk.disclose (zk.account-id (zk.witness "sk"))))
    )
  "#;
  let module = loader.load_module("enforce_and_intrinsics.pact", src);
  let tc = check_module(&module, &loader);
  assert!(tc.is_ok(), "typecheck failed: {:?}", tc.diagnostics);

  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "{meta_diags:?}");

  let diags = analyze_taint(&module, &meta, &midnight_profile());
  assert!(
    !diags.iter().any(|d| d.message.contains("check-preimage")),
    "Form::Enforce must NOT falsely taint its constant `true` return value: {diags:?}"
  );
  assert!(
    !diags.iter().any(|d| d.message.contains("who-called")),
    "zk.caller-contract must be public: {diags:?}"
  );
  assert!(
    !diags.iter().any(|d| d.message.contains("ok-disclosed-account-id")),
    "disclosed zk.account-id must be clean: {diags:?}"
  );
  assert!(
    diags
      .iter()
      .any(|d| d.code == DIAG_ZK_TAINT_LEAK && d.message.contains("leak-account-id")),
    "undisclosed zk.account-id must preserve taint and leak: {diags:?}"
  );
}

#[test]
fn verify_secp256k1_and_polymorphic_zk_stdlib_typecheck_and_preserve_taint() {
  let profile = midnight_profile();
  assert!(
    profile.is_host_intrinsic("zk.verify-secp256k1"),
    "zk.verify-secp256k1 must be registered in ZK_HOST_INTRINSICS"
  );

  let mut loader = TestLoader::with_zk();
  let src = r#"
    (module secp_and_poly GOV
      @model [(target 'midnight)]
      (defcap GOV () true)

      (defun poly-hashes:bool (tag:string dob:integer salt:string root:string)
        (let ((leaf (zk.persistent-hash [tag dob salt]))
              (th (zk.transient-hash [tag dob]))
              (c1 (zk.commit 42 7))
              (c2 (zk.commit "val" "nonce")))
          (and (zk.merkle-member root leaf)
               (and (!= th "") (and (!= c1 0) (!= c2 ""))))))

      (defun ok-secp:bool (msg:string pk:string)
        (let ((sig:string (zk.witness "sig")))
          (zk.disclose (zk.verify-secp256k1 msg sig pk))))

      (defun leak-secp:bool (msg:string pk:string)
        (let ((sig:string (zk.witness "sig")))
          (zk.verify-secp256k1 msg sig pk)))
    )
  "#;
  let module = loader.load_module("secp_and_poly.pact", src);
  let tc = check_module(&module, &loader);
  assert!(tc.is_ok(), "typecheck failed: {:?}", tc.diagnostics);

  let (meta, meta_diags) = parse_module_meta(&module);
  assert!(meta_diags.is_empty(), "{meta_diags:?}");

  let diags = analyze_taint(&module, &meta, &profile);
  assert!(
    !diags.iter().any(|d| d.message.contains("ok-secp")),
    "disclosed zk.verify-secp256k1 must not leak: {diags:?}"
  );
  assert!(
    diags
      .iter()
      .any(|d| d.code == DIAG_ZK_TAINT_LEAK && d.message.contains("leak-secp")),
    "undisclosed zk.verify-secp256k1 must preserve taint and leak: {diags:?}"
  );
}

const RECURSIVE_SRC: &str = r"(module rec g
  (defcap g () true)
  (defun fact:integer (n:integer)
    (if (<= n 1) 1 (* n (fact (- n 1))))))";

fn recursive_module() -> Arc<Module> {
  let opts = LowerOptions {
    allow_recursion: true,
    ..LowerOptions::extended()
  };
  TestLoader::default().load_module_with("rec.pact", RECURSIVE_SRC, ParseOptions::extended(), opts)
}

#[test]
fn every_builtin_target_refuses_a_module_lowered_with_recursion() {
  let module = recursive_module();
  let (meta, _) = parse_module_meta(&module);
  for profile in TargetRegistry::with_builtins().profiles() {
    let diags = validate_module_for_target(&module, &meta, profile);
    assert!(
      diags
        .iter()
        .any(|d| d.code == DIAG_TARGET_INCOMPATIBLE && d.message.contains("recursive functions `fact`")),
      "{} accepted recursion: {diags:?}",
      profile.id
    );
  }
}

#[cfg(feature = "emit-kadena")]
#[test]
fn kadena_l1_emitter_refuses_recursion() {
  let module = recursive_module();
  let parsed = parse_with(RECURSIVE_SRC, Entry::Program, ParseOptions::extended());
  let Err(diags) = crate::emit_kadena::emit_kadena_module(RECURSIVE_SRC, &parsed, &module) else {
    panic!("the L1 emitter emitted a recursive module");
  };
  assert!(
    diags.iter().any(|d| d.message.contains("recursive functions `fact`")),
    "{diags:?}"
  );
}

fn kadena_refusals(file: &str, src: &str) -> Vec<String> {
  let module = TestLoader::default().load_module_extended(file, src);
  let (meta, _) = parse_module_meta(&module);
  let zk = validate_module_for_target(&module, &meta, &kadena_zk_profile());
  assert!(
    !zk.iter().any(|d| d.message.contains("which target")),
    "kadena-zk refused a proof construct: {zk:?}"
  );
  validate_module_for_target(&module, &meta, &kadena_profile())
    .into_iter()
    .filter(|d| d.severity == DiagnosticSeverity::Error && d.code == DIAG_TARGET_INCOMPATIBLE)
    .map(|d| d.message)
    .collect()
}

#[test]
fn kadena_refuses_witness_parameters() {
  let refused = kadena_refusals(
    "w.pact",
    r"(module w g
  (defcap g () true)
  (defcircuit open:integer (x:integer (witness secret:integer salt:integer))
    (+ x secret salt)))",
  );
  assert_eq!(
    refused,
    vec!["`open` has witness parameters `secret`, `salt`, which target `kadena` would make public".to_owned()]
  );
}

#[test]
fn kadena_keeps_a_defcircuit_without_witnesses() {
  let refused = kadena_refusals(
    "c.pact",
    r"(module c g
  (defcap g () true)
  (defcircuit double:integer (x:integer) (* 2 x)))",
  );
  assert_eq!(refused, Vec::<String>::new());
}

#[test]
fn kadena_refuses_private_tree_ledgers() {
  let refused = kadena_refusals(
    "p.pact",
    r"(module p g
  (defcap g () true)
  (defledger notes:(private-tree 8 bytes32)))",
  );
  assert_eq!(
    refused,
    vec!["ledger `notes` is a `private-tree`, which target `kadena` cannot represent".to_owned()]
  );
}

#[test]
fn kadena_refuses_merkle_tree_ledgers() {
  let refused = kadena_refusals(
    "m.pact",
    r"(module m g
  (defcap g () true)
  (defledger roots:(merkle-tree 8 bytes32))
  (defledger history:(historic-merkle-tree 8 bytes32)))",
  );
  assert_eq!(
    refused,
    vec![
      "ledger `history` is a `historic-merkle-tree`, which target `kadena` cannot represent".to_owned(),
      "ledger `roots` is a `merkle-tree`, which target `kadena` cannot represent".to_owned(),
    ]
  );
}

#[test]
fn kadena_refuses_the_field_type_wherever_it_is_written() {
  let refused = kadena_refusals(
    "f.pact",
    r"(module f g
  (defcap g () true)
  (defschema point x:field)
  (defconst ZERO:field 0)
  (defun add:field (a:field b:integer)
    (let ((c:field (+ a b))) c))
  (defun each:[integer] (xs:[integer])
    (map (lambda (x:field) x) xs)))",
  );
  assert_eq!(
    refused,
    vec![
      "parameter `a` of `add` has type `field`, which target `kadena` does not support".to_owned(),
      "the result of `add` has type `field`, which target `kadena` does not support".to_owned(),
      "field `x` of schema `point` has type `field`, which target `kadena` does not support".to_owned(),
      "`ZERO` has type `field`, which target `kadena` does not support".to_owned(),
      "`c` has type `field`, which target `kadena` does not support".to_owned(),
      "`x` has type `field`, which target `kadena` does not support".to_owned(),
    ]
  );
}

#[test]
fn kadena_refuses_the_jubjub_point_type() {
  let refused = kadena_refusals(
    "j.pact",
    r"(module j g
  (defcap g () true)
  (defledger keys:(map bytes32 jubjub-point))
  (defun first:jubjub-point (ps:(vec 2 jubjub-point)) (at 0 ps)))",
  );
  assert_eq!(
    refused,
    vec![
      "parameter `ps` of `first` has type `jubjub-point`, which target `kadena` does not support".to_owned(),
      "the result of `first` has type `jubjub-point`, which target `kadena` does not support".to_owned(),
      "ledger `keys` has type `jubjub-point`, which target `kadena` does not support".to_owned(),
    ]
  );
}

/// Lowers every top-level form of the extended program `src` and returns
/// the errors `profile`'s target check reports for its interfaces and other
/// forms.
fn form_refusals(src: &str, profile: &crate::profile::TargetProfile) -> Vec<String> {
  let parsed = parse_with(src, Entry::Program, ParseOptions::extended());
  if let Some(err) = parsed.consensus_error() {
    panic!("syntax error: {}", err.message(src, &parsed.tokens));
  }
  let lines = LineIndex::new(src);
  let source_name = SourceName::new("forms.pact");
  let source = SourceText {
    name: &source_name,
    text: src,
    lines: &lines,
  };
  let mut loader = TestLoader::default();
  let mut refused = Vec::new();
  for item in SourceFile::new(src, &parsed).items() {
    let lowered = match lower_with(item, source, &mut loader, LowerOptions::extended()) {
      Ok(l) => l,
      Err(err) => panic!("lowering error: {err}"),
    };
    let span = Span::default();
    let diags = match &lowered.top_level {
      TopLevel::Interface(i) => crate::check_target(crate::TargetItem::Interface(i), profile),
      TopLevel::Module(_) | TopLevel::Use(_) => Vec::new(),
      _ => crate::check_target(crate::TargetItem::Form(&lowered.extended, &span), profile),
    };
    refused.extend(
      diags
        .into_iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .map(|d| d.message),
    );
  }
  refused
}

#[test]
fn kadena_refuses_proof_only_types_in_interfaces_and_top_level_forms() {
  const SRC: &str = r"(interface points
  (defschema point x:field)
  (defconst ORDER:field 7)
  (defun add:field (a:field b:integer))
  (defcap SIGNED (k:jubjub-point))
  (defpact settle (amount:u64)))
(let ((x:field 1)) x)";
  assert!(
    form_refusals(SRC, &kadena_zk_profile()).is_empty(),
    "kadena-zk refused a proof type"
  );
  assert_eq!(
    form_refusals(SRC, &kadena_profile()),
    vec![
      "parameter `k` of `SIGNED` has type `jubjub-point`, which target `kadena` does not support".to_owned(),
      "parameter `a` of `add` has type `field`, which target `kadena` does not support".to_owned(),
      "the result of `add` has type `field`, which target `kadena` does not support".to_owned(),
      "field `x` of schema `point` has type `field`, which target `kadena` does not support".to_owned(),
      "`ORDER` has type `field`, which target `kadena` does not support".to_owned(),
      "`x` has type `field`, which target `kadena` does not support".to_owned(),
    ]
  );
}

#[cfg(feature = "emit-kadena")]
#[test]
fn kadena_l1_emitter_refuses_what_validation_refuses() {
  const SRC: &str = r"(module w g
  (defcap g () true)
  (defcircuit open:integer (x:integer (witness secret:integer))
    (+ x secret)))";
  let module = TestLoader::default().load_module_extended("w.pact", SRC);
  let parsed = parse_with(SRC, Entry::Program, ParseOptions::extended());
  let Err(diags) = crate::emit_kadena::emit_kadena_module(SRC, &parsed, &module) else {
    panic!("the L1 emitter emitted witness parameters");
  };
  assert!(
    diags.iter().any(|d| d.message.contains("witness parameters `secret`")),
    "{diags:?}"
  );
}

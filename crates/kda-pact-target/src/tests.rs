//! Comprehensive unit tests for `kda-pact-target`.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_ir::{DefKind, LowerEnv, LowerError, Module, ModuleData, SourceName, SourceText, Span, TopLevel, lower};
use kda_pact_syntax::ast::{Item, SourceFile};
use kda_pact_syntax::{Entry, LineIndex, parse};
use kda_pact_typecheck::{ModuleSource, check_module};
use kda_pact_value::{FullyQualifiedName, Hash, ModuleName, NamespaceName, Text};

use crate::meta::{TableAdt, TableRole, ZkSystem, is_target_directive, parse_module_meta, validate_module_for_target};
use crate::profile::{
  CurveKind, DIAG_TARGET_INCOMPATIBLE, DIAG_ZK_META_SYNTAX, DIAG_ZK_TAINT_LEAK, NumericModel, StorageModel, TargetId,
  TargetRegistry, kadena_profile, kadena_zk_profile, midnight_profile, zk_circuit_profile,
};
use crate::stdlib::{ZK_MODULE_NAME, ZK_MODULE_SOURCE, ZK_VIRTUAL_URI, module_needs_zk_stdlib, module_uses_zk};
use crate::taint::analyze_taint;

#[derive(Default)]
struct TestLoader {
  modules: BTreeMap<ModuleName, ModuleData>,
  top: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
}

impl TestLoader {
  fn load_module(&mut self, file: &str, text: &str) -> Arc<Module> {
    let parsed = parse(text, Entry::Program);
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
          let lowered = match lower(item, source, self) {
            Ok(l) => l,
            Err(err) => panic!("lowering error in {file}: {err}"),
          };
          if let TopLevel::Module(m) = lowered.top_level {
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
}

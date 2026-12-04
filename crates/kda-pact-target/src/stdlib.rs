//! Virtual `zk` standard library module and detection helpers.
//!
//! `ZK_MODULE_SOURCE` is a valid Pact 5.4.1 module that parses, lowers,
//! typechecks, and executes cleanly on standard Kadena L1 (providing a runtime
//! shim over `read-msg` and `hash-poseidon`) while serving as the canonical
//! intrinsic namespace for ZK target backends (`kadena-zk`, `midnight`,
//! `zk-circuit`).

use kda_pact_ir::{Body, ConstValue, Def, Expr, ExprId, Module, Name, NameKind, Step};
use kda_pact_value::ModuleName;

use crate::meta::ModuleMeta;
use crate::profile::TargetProfile;

/// Canonical name of the virtual ZK standard library module.
pub const ZK_MODULE_NAME: &str = "zk";

/// Virtual document URI used by the LSP, REPL, and toolchain when loading the
/// built-in `zk` module.
pub const ZK_VIRTUAL_URI: &str = "pact-std:///zk.pact";

/// Valid Pact 5.4.1 source for the virtual `zk` module.
pub const ZK_MODULE_SOURCE: &str = r#"(module zk GOVERNANCE
  @doc "Standard library of zero-knowledge primitives for Pact target backends and Kadena L1."

  (defcap GOVERNANCE () true)

  (defun witness (name:string)
    @doc "Read a private witness value by name. On Kadena L1, reads from transaction env-data."
    (read-msg name))

  (defun disclose (x)
    @doc "Explicitly declassify a private value before flowing it to public state or outputs."
    x)

  (defun checkpoint:bool ()
    @doc "Mark an explicit ZK circuit checkpoint boundary."
    true)

  (defun commit (value nonce)
    @doc "Compute a hiding commitment over value and nonce. Uses Poseidon for integers and hash otherwise."
    (if (= (typeof value) "integer")
      (if (= (typeof nonce) "integer")
        (hash-poseidon value nonce)
        (hash [value nonce]))
      (hash [value nonce])))

  (defun persistent-hash (items:list)
    @doc "Compute a domain-separated persistent hash over a list of elements."
    (if (and (> (length items) 0) (= (typeof (at 0 items)) "integer"))
      (fold (lambda (acc:integer x:integer) (hash-poseidon acc x)) 0 items)
      (hash items)))

  (defun transient-hash (items:list)
    @doc "Compute a domain-separated transient hash over a list of elements."
    (if (and (> (length items) 0) (= (typeof (at 0 items)) "integer"))
      (fold (lambda (acc:integer x:integer) (hash-poseidon acc x)) 1 items)
      (hash items)))

  (defschema merkle-step
    @doc "Single sibling step in a binary Poseidon Merkle inclusion path."
    sibling:integer
    is-right:bool)

  (defun merkle-member:bool (root leaf)
    @doc "Verify binary Merkle inclusion of leaf under root using 'merkle-path' steps from env-data."
    (if (= (typeof root) "integer")
      (if (= (typeof leaf) "integer")
        (let ((path:[object{merkle-step}] (read-msg "merkle-path")))
          (= (fold
               (lambda (acc:integer entry:object{merkle-step})
                 (bind entry { "sibling" := sib, "is-right" := is-right }
                   (if is-right
                     (hash-poseidon sib acc)
                     (hash-poseidon acc sib))))
               leaf
               path)
             root))
        false)
      (= root (hash [leaf]))))

  (defun own-public-key:string ()
    @doc "Read the caller's coin public key witness. On Kadena L1, reads 'zk-caller' from transaction env-data."
    (read-string "zk-caller"))

  (defun verify-ed25519:bool (msg:string sig:string pk:string)
    @doc "Verify an Ed25519 signature over msg under pk. On Kadena L1, returns true as a runtime shim."
    true)

  (defun verify-p256:bool (msg:string sig:string pk:string)
    @doc "Verify a secp256r1 (P-256) ECDSA signature over msg under pk. On Kadena L1, returns true as a runtime shim."
    true)

  (defun verify-secp256k1:bool (msg:string sig:string pubkey:string)
    @doc "Verify a secp256k1 ECDSA signature over msg under pubkey. On Kadena L1, validates non-empty inputs as a runtime shim."
    (and (> (length msg) 0) (and (> (length sig) 0) (> (length pubkey) 0))))

  (defun hash-to-curve:integer (x:integer)
    @doc "Hash a field element onto the embedded curve. On Kadena L1, falls back to Poseidon."
    (hash-poseidon x))

  (defun account-id:string (sk:string)
    @doc "Compute a deterministic account identifier from a secret key. On Midnight, lowers to persistentHash([sk])."
    (hash sk))

  (defun caller-contract:object ()
    @doc "Read the authenticated cross-contract caller (Maybe<Either<ContractAddress, UserAddress>> on Midnight)."
    { "is-some": false, "value": "" })
)
"#;

/// Whether Pact `source` names the `zk` module, as `zk.<member>` or
/// `(use zk ...)`, outside comments and strings.
#[must_use]
pub fn module_uses_zk(source: &str) -> bool {
  let (tokens, _) = kda_pact_syntax::lex(source);
  tokens.references_module(source, ZK_MODULE_NAME)
}

#[must_use]
pub fn is_zk_module(module: &ModuleName) -> bool {
  module.namespace.is_none() && module.name.as_ref() == ZK_MODULE_NAME
}

fn body_references_zk(body: &Body) -> bool {
  for raw in 0..body.len() {
    let Ok(idx) = u32::try_from(raw) else {
      break;
    };
    if let Expr::Var(Name {
      kind: NameKind::TopLevel(module, _),
      ..
    }) = body.expr(ExprId(idx))
      && is_zk_module(module)
    {
      return true;
    }
  }
  false
}

/// Returns `true` if `module` imports or calls `zk.*` or requires the virtual
/// `zk` standard library under `meta` and `profile`.
#[must_use]
pub fn module_needs_zk_stdlib(module: &Module, meta: &ModuleMeta, profile: &TargetProfile) -> bool {
  if module.imports.iter().any(|imp| is_zk_module(&imp.module)) {
    return true;
  }

  for def in &module.defs {
    let refs_zk = match def {
      Def::Defun(d) => body_references_zk(&d.body),
      Def::Cap(c) => body_references_zk(&c.body),
      Def::Const(c) => matches!(&c.value, ConstValue::Term(b) if body_references_zk(b)),
      Def::Pact(p) => p.steps.iter().any(|step| match step {
        Step::Plain(b) => body_references_zk(b),
        Step::WithRollback(b, r) => body_references_zk(b) || body_references_zk(r),
        Step::LegacyEntity { entity, body } => body_references_zk(entity) || body_references_zk(body),
        Step::LegacyEntityWithRollback { entity, body, rollback } => {
          body_references_zk(entity) || body_references_zk(body) || body_references_zk(rollback)
        },
      }),
      Def::Schema(_) | Def::Table(_) => false,
    };
    if refs_zk {
      return true;
    }
  }

  profile.privacy_taint && meta.has_zk_annotations()
}

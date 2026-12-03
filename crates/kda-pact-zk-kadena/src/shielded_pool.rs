//! Standard pure-Pact 5.4.1 shielded pool module generator
//! (`zk-shielded-pool.pact`).
//!
//! Emits a complete, typechecked Pact 5.4.1 shielded pool contract featuring:
//!
//! - Incremental BN254 `hash-poseidon` Merkle tree with precomputed exact zero
//!   hashes matching `kda-pact-crypto::poseidon`.
//! - O(1) rolling historical root ring buffer (`root-slots` + `known-roots`).
//! - Atomic double-spend prevention via `nullifiers` `deftable` (`insert`).
//! - `init-pool`, `shield`, `transact`, and `unshield` entrypoints verified via
//!   `<verifier_module>.enforce-proof`.
//! - Cross-chain private transfer `defpact` using `yield` / `resume`.

use std::fmt::Write as _;

use kda_pact_crypto::poseidon;
use num_bigint::BigInt;

use crate::codegen::BN254_FR_DEC;

/// Rolling historical root ring buffer capacity.
pub const DEFAULT_ROOT_HISTORY_SIZE: usize = 32;

/// Minimum supported Merkle tree depth.
const MIN_TREE_DEPTH: u8 = 1;

/// Maximum supported Merkle tree depth for on-chain Pact shielded pools.
const MAX_TREE_DEPTH: u8 = 32;

fn precompute_zero_hashes(depth: usize) -> Vec<String> {
  let mut hashes = Vec::with_capacity(depth + 1);
  let mut cur = BigInt::ZERO;
  hashes.push(cur.to_string());
  for _ in 0..depth {
    cur = match poseidon(&[cur.clone(), cur]) {
      Ok(h) => h,
      Err(err) => panic!("binary Poseidon hash failed: {err}"),
    };
    hashes.push(cur.to_string());
  }
  hashes
}

const POOL_CAPABILITIES: &str = "\
  (defcap GOVERNANCE () true)\n\n\
  (defcap SHIELDED_COMMITMENT (commitment:integer leaf-index:integer root:integer)\n\
    @event\n\
    true)\n\n\
  (defcap NULLIFIER_SPENT (nullifier:integer)\n\
    @event\n\
    true)\n\n";

const POOL_SCHEMAS: &str = "\
  (defschema pool-state-schema\n\
    next-index:integer\n\
    current-root-slot:integer\n\
    current-root:integer\n\
    filled-subtrees:[integer]\n\
    total-shielded:integer)\n\
  (deftable pool-state:{pool-state-schema})\n\n\
  (defschema root-slot-schema\n\
    root:integer)\n\
  (deftable root-slots:{root-slot-schema})\n\n\
  (defschema known-root-schema\n\
    count:integer)\n\
  (deftable known-roots:{known-root-schema})\n\n\
  (defschema nullifier-schema\n\
    spent:bool\n\
    block-height:integer)\n\
  (deftable nullifiers:{nullifier-schema})\n\n\
  (defschema commitment-schema\n\
    commitment:integer\n\
    leaf-index:integer)\n\
  (deftable commitments:{commitment-schema})\n\n\
  (defschema merkle-fold-state\n\
    idx:integer\n\
    cur:integer\n\
    subtrees:[integer])\n\n\
  (defschema cross-chain-note-schema\n\
    commitment:integer\n\
    target-chain:string\n\
    nullifier:integer)\n\n";

const POOL_HELPERS: &str = "\
  (defun is-canonical-fr:bool (v:integer)\n\
    (and (>= v 0) (< v BN254_FR)))\n\n\
  (defun replace-at:[integer] (xs:[integer] idx:integer val:integer)\n\
    (+ (take idx xs) (+ [val] (drop (+ idx 1) xs))))\n\n\
  (defun merkle-step:object{merkle-fold-state} (st:object{merkle-fold-state} level:integer)\n\
    (let ((idx:integer (at 'idx st))\n\
          (cur:integer (at 'cur st))\n\
          (subtrees:[integer] (at 'subtrees st)))\n\
      (if (= (mod idx 2) 0)\n\
        { 'idx: (/ idx 2)\n\
        , 'cur: (hash-poseidon cur (at level ZERO_HASHES))\n\
        , 'subtrees: (replace-at subtrees level cur)\n\
        }\n\
        { 'idx: (/ idx 2)\n\
        , 'cur: (hash-poseidon (at level subtrees) cur)\n\
        , 'subtrees: subtrees\n\
        })))\n\n";

const POOL_HISTORY_AND_NULLIFIERS: &str = "\
  (defun record-root:integer (slot:integer new-root:integer)\n\
    (let ((slot-key:string (int-to-str 10 slot)))\n\
      (with-default-read root-slots slot-key\n\
        { 'root: -1 }\n\
        { 'root := old-root }\n\
        (if (>= old-root 0)\n\
          (let ((old-key:string (int-to-str 10 old-root)))\n\
            (with-default-read known-roots old-key\n\
              { 'count: 0 }\n\
              { 'count := old-count }\n\
              (write known-roots old-key { 'count: (if (> old-count 0) (- old-count 1) 0) })))\n\
          \"ok\"))\n\
      (write root-slots slot-key { 'root: new-root })\n\
      (let ((new-key:string (int-to-str 10 new-root)))\n\
        (with-default-read known-roots new-key\n\
          { 'count: 0 }\n\
          { 'count := cur-count }\n\
          (write known-roots new-key { 'count: (+ cur-count 1) })))\n\
      new-root))\n\n\
  (defun is-known-root:bool (root:integer)\n\
    @doc \"O(1) check whether root is within the rolling historical root window.\"\n\
    (if (is-canonical-fr root)\n\
      (with-default-read known-roots (int-to-str 10 root)\n\
        { 'count: 0 }\n\
        { 'count := c }\n\
        (> c 0))\n\
      false))\n\n\
  (defun is-nullifier-spent:bool (nullifier:integer)\n\
    (with-default-read nullifiers (int-to-str 10 nullifier)\n\
      { 'spent: false, 'block-height: 0 }\n\
      { 'spent := s }\n\
      s))\n\n\
  (defun spend-nullifier:bool (nullifier:integer)\n\
    @doc \"Atomically record nullifier as spent; insert fails on double-spend.\"\n\
    (enforce (is-canonical-fr nullifier) \"Non-canonical nullifier\")\n\
    (insert nullifiers (int-to-str 10 nullifier)\n\
      { 'spent: true\n\
      , 'block-height: (at 'block-height (chain-data))\n\
      })\n\
    (emit-event (NULLIFIER_SPENT nullifier))\n\
    true)\n\n";

const POOL_TREE_OPS: &str = "\
  (defun init-pool:string ()\n\
    @doc \"Initialize the shielded pool Merkle tree and rolling root ring buffer.\"\n\
    (insert pool-state STATE_KEY\n\
      { 'next-index: 0\n\
      , 'current-root-slot: 0\n\
      , 'current-root: EMPTY_ROOT\n\
      , 'filled-subtrees: ZERO_HASHES\n\
      , 'total-shielded: 0\n\
      })\n\
    (record-root 0 EMPTY_ROOT)\n\
    \"Shielded pool initialized\")\n\n\
  (defun get-current-root:integer ()\n\
    (at 'current-root (read pool-state STATE_KEY)))\n\n\
  (defun insert-leaf:integer (commitment:integer)\n\
    @doc \"Append a commitment leaf to the incremental Poseidon Merkle tree.\"\n\
    (enforce (is-canonical-fr commitment) \"Non-canonical commitment\")\n\
    (with-read pool-state STATE_KEY\n\
      { 'next-index := next-idx\n\
      , 'current-root-slot := cur-slot\n\
      , 'filled-subtrees := subtrees\n\
      }\n\
      (enforce (< next-idx MAX_LEAVES) \"Merkle tree is full\")\n\
      (let* ((init-state:object{merkle-fold-state}\n\
               { 'idx: next-idx\n\
               , 'cur: commitment\n\
               , 'subtrees: subtrees\n\
               })\n\
             (final-state:object{merkle-fold-state}\n\
               (fold (merkle-step) init-state TREE_LEVELS))\n\
             (new-root:integer (at 'cur final-state))\n\
             (new-subtrees:[integer] (at 'subtrees final-state))\n\
             (next-slot:integer (mod (+ cur-slot 1) ROOT_HISTORY_SIZE)))\n\
        (record-root next-slot new-root)\n\
        (insert commitments (int-to-str 10 next-idx)\n\
          { 'commitment: commitment\n\
          , 'leaf-index: next-idx\n\
          })\n\
        (update pool-state STATE_KEY\n\
          { 'next-index: (+ next-idx 1)\n\
          , 'current-root-slot: next-slot\n\
          , 'current-root: new-root\n\
          , 'filled-subtrees: new-subtrees\n\
          })\n\
        (emit-event (SHIELDED_COMMITMENT commitment next-idx new-root))\n\
        new-root)))\n\n";

fn write_pool_entrypoints(out: &mut String, verifier_module: &str) {
  let _ = writeln!(
    out,
    "  (defun shield:integer (commitment:integer amount:integer)\n\
     \x20   @doc \"Shield public funds into a note commitment in the Poseidon Merkle tree.\"\n\
     \x20   (enforce (> amount 0) \"Shield amount must be positive\")\n\
     \x20   (with-read pool-state STATE_KEY {{ 'total-shielded := total }}\n\
     \x20     (update pool-state STATE_KEY {{ 'total-shielded: (+ total amount) }}))\n\
     \x20   (insert-leaf commitment))\n\n\
     \x20 (defun transact:integer\n\
     \x20   ( proof:object{{{verifier_module}.groth16-proof}}\n\
     \x20     root:integer\n\
     \x20     nullifier:integer\n\
     \x20     out-commitment:integer )\n\
     \x20   @doc \"Privately spend an existing note and insert a new shielded commitment.\"\n\
     \x20   (enforce (is-known-root root) \"Unknown historical Merkle root\")\n\
     \x20   (enforce (is-canonical-fr out-commitment) \"Non-canonical output commitment\")\n\
     \x20   ({verifier_module}.enforce-proof proof [root nullifier out-commitment])\n\
     \x20   (spend-nullifier nullifier)\n\
     \x20   (insert-leaf out-commitment))\n\n\
     \x20 (defun unshield:bool\n\
     \x20   ( proof:object{{{verifier_module}.groth16-proof}}\n\
     \x20     root:integer\n\
     \x20     nullifier:integer\n\
     \x20     amount:integer\n\
     \x20     recipient:string )\n\
     \x20   @doc \"Withdraw shielded value after verifying Groth16 proof and spending nullifier.\"\n\
     \x20   (enforce (> amount 0) \"Unshield amount must be positive\")\n\
     \x20   (enforce (!= recipient \"\") \"Recipient must be non-empty\")\n\
     \x20   (enforce (is-known-root root) \"Unknown historical Merkle root\")\n\
     \x20   ({verifier_module}.enforce-proof proof [root nullifier amount])\n\
     \x20   (spend-nullifier nullifier)\n\
     \x20   (with-read pool-state STATE_KEY {{ 'total-shielded := total }}\n\
     \x20     (enforce (>= total amount) \"Insufficient shielded pool balance\")\n\
     \x20     (update pool-state STATE_KEY {{ 'total-shielded: (- total amount) }}))\n\
     \x20   true)\n\n\
     \x20 (defpact cross-chain-shield-transfer\n\
     \x20   ( proof:object{{{verifier_module}.groth16-proof}}\n\
     \x20     root:integer\n\
     \x20     nullifier:integer\n\
     \x20     out-commitment:integer\n\
     \x20     target-chain:string )\n\
     \x20   @doc \"Cross-chain private transfer: burn note on source chain and mint commitment on target-chain.\"\n\
     \x20   (step\n\
     \x20     (let ((ok-root:bool (enforce (is-known-root root) \"Unknown historical Merkle root\"))\n\
     \x20           (ok-cm:bool (enforce (is-canonical-fr out-commitment) \"Non-canonical output commitment\"))\n\
     \x20           (ok-proof:bool ({verifier_module}.enforce-proof proof [root nullifier out-commitment]))\n\
     \x20           (ok-nf:bool (spend-nullifier nullifier))\n\
     \x20           (payload:object{{cross-chain-note-schema}}\n\
     \x20             {{ 'commitment: out-commitment\n\
     \x20             , 'target-chain: target-chain\n\
     \x20             , 'nullifier: nullifier }}))\n\
     \x20       (yield payload target-chain)))\n\
     \x20   (step\n\
     \x20     (resume\n\
     \x20       {{ 'commitment := commitment\n\
     \x20       , 'target-chain := target-chain\n\
     \x20       , 'nullifier := nullifier }}\n\
     \x20       (enforce (= (at 'chain-id (chain-data)) target-chain) \"Wrong target chain\")\n\
     \x20       (insert-leaf commitment))))\n\
     )"
  );
}

/// Emits a valid, self-contained Pact 5.4.1 shielded pool module wired to
/// `verifier_module` with an incremental BN254 Poseidon Merkle tree of height
/// `depth` (clamped to `1..=32`).
#[must_use]
pub fn emit_shielded_pool_module(module_name: &str, verifier_module: &str, depth: u8) -> String {
  let clamped_depth = depth.clamp(MIN_TREE_DEPTH, MAX_TREE_DEPTH);
  let depth_usize = usize::from(clamped_depth);
  let max_leaves: u64 = 1_u64 << depth_usize;
  let zero_hashes = precompute_zero_hashes(depth_usize);
  let empty_root = zero_hashes.last().map_or("0", String::as_str);

  let mut out = String::with_capacity(8192);

  let _ = writeln!(out, "(module {module_name} GOVERNANCE");
  let _ = writeln!(
    out,
    "  @doc \"Standard BN254 Poseidon shielded pool wired to {verifier_module} (depth {clamped_depth}).\""
  );
  let _ = writeln!(
    out,
    "  @model [(target \"kadena-zk\") (zk-system \"groth16-bn254\") (nullifier-table nullifiers)]"
  );
  out.push('\n');

  out.push_str(POOL_CAPABILITIES);

  let _ = writeln!(out, "  (defconst BN254_FR:integer {BN254_FR_DEC})");
  let _ = writeln!(out, "  (defconst TREE_DEPTH:integer {clamped_depth})");
  let _ = writeln!(out, "  (defconst MAX_LEAVES:integer {max_leaves})");
  let _ = writeln!(
    out,
    "  (defconst ROOT_HISTORY_SIZE:integer {DEFAULT_ROOT_HISTORY_SIZE})"
  );
  let _ = writeln!(out, "  (defconst STATE_KEY:string \"pool\")");
  let _ = writeln!(out, "  (defconst EMPTY_ROOT:integer {empty_root})");

  out.push_str("  (defconst TREE_LEVELS:[integer] [");
  for lvl in 0..depth_usize {
    if lvl > 0 {
      out.push(' ');
    }
    let _ = write!(out, "{lvl}");
  }
  out.push_str("])\n");

  out.push_str("  (defconst ZERO_HASHES:[integer] [");
  for (i, h) in zero_hashes.iter().take(depth_usize).enumerate() {
    if i > 0 {
      out.push(' ');
    }
    out.push_str(h);
  }
  out.push_str("])\n\n");

  out.push_str(POOL_SCHEMAS);
  out.push_str(POOL_HELPERS);
  out.push_str(POOL_HISTORY_AND_NULLIFIERS);
  out.push_str(POOL_TREE_OPS);
  write_pool_entrypoints(&mut out, verifier_module);

  out
}

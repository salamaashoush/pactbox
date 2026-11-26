# kadena-rs

Rust reimplementation of Pact, and later Chainweb. Read
`docs/architecture.md` first.

- Parity is about observable behaviour, never about structure. Design each
  stage the way a Rust compiler would; do not port the Haskell data
  structures or passes. Where the reference has an observable quirk,
  reproduce it at the one place it surfaces, pin it with a test, and list it
  in `docs/architecture.md`.
- One implementation per concern. No second parser, no parse tables, no
  shadow implementation kept to produce reference output: a stage carries
  the reference's observable details itself (the parser's failure sites
  carry the reference's expected-token sets), and the conformance tool
  checks them against the reference binary.
- Reference sources live in `../kadena-refs` (pact-5, pact, chainweb-node,
  happy, pact-corpus). Clone Kadena repositories from `kda-community`: the
  `kadena-io` originals are archived. Only repositories with no
  `kda-community` copy (pact-corpus, pact-fv) come from `kadena-io`.
  The reference binary is
  `../kadena-refs/bin/pact-5.4.1/pact` (needs `brew install mpfr`).
- `just ready` is the gate. `just conformance` runs the differential tests
  against the reference binary.
- No `HashMap` iteration, floats, or platform-sized integers on a consensus
  path.

## Where things live

Each concern has one home. Search here before writing a helper; extend the
owner rather than adding a copy.

- Hashing (Blake2b-256, `PactHash` text form), base64/base64url, base16,
  signatures, keccak, poseidon, pairing, WebAuthn: `kda-pact-crypto`. No
  other crate depends on `blake2`, `base64`, `sha*` or `ed25519` directly.
- Integers, decimals, rounding: `kda-pact-num`.
- Values, names, guards, types; their equality, ordering, rendering
  (REPL/`show`/`format`, and Haskell's `show` of reference types for error
  text), JSON, time, principals, keyset helpers, and the CBOR storage codec
  (`cbor` module: encode and decode together): `kda-pact-value`.
- Lexing, parsing, syntax tree, syntax errors, and GHC's `Data.Char`
  predicates (`chars`: `is_space`, `is_letter`, `is_alpha_num`), which
  differ from Rust's `char` methods: `kda-pact-syntax`.
- IR, lowering, name resolution, module hash, desugar errors, and the
  256-character bounded error text helper every error type uses:
  `kda-pact-ir`.
- Storage trait, in-memory backend, stored-record codecs and the tx-log
  hash: `kda-pact-db`; SQLite: `kda-pact-db-sqlite`.
- Commands, request YAML, request-API bodies and command results:
  `kda-pact-api`.
- Type checking: `kda-pact-typecheck`. Formatting: `kda-pact-fmt`.
- Formal verification (`@model` properties, SMT encoding, solver
  processes, counterexample replay): `kda-pact-verify`.
- Evaluation, natives, gas, capabilities, defpacts, runtime errors:
  `kda-pact-vm`. REPL-only natives are host natives in the REPL crate.
- Local multi-chain network (Chainweb's Merkle log, headers, payloads,
  chain graphs, SPV proofs): `kda-pact-network`, which moves into the
  Chainweb crates when they exist.
- Differential tests against the reference binary: `kda-pact-conformance`.

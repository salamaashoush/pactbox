---
title: Testing Contracts (.repl & JS)
description: Write fast native .repl unit tests with pact test (watch, filter, coverage, gas reports, JUnit) and full-stack TypeScript integration tests with @pact-toolbox/vitest and @pact-toolbox/rstest.
---

# Testing Contracts (`.repl` & JS)

A reliable Pact project tests at **two complementary layers**:

1. **Native `.repl` tests (`pact test --repl`)**: Run directly inside the Rust VM in single-digit milliseconds. Ideal for exhaustive contract logic, capability boundaries, failure messages, multi-chain SPV flows, gas profiling, and LCOV line/branch coverage.
2. **TypeScript integration tests (`pact test --js` via Vitest or Rstest)**: Run your real generated TypeScript client (`src/pact/`) against a real, forked local Chainweb network with HTTP endpoints, real Ed25519/SLH-DSA signing, instant snapshots, and block-clock time travel.

`pact test` discovers and runs **both** layers automatically when `[test]` is configured in `pact.toml`.

## Layer 1: Native `.repl` Testing

In `pact test`, each `.repl` file executes in its own isolated session in parallel across CPU cores. Named `(begin-tx "...")` blocks become test suites, and every top-level expectation (`expect`, `expect-failure`, `expect-that`, `expect-emitted`) becomes an individual test case.

### Core `.repl` Testing Primitives

| Primitive | Purpose |
| --- | --- |
| `(begin-tx "name")` / `(commit-tx)` / `(rollback-tx)` | Start a named transaction suite, persist its writes, or discard them (great for negative/unauthorized test cases). |
| `(env-data { ... })` | Set transaction message data (`read-keyset`, `read-msg`, `read-decimal`, `read-integer`). |
| `(env-keys ["..."])` | Set unscoped signer public keys (commonly used for module deployment and keyset admin). |
| `(env-sigs [{ "key": "...", "caps": [(CAP ...)] }])` | Set capability-scoped signers — mirrors real production wallet signing. |
| `(env-chain-data { "chain-id": "0", "block-time": ..., "block-height": ... })` | Control chain metadata (`(chain-data)`). |
| `(expect "desc" expected expr)` | Assert exact value equality. |
| `(expect-failure "desc" "substring" expr)` | Assert that `expr` fails with an error containing `"substring"` (or omit the substring to match any failure). |
| `(expect-that "desc" predicate expr)` | Assert `(predicate result)` evaluates to `true`. |
| `(expect-emitted "desc" "mod.EVENT" [args...])` | `kadena-rs` host extension: assert a matching `@event` was emitted without brittle module-hash comparisons. |

### Walkthrough: A Real `.repl` Test Suite

Here is an excerpt from the `todo` starter's `pact/<name>.repl` showing setup, capability-scoped happy paths, event checks, and rollback isolation for unauthorized callers:

```pact
(env-data
  { "admin": { "keys": ["admin-key"], "pred": "keys-all" }
  , "upgrade": false })
(env-keys ["admin-key"])

(begin-tx "Deploy todos")
(define-namespace "todos" (read-keyset "admin") (read-keyset "admin"))
(namespace "todos")
(define-keyset "todos.admin" (read-keyset "admin"))
(load "todos.pact")
(commit-tx)

(env-data
  { "alice": { "keys": ["a11ce00000000000000000000000000000000000000000000000000000000000"], "pred": "keys-all" }
  , "bob":   { "keys": ["b0b0000000000000000000000000000000000000000000000000000000000000"], "pred": "keys-all" } })

(begin-tx "Alice creates todos")
(use todos.todos)
(env-sigs
  [ { "key": "a11ce00000000000000000000000000000000000000000000000000000000000"
    , "caps":
      [ (OWNER "k:a11ce00000000000000000000000000000000000000000000000000000000000" "milk") ] } ])

(expect "creating returns the id" "milk"
  (create-todo "k:a11ce00000000000000000000000000000000000000000000000000000000000" "milk" "Buy milk" (read-keyset "alice")))

(expect-emitted "creating emits TODO_CREATED" "todos.todos.TODO_CREATED"
  ["k:a11ce00000000000000000000000000000000000000000000000000000000000" "milk" "Buy milk"])
(commit-tx)

(begin-tx "Bob cannot change Alice's todos")
(use todos.todos)
(env-sigs
  [ { "key": "b0b0000000000000000000000000000000000000000000000000000000000000"
    , "caps": [(OWNER "k:a11ce00000000000000000000000000000000000000000000000000000000000" "milk")] } ])
(expect-failure "Bob cannot toggle it" "Keyset failure"
  (toggle-todo "k:a11ce00000000000000000000000000000000000000000000000000000000000" "milk"))
(rollback-tx)
```

### Multi-Chain REPL Helpers

For contracts that interact with `coin`, namespaces, block heights, or cross-chain SPV proofs, start your `.repl` with `(env-chains N true)`:

- `(env-chains 2 true)` boots a 2-chain braided network (`pair`) preloaded with `development` genesis (`coin`, `ns`, `sender00`–`sender09`).
- `(env-chainweb-mode true)` enables Chainweb's on-chain table gas model, 150,000 block gas limit, execution flags, and `ns.validate` policy.
- `(env-mine 5)` seals 5 blocks across every chain; `(env-auto-mine false)` pauses automatic sealing on `commit-tx` so you can pack multiple transactions into a single block.
- `(spv-proof id target)` and `(continue-pact-with-proof step proof)` verify real Merkle SPV proofs across chains (see [Defpacts & Cross-Chain SPV](/pact-guide/defpacts-and-crosschain)).

### `pact test` CLI Reference

`pact test` supports rich filtering, reporters, coverage, gas metering, and watch mode:

```bash
# Run all .repl and configured JS tests
pact test

# Watch mode: re-run automatically when any .repl or loaded .pact file changes
pact test --watch

# Filter by file path, transaction name, or expectation label
pact test --filter "Bob cannot"

# Run a single transaction or expectation by line number or exact name
pact test pact/todos.repl:72
pact test pact/todos.repl --name "Bob cannot change Alice's todos -> Bob cannot toggle it"

# List selectable tests without running them
pact test --list

# Generate LCOV coverage (written to coverage/lcov.info) and per-test gas report
pact test --repl --coverage --gas-report

# CI-friendly outputs: JUnit XML, JSON, JSONL event stream, or TAP
pact test --repl --junit reports/pact-junit.xml --reporter summary
pact test --repl --format json
pact test --repl --format tap

# Stop on first failure and limit concurrency
pact test --fail-fast --jobs 4

# Pass extra arguments directly to Vitest or Rstest after `--`
pact test --js -- --reporter=verbose
```

## Layer 2: JS/TS Integration Testing (Vitest & Rstest)

While `.repl` tests verify contract semantics directly in the VM, **JavaScript/TypeScript integration tests** verify the entire end-to-end boundary: generated TypeScript bindings, `Transaction` building, Ed25519/SLH-DSA signing, Chainweb HTTP `/send` / `/local` / `/listen` / `/spv` routes, gas estimation, and multi-chain transfers.

`kadena-rs` provides drop-in integrations for both **Vitest** (`@pact-toolbox/vitest`) and **Rstest** (`@pact-toolbox/rstest`), powered by a shared test core (`@pact-toolbox/test`).

### How Test Isolation & Snapshots Work

```mermaid
flowchart TB
  Global["Global Setup (once per run)<br/>Start 1 local Chainweb host & deploy project from pact.toml"]
  Global --> W1["Worker 1<br/>Forked network lease + base snapshot #0"]
  Global --> W2["Worker 2<br/>Forked network lease + base snapshot #0"]
  W1 --> T1["test 1 runs transactions<br/>(and optional time.advance / snapshot)"]
  T1 --> R1["Auto-revert to base snapshot #0<br/>(microsecond in-memory rollback)"]
  R1 --> T2["test 2 starts on clean deployed state"]
```

By default (`isolation: "test"`), every single `test(...)` starts on a **clean deployed state** via instant in-memory snapshot revert — no slow redeployments between tests. You can switch `isolation` to `"file"` or `"none"` in plugin options when needed.

### Configuration

Choose either Vitest or Rstest (scaffolded automatically by `pact new --test vitest` or `--test rstest`):

**Vitest (`vitest.config.ts`)**:

```ts
import { pactToolbox } from "@pact-toolbox/vitest/plugin";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [
    pactToolbox({
      // Optional overrides (defaults come from pact.toml):
      // network: "local",
      // isolation: "test", // "test" | "file" | "none"
      // chains: "pair",
    }),
  ],
});
```

**Rstest (`rstest.config.ts`)**:

```ts
import { defineConfig } from "@rstest/core";
import { withPactToolbox } from "@pact-toolbox/rstest/preset";

export default defineConfig({
  extends: withPactToolbox({
    // Same PactToolbox options as Vitest
  }),
});
```

:::tip Automatic Node Native Acceleration
Both the Vitest plugin and the Rstest preset automatically alias `@pact-toolbox/wasm` to `@pact-toolbox/node` when running in Node.js (if `@pact-toolbox/node` is installed), so tests execute using native Rust bindings without changing a single import in your application or generated code.
:::

### Built-In Fixtures

Import `test`, `expect`, `describe`, and `defineFixture` from `@pact-toolbox/vitest` (or `@pact-toolbox/rstest`). Every `test` callback receives five typed fixtures:

| Fixture | Methods & Properties | Description |
| --- | --- | --- |
| `network` | `id`, `url`, `bindings`, `local`, `clock` | The worker's leased Chainweb network configuration with synced virtual clock. |
| `client` | `local`, `send`, `status`, `poll`, `listen`, `spv`, `waitForSpv`, `estimateGas`, `cut` | Typed Chainweb HTTP client pointed at the worker's network. |
| `accounts` | `accounts.alice`, `accounts.bob`, `.create(name, opts)`, `.balance(acct, chain)`, `.fund(acct, opts)`, `.transfer(spec)` | Pre-funded dev accounts from `pact.toml`, each with `.account`, `.publicKey`, `.keysetKey`, `.secretKey`, `.scheme`, and `.sign(cmd)`. Supports creating fresh Ed25519 or SLH-DSA (`q:`) accounts and cross-chain transfers (`toChain`). |
| `time` | `now()`, `advance(seconds)`, `set(time)`, `mine(rounds)` | Block-clock time travel and manual block mining (automatically skipped when targeting a remote network without `/dev/*` routes). |
| `snapshot` | `take()`, `revert(id)`, `release(id)`, `loadFixture(fixture)` | Fine-grained manual snapshots and cached reusable setup fixtures via `defineFixture(name, fn)`. |

### Custom Pact Matchers

Both runners register three Pact-aware `expect` matchers automatically:

- **`expect(result).toSucceed()`**: Asserts `result.result.status === "success"` and prints the Pact error message if it failed.
- **`expect(result).toFail(expected?)`**: Asserts `result.result.status === "failure"`, optionally matching a substring or `RegExp` against `result.result.error.message`.
- **`expect(result).toEmit(event, params?)`**: Asserts that `result.events` contains a matching event — accepting a generated typed event matcher (like `todos.event.TODO_CREATED`), a qualified string (`"coin.TRANSFER"`), or a bare event name (`"TRANSFER"`), with optional parameter tuple matching.

### Example: Time Travel, `defpact` Rollback, and Matchers

Here is a real test adapted from the `escrow` starter (`tests/<name>.test.ts`) demonstrating `time.advance()`, `defpact` rollback, and custom matchers:

```ts
import { decimal, keyset, timeFromNow } from "@pact-toolbox/wasm";
import { describe, expect, test } from "@pact-toolbox/vitest";

import { coin, escrow } from "../src/pact/index.js";

const CHAIN = "0";

describe("escrow timeout rollback", () => {
  test("rejects refund before deadline, then refunds after time.advance()", async ({
    accounts,
    client,
    network,
    time,
  }) => {
    const alice = accounts.alice!;
    const bob = accounts.bob!;

    // Read the contract's deterministic c: vault account
    const vaultRes = await client.local(
      escrow.vaultAccount().meta({ chainId: CHAIN, sender: alice.account }).build(network),
      { preflight: false, signatureVerification: false },
    );
    expect(vaultRes).toSucceed();
    if (vaultRes.result.status !== "success") return;
    const vault = vaultRes.result.data;

    const amount = decimal("8.0");
    const deadline = timeFromNow(60, new Date(time.now()));

    // Step 0: Alice opens escrow
    const [openDesc] = await client.send(
      alice.sign(
        escrow.pact
          .trade(alice.account, keyset([alice.keysetKey]), bob.account, keyset([bob.keysetKey]), amount, "Milestone", deadline)
          .signer(alice.keysetKey, [coin.cap.GAS(), coin.cap.TRANSFER(alice.account, vault, amount)])
          .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
          .build(network),
      ),
    );
    const openRes = await client.listen<string>(openDesc!);
    expect(openRes).toSucceed();
    expect(openRes).toEmit(escrow.event.ESCROW_OPENED);
    if (openRes.result.status !== "success") return;
    const pactId = openRes.result.data;

    // Early rollback fails before deadline
    const [earlyDesc] = await client.send(
      alice.sign(
        escrow.pact.trade
          .rollback(pactId, 0)
          .signer(alice.keysetKey, [coin.cap.GAS(), escrow.cap.BUYER_AUTH(pactId)])
          .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
          .build(network),
      ),
    );
    const earlyRes = await client.listen(earlyDesc!);
    expect(earlyRes).toFail("Cannot refund before deadline");

    // Advance Chainweb block time past the 60-second deadline
    await time.advance(120);

    // Rollback now succeeds and refunds Alice
    const [refundDesc] = await client.send(
      alice.sign(
        escrow.pact.trade
          .rollback(pactId, 0)
          .signer(alice.keysetKey, [coin.cap.GAS(), escrow.cap.BUYER_AUTH(pactId)])
          .meta({ chainId: CHAIN, sender: alice.account, gasLimit: 10_000 })
          .build(network),
      ),
    );
    const refundRes = await client.listen(refundDesc!);
    expect(refundRes).toSucceed();
    expect(refundRes).toEmit(escrow.event.ESCROW_REFUNDED);
  });
});
```

### Reusable Cached Fixtures (`defineFixture`)

When multiple tests share expensive multi-transaction setup (such as minting NFTs, seeding an AMM pool, or creating DAO vaults), wrap the setup in `defineFixture`:

```ts
import { defineFixture, expect, test } from "@pact-toolbox/vitest";

const seededPool = defineFixture("seeded-kda-pusd-pool", async ({ accounts, client, network }) => {
  // Run setup transactions once...
  return { poolKey: "main" };
});

test("swaps KDA for PUSD", async ({ snapshot }) => {
  const { poolKey } = await snapshot.loadFixture(seededPool);
  // First call executes setup and snapshots the resulting state;
  // subsequent tests revert straight to that cached snapshot!
  expect(poolKey).toBe("main");
});
```

### Running JS Tests Against a Running Devnet or Remote Network

By default, `pact test` spawns an isolated local network host automatically. You can override the target from the CLI without editing your tests:

```bash
# Run JS tests against a standalone `pact devnet` instance
pact test --js --node http://127.0.0.1:1848

# Run JS tests against another named network in pact.toml
pact test --js --network testnet
```

When running against a network without `/dev/*` snapshot/time endpoints, tests that request `time` or `snapshot` are automatically skipped with an explanatory note, and each worker isolates itself in its own namespace with fresh accounts.

## Next Steps

- Prove mathematical invariants across *all* possible inputs with [Formal Verification (@model)](/pact-guide/formal-verification).
- Dive deeper into `@pact-toolbox/vitest` and `@pact-toolbox/rstest` internals in [JS Test Runners (Vitest & Rstest)](/sdk/testing-sdk).
- Explore [Packages & Marmalade v2](/pact-guide/packages-and-marmalade) to add external contract dependencies to your test suite.

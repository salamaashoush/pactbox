---
title: "JS Test Runners (@pact-toolbox/vitest & @pact-toolbox/rstest)"
description: "Per-worker isolated Chainweb network forks, snapshot-backed fixtures, time travel, block mining, and Pact assertion matchers for Vitest and Rstest."
---

# JS Test Runners (`@pact-toolbox/vitest` & `@pact-toolbox/rstest`)

In addition to native [`.repl` contract tests](/pact-guide/testing), `kadena-rs` provides first-class TypeScript integration testing over real Chainweb networks for **Vitest** and **Rstest**, built on a shared runner-agnostic core (`@pact-toolbox/test`).

## How Worker Isolation Works

1. **Global Setup (`startHost`)**: Reads `pact.toml`, deploys your contracts once to a base local Chainweb network (or connects to a `--node` devnet / remote network), and starts a loopback control server.
2. **Per-Worker Lease (`POST /lease`)**: Each parallel test worker leases its own isolated in-memory fork of the deployed network with funded accounts and a synchronized clock.
3. **Per-Test Snapshot Revert**: Under the default `isolation: "test"` mode, each worker takes a snapshot before your test and reverts chain state + clock offset afterward in milliseconds—so tests never pollute each other.
4. **Zero-Mock Component Tests**: Both plugins wire `virtual:pact-toolbox/network` to the active worker's leased network, and alias `@pact-toolbox/wasm` to `@pact-toolbox/node` in Node test runs automatically.

## Setup: Vitest (`@pact-toolbox/vitest`)

Requires `vitest >= 3.1.0` and `@pact-toolbox/toolchain`.

```bash
npm install -D @pact-toolbox/vitest @pact-toolbox/toolchain @pact-toolbox/node vitest
```

```ts
// vitest.config.ts
import { defineConfig } from "vitest/config";
import { pactToolbox } from "@pact-toolbox/vitest/plugin";

export default defineConfig({
  plugins: [
    pactToolbox({
      // isolation: "test", // "test" (default) | "file" | "none"
      // chains: "2",       // override local chain graph
    }),
  ],
});
```

:::tip Watch Mode Auto-Redeploy in Vitest
The Vitest plugin watches `**/*.pact` and `**/pact.toml` in watch mode. Editing a Pact contract automatically redeploys the test host, regenerates changed codegen files, and reruns affected tests.
:::

## Setup: Rstest (`@pact-toolbox/rstest`)

Requires `@rstest/core >= 0.12.0` (or `>= 1.0.0-beta.1`) and `@pact-toolbox/toolchain`.

```bash
npm install -D @pact-toolbox/rstest @pact-toolbox/toolchain @pact-toolbox/node @rstest/core
```

```ts
// rstest.config.ts
import { defineConfig } from "@rstest/core";
import { withPactToolbox } from "@pact-toolbox/rstest/preset";

export default defineConfig({
  extends: withPactToolbox({
    // isolation: "test", // "test" (default) | "file" | "none"
  }),
});
```

:::info Rstest Watch Mode Note
Rstest's preset configures `globalSetup`, `setupFiles`, `@pact-toolbox/wasm` -> `@pact-toolbox/node` aliasing, and `virtual:pact-toolbox/network` out of the box. Because Rstest 1.0 beta does not yet expose an `onTestsRerun` hook, restart the Rstest process after editing `.pact` files.
:::

## Plugin & Preset Options

Both `pactToolbox(options)` (Vitest) and `withPactToolbox(options)` (Rstest) accept the same options:

| Option | Type | Default | Description |
| --- | --- | --- | --- |
| `network` | `string` | `[test] network` in `pact.toml`, else first local network | Target network name. Overridden by `pact test --network <name>`. |
| `node` | `string` | `[test] node` in `pact.toml` | URL of a running `pact devnet` or remote node to share across tests (runs test files sequentially). Overridden by `pact test --node <url>`. |
| `isolation` | `"test" \| "file" \| "none"` | `"test"` | Controls automatic snapshot revert boundaries. |
| `chains` | `string` | `pact.toml` setting | Override the local chain graph (`"1"`, `"2"`, `"3"`, `"10"`, `"20"`, `"pair"`, etc.). |
| `root` | `string` | Vite root or `process.cwd()` | Directory inside (or at) the Pact project containing `pact.toml`. |
| `homeNamespace` | `string` | `"home"` | Home namespace binding key in `network.bindings`. |

You can run your JS test suite through `pact test` (which reads `[test]` from `pact.toml` and passes `--network` / `--node` via `PACT_TOOLBOX_TEST_TARGET`) or directly with `vitest` / `rstest`.

## Writing Tests with Fixtures & Matchers

Import `test` (or `it`), `describe`, `expect`, and `defineFixture` from `@pact-toolbox/vitest` (or `@pact-toolbox/rstest`). Both packages register the custom matchers automatically via their setup file and merge full TypeScript types onto `expect(...)`.

```ts
import { describe, expect, test, defineFixture } from "@pact-toolbox/vitest";
// (or from "@pact-toolbox/rstest")
import { decimal } from "@pact-toolbox/wasm";
import { coin } from "../src/pact/coin.js";
import { todo } from "../src/pact/todo.js";

const seededTodos = defineFixture("seeded-todos", async ({ network, client, accounts }) => {
  const alice = await accounts.create("alice", { fund: "50.0" });
  const tx = todo
    .add(alice.account, "Write integration tests")
    .signer(alice.keysetKey, [coin.cap.GAS(), todo.cap.ACCOUNT_GUARD(alice.account)])
    .meta({ chainId: "0", sender: alice.account })
    .build(network);

  const [desc] = await client.send(alice.sign(tx));
  const res = await client.listen(desc);
  expect(res).toSucceed();
  return { alice };
});

describe("todo contract", () => {
  test("lists seeded items and enforces account guard", async ({ network, client, accounts, snapshot }) => {
    const { alice } = await snapshot.loadFixture(seededTodos);
    const bob = await accounts.create("bob");

    // 1. Typed local read
    const readRes = await client.local(
      todo.list(alice.account).meta({ chainId: "0" }).build(network),
    );
    expect(readRes).toSucceed();

    // 2. Unauthorized write fails with expected error message
    const badTx = todo
      .add(alice.account, "Unauthorized")
      .signer(bob.keysetKey, [coin.cap.GAS(), todo.cap.ACCOUNT_GUARD(alice.account)])
      .meta({ chainId: "0", sender: bob.account })
      .build(network);
    const [badDesc] = await client.send(bob.sign(badTx));
    const badRes = await client.listen(badDesc);
    expect(badRes).toFail(/Keyset failure/i);
  });

  test("transfers KDA and emits coin.TRANSFER", async ({ accounts }) => {
    const alice = await accounts.create("alice", { fund: "100.0" });
    const bob = await accounts.create("bob", { fund: "0.0" });

    const res = await accounts.transfer({
      from: alice,
      to: bob,
      amount: "12.5",
    });

    expect(res).toSucceed();
    expect(res).toEmit(coin.event.TRANSFER, [alice.account, bob.account, decimal("12.5")]);
    expect(await accounts.balance(bob)).toBe("12.5");
  });
});
```

## Fixture Reference

Every `test` receives five typed fixtures: `{ network, client, accounts, time, snapshot }`.

### `network`

The worker's leased `NetworkLike` (`id`, `url`, `bindings`, `local`, `clock`), kept automatically in sync whenever `time.advance()` or `time.set()` shifts the chain clock.

### `client`

A `ClientLike` pre-bound to the worker's leased network (`local`, `send`, `status`, `poll`, `listen`, `spv`, `waitForSpv`, `estimateGas`, `cut`).

### `accounts`

A map of the network's pre-funded development accounts (e.g., `accounts.sender00`, `accounts.alice`, etc.) extended with helper methods:

| Method | Signature | Description |
| --- | --- | --- |
| `accounts.<name>` | `TestAccount` | Pre-funded account with `name`, `account`, `publicKey`, `secretKey`, `scheme`, `keysetKey`, and `sign(cmd)`. |
| `accounts.create` | `(name: string, options?: { chain?: string; fund?: string; scheme?: SigningScheme }) => Promise<TestAccount>` | Generates a fresh Ed25519 or post-quantum SLH-DSA (`q:`) account, funds it on `chain` (default first lease chain, default `"100.0"` KDA), and returns its `TestAccount` signer. |
| `accounts.balance` | `(account: string \| TestAccount, chain?: string) => Promise<string \| null>` | Returns the account's KDA balance string on `chain`, or `null` if unfunded. |
| `accounts.fund` | `(account: string \| TestAccount, options?: { chain?: string; amount?: string; guard?: unknown }) => Promise<CommandResultLike>` | Funds an existing or new account on `chain`. |
| `accounts.transfer` | `(spec: TestTransferSpec) => Promise<CommandResultLike \| CrossChainResultLike>` | Transfers KDA on the same chain or across chains (when `toChain` is provided), automatically signing for known fixture accounts. |

### `time` (Capability-Gated)

Controls the local network's block clock and block production:

| Method | Signature | Description |
| --- | --- | --- |
| `time.now()` | `() => number` | Returns the current network clock time in milliseconds since POSIX epoch. |
| `time.advance(seconds)` | `(seconds: number) => Promise<number>` | Advances chain time by `seconds`, seals a round, updates `network.clock`, and returns the new time in ms. |
| `time.set(target)` | `(target: number \| Date) => Promise<number>` | Sets chain time to an exact `Date` or epoch ms, seals a round, and returns the new time in ms. |
| `time.mine(rounds?)` | `(rounds?: number) => Promise<void>` | Seals `rounds` (default `1`) blocks across all chains of the leased network via `/make-blocks`. |

```ts
test("allows refund after crowdfunding deadline", async ({ time }) => {
  await time.advance(7 * 24 * 60 * 60); // jump forward 7 days
  await time.mine(2);
  // Assert expired refund succeeds
});
```

### `snapshot` & `defineFixture` (Capability-Gated)

Manages fast in-memory chain state snapshots and cached fixtures:

| Method | Signature | Description |
| --- | --- | --- |
| `snapshot.take()` | `() => Promise<number>` | Captures current chain state + clock offset and returns a snapshot ID. |
| `snapshot.revert(id)` | `(id: number) => Promise<void>` | Restores chain state and clock offset to snapshot `id`. |
| `snapshot.release(id)` | `(id: number) => Promise<boolean>` | Releases snapshot `id` and invalidates any cached fixture referencing it. |
| `snapshot.loadFixture(fixture)` | `<T>(fixture: FixtureDef<T>) => Promise<T>` | Runs `fixture.fn` once per worker, snapshots the resulting state, and reverts instantaneously to that snapshot on subsequent calls. |

:::info Capability-Gated Skipping on Remote Targets
If a test destructures `time` or `snapshot` and you run your suite against a remote network (e.g., `pact test --network testnet`), the runner automatically **skips** that test with an explanation instead of failing—letting the same test file run seamlessly across local forks, devnets, and remote testnets.
:::

## Assertion Matchers (`pactMatchers`)

Every Pact command result returned by `client.local`, `client.listen`, `client.poll`, or `accounts.transfer` can be asserted with three built-in matchers:

| Matcher | Signature | Behavior |
| --- | --- | --- |
| `toSucceed()` | `expect(res).toSucceed()` | Passes when `res.result.status === "success"`; prints the on-chain Pact error message on failure. |
| `toFail(expected?)` | `expect(res).toFail("insufficient funds")` / `expect(res).toFail(/guard/i)` | Passes when `res.result.status === "failure"`, optionally checking substring or `RegExp` match against `res.result.error.message`. |
| `toEmit(event, params?)` | `expect(res).toEmit("coin.TRANSFER", [from, to, amt])` / `expect(res).toEmit(coin.event.TRANSFER, [...])` | Matches emitted events by unqualified name (`"TRANSFER"`), qualified name (`"coin.TRANSFER"`), custom predicate, or generated `EventMatcher` (automatically applying active worker namespace bindings and supporting asymmetric matchers like `expect.any(String)`). |

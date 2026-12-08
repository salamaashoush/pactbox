# `@pactbox/rstest`

Rstest config preset (`withPactbox`), isolated per-worker Pact fixtures (`network`, `client`, `accounts`, `time`, `snapshot`), virtual module resolution, and Pact command result matchers (`toSucceed`, `toFail`, `toEmit`) for `@rstest/core`.

## Installation

```bash
npm install -D @pactbox/rstest @pactbox/toolchain @pactbox/node @rstest/core
# or: bun add -D @pactbox/rstest @pactbox/toolchain @pactbox/node @rstest/core
# or: pnpm add -D @pactbox/rstest @pactbox/toolchain @pactbox/node @rstest/core
```

Requires peer dependencies `@pactbox/toolchain` and `@rstest/core >= 0.12.0 || >= 1.0.0-beta.1`.

## Quick Start

### 1. Configure `rstest.config.ts`

```ts
import { defineConfig } from "@rstest/core";
import { withPactbox } from "@pactbox/rstest/preset";

export default defineConfig({
  extends: withPactbox(),
});
```

### 2. Write Contract Tests

```ts
import { describe, expect, test } from "@pactbox/rstest";
import { exec } from "@pactbox/node";

describe("coin", () => {
  test("reads dev account balance", async ({ client, network, accounts }) => {
    const alice = accounts.sender00;
    const cmd = exec(`(coin.get-balance "${alice.account}")`)
      .meta({ chainId: "0", sender: alice.account })
      .build(network);

    const res = await client.local(cmd);
    expect(res).toSucceed();
  });
});
```

## Entrypoints & Options

| Subpath | Export(s) | Purpose |
|---|---|---|
| `@pactbox/rstest` | `test`, `it`, `describe`, `expect`, `beforeAll`, `afterAll`, `beforeEach`, `afterEach`, `defineFixture`, `pactMatchers` | Extended Rstest `test` with Pact fixtures & matchers (`toSucceed`, `toFail`, `toEmit`) |
| `@pactbox/rstest/preset` | `withPactbox(options?)` | Rstest config preset wiring `globalSetup`, `setupFiles`, `@pactbox/wasm` → `@pactbox/node` aliasing, and `virtual:pactbox/network` |
| `@pactbox/rstest/client` | Ambient `.d.ts` | Virtual module types for tests |
| `@pactbox/rstest/global-setup` / `./setup` | Runner hooks | Automatically wired by `withPactbox()` |

### `PactboxRstestOptions`

| Option | Default | Description |
|---|---|---|
| `network` | `[test] network` or first local network | Network name from `pact.toml` (`pact test --network` overrides) |
| `node` | `[test] node` | Attach to a running `pact devnet` or remote node URL (`pact test --node` overrides) |
| `isolation` | `"test"` | State isolation mode: `"test"`, `"file"`, or `"none"` |
| `chains` | `pact.toml` graph | Override local fork chain graph (`"1"`, `"2"`, `"10"`, `"20"`, `"pair"`, etc.) |
| `root` | `process.cwd()` | Directory at or inside the Pact project |
| `homeNamespace` | `"home"` | Home namespace key in `network.bindings` |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/testing-sdk.md`](../../site/docs/sdk/testing-sdk.md)
- **Related:** [`@pactbox/test`](../test/README.md), [`@pactbox/vitest`](../vitest/README.md), [`@pactbox/unplugin`](../unplugin/README.md)
- **License:** `BSD-3-Clause`

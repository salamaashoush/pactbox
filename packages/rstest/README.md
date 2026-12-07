# `@pact-toolbox/rstest`

Rstest config preset (`withPactToolbox`), isolated per-worker Pact fixtures (`network`, `client`, `accounts`, `time`, `snapshot`), virtual module resolution, and Pact command result matchers (`toSucceed`, `toFail`, `toEmit`) for `@rstest/core`.

## Installation

```bash
npm install -D @pact-toolbox/rstest @pact-toolbox/toolchain @pact-toolbox/node @rstest/core
# or: bun add -D @pact-toolbox/rstest @pact-toolbox/toolchain @pact-toolbox/node @rstest/core
# or: pnpm add -D @pact-toolbox/rstest @pact-toolbox/toolchain @pact-toolbox/node @rstest/core
```

Requires peer dependencies `@pact-toolbox/toolchain` and `@rstest/core >= 0.12.0 || >= 1.0.0-beta.1`.

## Quick Start

### 1. Configure `rstest.config.ts`

```ts
import { defineConfig } from "@rstest/core";
import { withPactToolbox } from "@pact-toolbox/rstest/preset";

export default defineConfig({
  extends: withPactToolbox(),
});
```

### 2. Write Contract Tests

```ts
import { describe, expect, test } from "@pact-toolbox/rstest";
import { exec } from "@pact-toolbox/node";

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
| `@pact-toolbox/rstest` | `test`, `it`, `describe`, `expect`, `beforeAll`, `afterAll`, `beforeEach`, `afterEach`, `defineFixture`, `pactMatchers` | Extended Rstest `test` with Pact fixtures & matchers (`toSucceed`, `toFail`, `toEmit`) |
| `@pact-toolbox/rstest/preset` | `withPactToolbox(options?)` | Rstest config preset wiring `globalSetup`, `setupFiles`, `@pact-toolbox/wasm` → `@pact-toolbox/node` aliasing, and `virtual:pact-toolbox/network` |
| `@pact-toolbox/rstest/client` | Ambient `.d.ts` | Virtual module types for tests |
| `@pact-toolbox/rstest/global-setup` / `./setup` | Runner hooks | Automatically wired by `withPactToolbox()` |

### `PactToolboxRstestOptions`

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
- **Related:** [`@pact-toolbox/test`](../test/README.md), [`@pact-toolbox/vitest`](../vitest/README.md), [`@pact-toolbox/unplugin`](../unplugin/README.md)
- **License:** `BSD-3-Clause`

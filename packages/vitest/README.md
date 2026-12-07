# `@pact-toolbox/vitest`

Vitest plugin, isolated per-worker Pact fixtures (`network`, `client`, `accounts`, `time`, `snapshot`), watch-mode contract redeploy, and Pact command result matchers (`toSucceed`, `toFail`, `toEmit`) for Vitest 3.1+.

## Installation

```bash
npm install -D @pact-toolbox/vitest @pact-toolbox/toolchain @pact-toolbox/node vitest
# or: bun add -D @pact-toolbox/vitest @pact-toolbox/toolchain @pact-toolbox/node vitest
# or: pnpm add -D @pact-toolbox/vitest @pact-toolbox/toolchain @pact-toolbox/node vitest
```

Requires peer dependencies `@pact-toolbox/toolchain` and `vitest >= 3.1.0`.

## Quick Start

### 1. Configure `vitest.config.ts`

```ts
import { defineConfig } from "vitest/config";
import { pactToolbox } from "@pact-toolbox/vitest/plugin";

export default defineConfig({
  plugins: [pactToolbox()],
});
```

### 2. Write Contract Tests

```ts
import { describe, expect, test } from "@pact-toolbox/vitest";
import { capability, exec } from "@pact-toolbox/node";

describe("coin", () => {
  test("transfers KDA between funded dev accounts", async ({ client, network, accounts }) => {
    const sender = accounts.sender00;
    const receiver = accounts.sender01;

    const unsigned = exec(`(coin.transfer "${sender.account}" "${receiver.account}" 1.0)`)
      .meta({ chainId: "0", sender: sender.account, gasLimit: 2_500 })
      .signer(sender.keysetKey, [
        capability("coin.GAS"),
        capability("coin.TRANSFER", sender.account, receiver.account, { decimal: "1.0" }),
      ])
      .build(network);

    const signed = sender.sign(unsigned);
    const [req] = await client.send(signed);
    const receipt = await client.listen(req);

    expect(receipt).toSucceed();
    expect(receipt).toEmit("coin.TRANSFER", [sender.account, receiver.account, { decimal: "1.0" }]);
  });
});
```

State is snapshotted and reverted automatically between tests (`isolation: "test"`).

## Entrypoints & Options

| Subpath | Export(s) | Purpose |
|---|---|---|
| `@pact-toolbox/vitest` | `test`, `it`, `describe`, `expect`, `beforeAll`, `afterAll`, `beforeEach`, `afterEach`, `defineFixture`, `pactMatchers` | Extended Vitest `test` with Pact fixtures & matchers (`toSucceed`, `toFail`, `toEmit`) |
| `@pact-toolbox/vitest/plugin` | `pactToolbox(options?)` | Vite/Vitest plugin configuring global setup, worker leases, `@pact-toolbox/wasm` → `@pact-toolbox/node` aliasing, `virtual:pact-toolbox/network`, and watch-mode `.pact` redeploy |
| `@pact-toolbox/vitest/client` | Ambient `.d.ts` | Virtual module types for tests |
| `@pact-toolbox/vitest/global-setup` / `./setup` | Runner hooks | Automatically wired by `pactToolbox()` |

### `PactToolboxOptions`

| Option | Default | Description |
|---|---|---|
| `network` | `[test] network` or first local network | Network name from `pact.toml` (`pact test --network` overrides) |
| `node` | `[test] node` | Attach to a running `pact devnet` or remote node URL (`pact test --node` overrides) |
| `isolation` | `"test"` | State isolation mode: `"test"`, `"file"`, or `"none"` |
| `chains` | `pact.toml` graph | Override local fork chain graph (`"1"`, `"2"`, `"10"`, `"20"`, `"pair"`, etc.) |
| `root` | Vite root | Directory at or inside the Pact project |
| `homeNamespace` | `"home"` | Home namespace key in `network.bindings` |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/testing-sdk.md`](../../site/docs/sdk/testing-sdk.md)
- **Related:** [`@pact-toolbox/test`](../test/README.md), [`@pact-toolbox/rstest`](../rstest/README.md), [`@pact-toolbox/unplugin`](../unplugin/README.md)
- **License:** `BSD-3-Clause`

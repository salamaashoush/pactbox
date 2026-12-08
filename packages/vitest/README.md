# `@pactbox/vitest`

Vitest plugin, isolated per-worker Pact fixtures (`network`, `client`, `accounts`, `time`, `snapshot`), watch-mode contract redeploy, and Pact command result matchers (`toSucceed`, `toFail`, `toEmit`) for Vitest 3.1+.

## Installation

```bash
npm install -D @pactbox/vitest @pactbox/toolchain @pactbox/node vitest
# or: bun add -D @pactbox/vitest @pactbox/toolchain @pactbox/node vitest
# or: pnpm add -D @pactbox/vitest @pactbox/toolchain @pactbox/node vitest
```

Requires peer dependencies `@pactbox/toolchain` and `vitest >= 3.1.0`.

## Quick Start

### 1. Configure `vitest.config.ts`

```ts
import { defineConfig } from "vitest/config";
import { pactbox } from "@pactbox/vitest/plugin";

export default defineConfig({
  plugins: [pactbox()],
});
```

### 2. Write Contract Tests

```ts
import { describe, expect, test } from "@pactbox/vitest";
import { capability, exec } from "@pactbox/node";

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
| `@pactbox/vitest` | `test`, `it`, `describe`, `expect`, `beforeAll`, `afterAll`, `beforeEach`, `afterEach`, `defineFixture`, `pactMatchers` | Extended Vitest `test` with Pact fixtures & matchers (`toSucceed`, `toFail`, `toEmit`) |
| `@pactbox/vitest/plugin` | `pactbox(options?)` | Vite/Vitest plugin configuring global setup, worker leases, `@pactbox/wasm` → `@pactbox/node` aliasing, `virtual:pactbox/network`, and watch-mode `.pact` redeploy |
| `@pactbox/vitest/client` | Ambient `.d.ts` | Virtual module types for tests |
| `@pactbox/vitest/global-setup` / `./setup` | Runner hooks | Automatically wired by `pactbox()` |

### `PactboxOptions`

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
- **Related:** [`@pactbox/test`](../test/README.md), [`@pactbox/rstest`](../rstest/README.md), [`@pactbox/unplugin`](../unplugin/README.md)
- **License:** `BSD-3-Clause`

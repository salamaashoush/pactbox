# `@pact-toolbox/wallet-chainweaver`

Chainweaver desktop local signing server adapter for `@pact-toolbox/wallet`. Probes `http://127.0.0.1:9467/v1/quicksign` silently without prompting, serializes signing requests one at a time, and verifies every returned signature in Rust.

## Installation

```bash
npm install @pact-toolbox/wallet-chainweaver @pact-toolbox/wallet @pact-toolbox/wasm
# or: bun add @pact-toolbox/wallet-chainweaver @pact-toolbox/wallet @pact-toolbox/wasm
# or: pnpm add @pact-toolbox/wallet-chainweaver @pact-toolbox/wallet @pact-toolbox/wasm
```

## Quick Start

```ts
import { WalletRegistry } from "@pact-toolbox/wallet";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";

const registry = new WalletRegistry([
  chainweaverWallet({
    url: "http://127.0.0.1:9467/v1/quicksign",
  }),
]);

await registry.connect("chainweaver", "testnet06");
```

## Key Exports & Options

| Export | Description |
|---|---|
| `chainweaverWallet(options?)` | Creates a `Wallet` adapter (`id: "chainweaver"`, `kind: "local"`) |
| `ChainweaverWalletOptions` | Configuration options type |
| `FetchLike` | Custom `fetch` function signature |

| Option | Default | Description |
|---|---|---|
| `url` | `"http://127.0.0.1:9467/v1/quicksign"` | Chainweaver desktop quicksign endpoint |
| `detectTimeoutMs` | `1500` | Timeout in milliseconds for `detect()` probes |
| `accounts` | `[]` | Known accounts (Chainweaver desktop has no account-query HTTP route) |
| `networkName` / `urls` | — | Optional metadata returned by `network()` |
| `fetch` | `globalThis.fetch` | Custom HTTP fetch implementation |
| `runtime` | auto-resolved | Explicit `WalletRuntime` (`@pact-toolbox/wasm` or `@pact-toolbox/node`) |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/wallets.md`](../../site/docs/sdk/wallets.md)
- **Related:** [`@pact-toolbox/wallet`](../wallet/README.md), [`@pact-toolbox/wallet-ui`](../wallet-ui/README.md), [`@pact-toolbox/react`](../react/README.md)
- **License:** `BSD-3-Clause`

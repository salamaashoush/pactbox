# `@pactbox/wallet-chainweaver`

Chainweaver desktop local signing server adapter for `@pactbox/wallet`. Probes `http://127.0.0.1:9467/v1/quicksign` silently without prompting, serializes signing requests one at a time, and verifies every returned signature in Rust.

## Installation

```bash
npm install @pactbox/wallet-chainweaver @pactbox/wallet @pactbox/wasm
# or: bun add @pactbox/wallet-chainweaver @pactbox/wallet @pactbox/wasm
# or: pnpm add @pactbox/wallet-chainweaver @pactbox/wallet @pactbox/wasm
```

## Quick Start

```ts
import { WalletRegistry } from "@pactbox/wallet";
import { chainweaverWallet } from "@pactbox/wallet-chainweaver";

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
| `runtime` | auto-resolved | Explicit `WalletRuntime` (`@pactbox/wasm` or `@pactbox/node`) |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/wallets.md`](../../site/docs/sdk/wallets.md)
- **Related:** [`@pactbox/wallet`](../wallet/README.md), [`@pactbox/wallet-ui`](../wallet-ui/README.md), [`@pactbox/react`](../react/README.md)
- **License:** `BSD-3-Clause`

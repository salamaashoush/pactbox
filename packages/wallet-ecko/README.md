# `@pactbox/wallet-ecko`

eckoWALLET browser extension adapter for `@pactbox/wallet`. Connects over `window.kadena`, signs via KIP-15 quicksign (`kda_requestQuickSign`), and verifies every returned signature in Rust before returning from `sign()`.

## Installation

```bash
npm install @pactbox/wallet-ecko @pactbox/wallet @pactbox/wasm
# or: bun add @pactbox/wallet-ecko @pactbox/wallet @pactbox/wasm
# or: pnpm add @pactbox/wallet-ecko @pactbox/wallet @pactbox/wasm
```

## Quick Start

```ts
import { WalletRegistry } from "@pactbox/wallet";
import { eckoWallet } from "@pactbox/wallet-ecko";

const registry = new WalletRegistry([eckoWallet()]);

const accounts = await registry.connect("ecko", "mainnet01");
console.log("Connected eckoWALLET account:", accounts[0]?.accountName);
```

## Key Exports & Options

| Export | Description |
|---|---|
| `eckoWallet(options?)` | Creates a `Wallet` adapter (`id: "ecko"`, `kind: "injected"`) |
| `EckoWalletOptions` | Configuration options type |
| `EckoProvider` | Type for the injected `window.kadena` provider |

| Option | Default | Description |
|---|---|---|
| `provider` | `() => window.kadena` | Custom provider getter (for tests or custom hosts; also checks same-origin `window.parent` in iframe previews) |
| `detectTimeoutMs` | `100` | Milliseconds to wait for `kadena#initialized` when `window.kadena` is not yet injected |
| `runtime` | auto-resolved | Explicit `WalletRuntime` (`@pactbox/wasm` or `@pactbox/node`) |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/wallets.md`](../../site/docs/sdk/wallets.md)
- **Related:** [`@pactbox/wallet`](../wallet/README.md), [`@pactbox/wallet-ui`](../wallet-ui/README.md), [`@pactbox/react`](../react/README.md)
- **License:** `BSD-3-Clause`

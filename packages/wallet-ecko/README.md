# `@pact-toolbox/wallet-ecko`

eckoWALLET browser extension adapter for `@pact-toolbox/wallet`. Connects over `window.kadena`, signs via KIP-15 quicksign (`kda_requestQuickSign`), and verifies every returned signature in Rust before returning from `sign()`.

## Installation

```bash
npm install @pact-toolbox/wallet-ecko @pact-toolbox/wallet @pact-toolbox/wasm
# or: bun add @pact-toolbox/wallet-ecko @pact-toolbox/wallet @pact-toolbox/wasm
# or: pnpm add @pact-toolbox/wallet-ecko @pact-toolbox/wallet @pact-toolbox/wasm
```

## Quick Start

```ts
import { WalletRegistry } from "@pact-toolbox/wallet";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";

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
| `runtime` | auto-resolved | Explicit `WalletRuntime` (`@pact-toolbox/wasm` or `@pact-toolbox/node`) |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/wallets.md`](../../site/docs/sdk/wallets.md)
- **Related:** [`@pact-toolbox/wallet`](../wallet/README.md), [`@pact-toolbox/wallet-ui`](../wallet-ui/README.md), [`@pact-toolbox/react`](../react/README.md)
- **License:** `BSD-3-Clause`

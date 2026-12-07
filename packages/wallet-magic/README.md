# `@pact-toolbox/wallet-magic`

Magic + SpireKey Kadena wallet adapter for `@pact-toolbox/wallet`. Connects via `magic-sdk` and `@magic-ext/kadena`, signs transactions with `signTransactionWithSpireKey`, and verifies every returned signature and command payload in Rust.

## Installation

```bash
npm install @pact-toolbox/wallet-magic magic-sdk @magic-ext/kadena @pact-toolbox/wallet @pact-toolbox/wasm
# or: bun add @pact-toolbox/wallet-magic magic-sdk @magic-ext/kadena @pact-toolbox/wallet @pact-toolbox/wasm
# or: pnpm add @pact-toolbox/wallet-magic magic-sdk @magic-ext/kadena @pact-toolbox/wallet @pact-toolbox/wasm
```

Requires peer dependencies `magic-sdk ^33.14.0` and `@magic-ext/kadena ^5.8.0`.

## Quick Start

```ts
import { WalletRegistry } from "@pact-toolbox/wallet";
import { magicWallet } from "@pact-toolbox/wallet-magic";

const registry = new WalletRegistry([
  magicWallet({
    apiKey: import.meta.env.VITE_MAGIC_PUBLISHABLE_KEY,
    chainId: "0",
  }),
]);

await registry.connect("magic", "testnet06");
```

## Key Exports & Options

| Export | Description |
|---|---|
| `magicWallet(options)` | Creates a `Wallet` adapter (`id: "magic"`, `kind: "remote"`) |
| `MagicWalletOptions` | Adapter options type |
| `MagicAccountInfo`, `MagicSignedTx`, `MagicInstanceLike` | Structural Magic / SpireKey types |

| Option | Default | Description |
|---|---|---|
| `apiKey` | *(required)* | Magic publishable API key |
| `rpcUrl` | public Chainweb URL for `networkId` | Chainweb RPC endpoint (required for non-public networks) |
| `chainId` | `"0"` | Default Kadena chain ID for `KadenaExtension` |
| `createAccountsOnChain` | `true` | Whether `KadenaExtension` creates accounts on-chain |
| `magic` | lazy `new Magic(...)` | Pre-initialized `MagicInstanceLike` or factory `(networkId) => Promise<MagicInstanceLike>` |
| `runtime` | auto-resolved | Explicit `WalletRuntime` (`@pact-toolbox/wasm` or `@pact-toolbox/node`) |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/wallets.md`](../../site/docs/sdk/wallets.md)
- **Related:** [`@pact-toolbox/wallet`](../wallet/README.md), [`@pact-toolbox/wallet-ui`](../wallet-ui/README.md), [`@pact-toolbox/react`](../react/README.md)
- **License:** `BSD-3-Clause`

# `@pact-toolbox/wallet`

Wallet-agnostic Kadena signing interface, headless `WalletRegistry`, EIP-6963-style provider discovery (`kadena:announceProvider`), in-memory `keypairWallet`, and Rust-backed signature verification.

## Installation

```bash
npm install @pact-toolbox/wallet @pact-toolbox/wasm
# or: bun add @pact-toolbox/wallet @pact-toolbox/wasm
# or: pnpm add @pact-toolbox/wallet @pact-toolbox/wasm
```

Uses `@pact-toolbox/wasm` (browser/worker) or `@pact-toolbox/node` (Node/Bun) as an optional peer dependency for Rust signature verification and key derivation.

## Quick Start

```ts
import { WalletRegistry, keypairWallet } from "@pact-toolbox/wallet";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";
import { exec, network } from "@pact-toolbox/wasm";

const registry = new WalletRegistry([eckoWallet(), chainweaverWallet()]);

// Detect installed/reachable wallets and connect
const detected = await registry.detect();
console.log("Available:", detected.filter((w) => w.available).map((w) => w.wallet.name));

await registry.connect("ecko", "testnet06");

const net = network("testnet06");
const unsigned = exec(`(coin.get-balance "${registry.account?.accountName}")`)
  .meta({ chainId: "0", sender: registry.account?.accountName ?? "" })
  .build(net);

const [signed] = await registry.sign([unsigned]);

// For Node scripts or tests, use keypairWallet (Ed25519 or SLH-DSA with @pact-toolbox/node)
const bot = keypairWallet({
  networkId: "development",
  keys: [{ secret: process.env.PACT_SECRET_KEY! }],
});
```

## Key Exports

| Export | Purpose |
|---|---|
| `WalletRegistry` | Headless registry: `register`, `unregister`, `detect`, `connect`, `reconnect`, `disconnect`, `selectAccount`, `sign`, `onChange`, `dispose` |
| `keypairWallet` | In-memory Ed25519 / SLH-DSA wallet for scripts and tests (SLH-DSA signing requires `@pact-toolbox/node`) |
| `discoverKadenaProviders`, `announceKadenaProvider`, `providerToWallet` | EIP-6963-style `kadena:announceProvider` / `kadena:requestProvider` provider discovery |
| `applyQuicksignResponse`, `verifySignedCommands`, `batchNetwork` | Rust-backed quicksign response application and signature verification shared by all adapters |
| `WalletEvents`, `WalletError`, `resolveRuntime` | Adapter event emitter, typed error helper, and runtime resolver |

### `WalletRegistryOptions`

| Option | Default | Description |
|---|---|---|
| `storage` | `globalThis.localStorage` | Storage for persisting the last connected wallet ID (`null` to disable) |
| `storageKey` | `"pact-toolbox:wallet"` | Storage key for persisted wallet ID |
| `discover` | `true` | Automatically listen for `kadena:announceProvider` wallets |
| `runtime` | auto-resolved | Explicit `@pact-toolbox/wasm` or `@pact-toolbox/node` runtime |
| `targetWindow` | `globalThis.window` | Target window for provider discovery events |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/wallets.md`](../../site/docs/sdk/wallets.md)
- **Adapters & UI:** [`@pact-toolbox/wallet-ecko`](../wallet-ecko/README.md), [`@pact-toolbox/wallet-chainweaver`](../wallet-chainweaver/README.md), [`@pact-toolbox/wallet-walletconnect`](../wallet-walletconnect/README.md), [`@pact-toolbox/wallet-magic`](../wallet-magic/README.md), [`@pact-toolbox/wallet-dev`](../wallet-dev/README.md), [`@pact-toolbox/wallet-ui`](../wallet-ui/README.md)
- **License:** `BSD-3-Clause`

# `@pact-toolbox/dev-wallet`

Standalone zero-compiler Kadena development wallet backed by `kda-pact-dev-wallet-wasm`. Stores sealed `pact` v1 keystore records in IndexedDB, performs Argon2id unlock inside an isolated Web Worker, and enforces the network gate in Rust (always refuses `mainnet01`, requires explicit opt-in for `testnet06`, and restricts development accounts to the local network).

## Installation

```bash
npm install -D @pact-toolbox/dev-wallet
# or: bun add -D @pact-toolbox/dev-wallet
# or: pnpm add -D @pact-toolbox/dev-wallet
```

## Quick Start

```ts
import { DevWallet, TESTNET, memoryStore } from "@pact-toolbox/dev-wallet";

const wallet = new DevWallet({
  local: "development",
  // Defaults to IndexedDB + Web Worker in browsers; pass memoryStore() in Node/tests
  store: typeof indexedDB === "undefined" ? memoryStore() : undefined,
});

// Load local development accounts (e.g. from `pact dev` / virtual:pact-toolbox/dev-wallet)
await wallet.holdDevAccounts([
  { name: "alice", account: "k:...", public: "...", secret: "..." },
]);

// Or create and unlock an encrypted keystore record (compatible with `pact key`)
await wallet.create("local-admin", "my-passphrase");
await wallet.unlock("local-admin", "my-passphrase");

// Explicitly opt in before signing for testnet06 (mainnet01 is always rejected in Rust)
await wallet.allowNetwork(TESTNET, true);

// Review and sign a KIP-15 quicksign request JSON payload
const reviews = await wallet.review(quicksignRequestJson);
const responseJson = await wallet.sign(quicksignRequestJson);
```

## Entrypoints & Key Exports

| Subpath | Exports | Purpose |
|---|---|---|
| `@pact-toolbox/dev-wallet` | `DevWallet`, `TESTNET`, `inlineBackend`, `workerBackend`, `indexedDbStore`, `memoryStore`, `loadNative` | Wallet controller, backends, record stores, and WASM loader |
| `@pact-toolbox/dev-wallet/worker` | Worker entrypoint | Dedicated Web Worker script isolating Argon2id key derivation and unlocked secret keys |

### `DevWalletOptions`

| Option | Default | Description |
|---|---|---|
| `local` | `"development"` | Local network ID permitted for development accounts |
| `store` | `indexedDbStore()` (browser) / `memoryStore()` | Persistent store for sealed keystore records |
| `settingsStorage` | `localStorage` | Key-value store for testnet opt-in and persisted signing log (`null` to disable) |
| `backend` | `workerBackend()` (when `Worker` exists) / `inlineBackend()` | Transport executing the Rust WASM wallet |
| `spawnWorker` | built-in worker factory | Custom `Worker` constructor for bundlers with special worker URL rules |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/wallets.md`](../../site/docs/sdk/wallets.md)
- **Related:** [`@pact-toolbox/wallet-dev`](../wallet-dev/README.md), [`@pact-toolbox/wallet-ui`](../wallet-ui/README.md), [`@pact-toolbox/unplugin`](../unplugin/README.md)
- **License:** `BSD-3-Clause`

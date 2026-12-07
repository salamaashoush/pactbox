# `@pact-toolbox/wallet-dev`

`@pact-toolbox/wallet` adapter and EIP-6963 / `window.kadena` provider wrapper around the standalone `@pact-toolbox/dev-wallet`. Lets local dApps connect and sign with development accounts or encrypted keystore records while verifying every returned signature in Rust.

## Installation

```bash
npm install -D @pact-toolbox/wallet-dev @pact-toolbox/dev-wallet @pact-toolbox/wallet
# or: bun add -D @pact-toolbox/wallet-dev @pact-toolbox/dev-wallet @pact-toolbox/wallet
# or: pnpm add -D @pact-toolbox/wallet-dev @pact-toolbox/dev-wallet @pact-toolbox/wallet
```

## Quick Start

```ts
import { DevWallet } from "@pact-toolbox/dev-wallet";
import { WalletRegistry } from "@pact-toolbox/wallet";
import { devWalletAdapter, injectDevWalletProvider } from "@pact-toolbox/wallet-dev";

const devWallet = new DevWallet({ local: "development" });
await devWallet.holdDevAccounts(devAccounts);

// Option 1: Register directly in a WalletRegistry
const registry = new WalletRegistry([
  devWalletAdapter(devWallet, { urls: ["http://127.0.0.1:8080"] }),
]);
await registry.connect("dev", "development");

// Option 2: Announce as a standard Kadena provider (e.g. in dev harnesses or iframes).
// Returns a cleanup function `() => void`; use `createDevWalletProvider(...)` if you need the provider object directly.
const detach = injectDevWalletProvider(devWallet, {
  network: { networkId: "development", urls: ["http://127.0.0.1:8080"] },
});
// Later: detach();
```

## Key Exports

| Export | Purpose |
|---|---|
| `devWalletAdapter(devWallet, options?)` | Wraps a `DevWallet` instance as a `@pact-toolbox/wallet` `Wallet` (`id: "dev"`, `kind: "embedded"`) |
| `createDevWalletProvider(devWallet, options?)` | Builds a `DevWalletProvider` (`KadenaProvider` with `isPactDevWallet: true`, connection approval, and per-origin account grants) |
| `injectDevWalletProvider(devWallet, options?)` | Announces the dev wallet provider via `announceKadenaProvider`, attaches it to a target window, and returns a cleanup function (`() => void`) |
| `accountsForDevWallet`, `prioritizeAccount` | Converts `DevWallet` accounts to `@pact-toolbox/wallet` `Account` descriptors |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/wallets.md`](../../site/docs/sdk/wallets.md)
- **Related:** [`@pact-toolbox/dev-wallet`](../dev-wallet/README.md), [`@pact-toolbox/wallet`](../wallet/README.md), [`@pact-toolbox/wallet-ui`](../wallet-ui/README.md)
- **License:** `BSD-3-Clause`

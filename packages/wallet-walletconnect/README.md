# `@pactbox/wallet-walletconnect`

WalletConnect v2 Kadena adapter for `@pactbox/wallet`. Uses the `kadena` CAIP namespace with `kadena_quicksign_v1` (`commandSigDatas`) and KIP-38 `kadena_getAccounts_v2` (with automatic fallback to `kadena_getAccounts_v1` and session accounts), verifying every returned signature in Rust.

## Installation

```bash
npm install @pactbox/wallet-walletconnect @walletconnect/sign-client @pactbox/wallet @pactbox/wasm
# or: bun add @pactbox/wallet-walletconnect @walletconnect/sign-client @pactbox/wallet @pactbox/wasm
# or: pnpm add @pactbox/wallet-walletconnect @walletconnect/sign-client @pactbox/wallet @pactbox/wasm
```

Requires peer dependency `@walletconnect/sign-client ^2.0.0`.

## Quick Start

```ts
import { WalletRegistry } from "@pactbox/wallet";
import { walletConnectWallet } from "@pactbox/wallet-walletconnect";

const registry = new WalletRegistry([
  walletConnectWallet({
    projectId: import.meta.env.VITE_WALLETCONNECT_PROJECT_ID,
    metadata: {
      name: "My Kadena App",
      description: "Pact 5 dApp",
      url: "https://example.com",
      icons: ["https://example.com/icon.png"],
    },
    onDisplayUri: (uri) => {
      // Pass `uri` to `<ConnectModal pairingUri={uri} />` or a QR code component
      console.log("WalletConnect URI:", uri);
    },
  }),
]);

await registry.connect("walletconnect", "mainnet01");
```

## Key Exports & Options

| Export | Description |
|---|---|
| `walletConnectWallet(options)` | Creates a `Wallet` adapter (`id: "walletconnect"`, `kind: "remote"`) |
| `WalletConnectWalletOptions` | Adapter options type |
| `WalletConnectMetadata`, `WalletConnectSession`, `WalletConnectNamespace`, `SignClientLike` | Structural WalletConnect v2 types |

| Option | Default | Description |
|---|---|---|
| `projectId` | *(required)* | WalletConnect Cloud project ID |
| `relayUrl` | `"wss://relay.walletconnect.com"` | Custom WalletConnect relay URL |
| `metadata` | — | App metadata displayed in the remote wallet |
| `pairingTopic` | — | Existing pairing topic to reuse |
| `onDisplayUri` | — | Callback receiving the pairing URI for QR display |
| `client` | lazy `SignClient.init(...)` | Pre-initialized `SignClientLike` or async factory |
| `runtime` | auto-resolved | Explicit `WalletRuntime` (`@pactbox/wasm` or `@pactbox/node`) |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/wallets.md`](../../site/docs/sdk/wallets.md)
- **Related:** [`@pactbox/wallet`](../wallet/README.md), [`@pactbox/wallet-ui`](../wallet-ui/README.md), [`@pactbox/react`](../react/README.md)
- **License:** `BSD-3-Clause`

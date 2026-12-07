# `@pact-toolbox/wallet-ui`

Framework-agnostic Kadena wallet UI rendered inside an isolated Shadow DOM: the connect dialog, wallet button & account menu, custom elements (`<pact-connect-button>`, `<pact-connect-dialog>`), 6 built-in theme presets, and an optional `./dev` entrypoint for the development wallet panel so production bundles carry zero dev-wallet UI.

## Installation

```bash
npm install @pact-toolbox/wallet-ui @pact-toolbox/wallet @pact-toolbox/wasm
# or: bun add @pact-toolbox/wallet-ui @pact-toolbox/wallet @pact-toolbox/wasm
# or: pnpm add @pact-toolbox/wallet-ui @pact-toolbox/wallet @pact-toolbox/wasm
```

## Quick Start

```ts
import { WalletRegistry } from "@pact-toolbox/wallet";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { mountConnectButton, mountConnectDialog } from "@pact-toolbox/wallet-ui";

const registry = new WalletRegistry([eckoWallet()]);
const host = document.getElementById("wallet-button")!;

const button = mountConnectButton(host, {
  registry,
  networkId: "testnet06",
  theme: "kadena",
  branding: { appName: "My Kadena App" },
});

// Update props live without tearing down the shadow root
button.update({ balance: "42.50" });

// Unmount when done
// button();

// Or mount the connect dialog standalone:
const dialog = mountConnectDialog(document.body, {
  registry,
  networkId: "testnet06",
  open: true,
  onOpenChange: (open) => dialog.update({ open }),
});
```

For development environments only, mount the isolated dev-wallet panel from `@pact-toolbox/wallet-ui/dev`:

```ts
import { mountDevWallet } from "@pact-toolbox/wallet-ui/dev";
```

## Entrypoints & Key Exports

| Subpath | Exports | Purpose |
|---|---|---|
| `@pact-toolbox/wallet-ui` | `mountConnectButton`, `mountConnectDialog`, `registerWalletElements`, `createWalletTheme`, `WALLET_THEME_PRESETS` | Production connect dialog, wallet button, custom elements (`<pact-connect-button>`, `<pact-connect-dialog>`), and theming |
| `@pact-toolbox/wallet-ui/dev` | `mountDevWallet`, `registerDevWalletElement`, `WalletView`, `approveSigning`, `approveExternalSigning`, `requestConnection`, `requestUnlock`, `inspectedOf`, `FUND_AMOUNT` | Development wallet panel and interactive signing / connection / unlock approval dialogs |

### Theme Presets & Options (`WalletUiTheme`)

- **Presets (`WALLET_THEME_PRESETS`):** `"default"`, `"midnight"`, `"kadena"`, `"emerald"`, `"violet"`, `"minimal"`
- **Overrides:** `mode` (`"auto" | "light" | "dark"`), `base` (`"neutral" | "zinc" | "mist"`), `accent`, `accentColor`, `accentForeground`, `radius`, `density` (`"compact" | "comfortable"`), `fontFamily`, `monoFontFamily`, `numericFontFamily`, `tokens` (`light` / `dark`)

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/wallets.md`](../../site/docs/sdk/wallets.md)
- **Related:** [`@pact-toolbox/react`](../react/README.md), [`@pact-toolbox/wallet`](../wallet/README.md), [`@pact-toolbox/dev-wallet`](../dev-wallet/README.md)
- **License:** `BSD-3-Clause`

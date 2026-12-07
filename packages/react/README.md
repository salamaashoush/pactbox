# `@pact-toolbox/react`

Declarative React provider, reactive hooks, and Shadow DOM wallet UI components for Kadena & Pact 5 applications (React 18+).

## Installation

```bash
npm install @pact-toolbox/react @pact-toolbox/wallet-ecko
# or: bun add @pact-toolbox/react @pact-toolbox/wallet-ecko
# or: pnpm add @pact-toolbox/react @pact-toolbox/wallet-ecko
```

`@pact-toolbox/react` brings `@pact-toolbox/wasm`, `@pact-toolbox/wallet`, and `@pact-toolbox/wallet-ui` as dependencies and requires `react >= 18.0.0`.

## Quick Start

```tsx
import {
  ConnectButton,
  PactProvider,
  useAccount,
  useBalance,
  useLocalRead,
  useSendTransaction,
} from "@pact-toolbox/react";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { exec } from "@pact-toolbox/wasm";
import { chains, network, onDeployed } from "virtual:pact-toolbox/network";

const wallets = [eckoWallet()];

function Dashboard() {
  const { address, isConnected } = useAccount();
  const { balance } = useBalance();
  const { data: greeting } = useLocalRead<string>(() => exec(`(format "Hi {}" ["${address ?? "guest"}"])`), [address]);
  const { send, isPending } = useSendTransaction();

  return (
    <div>
      <ConnectButton />
      {isConnected && <p>{address} — {balance ?? "..."} KDA</p>}
      <p>{greeting}</p>
      <button disabled={isPending} onClick={() => void send(exec(`(+ 1 2)`))}>
        Send Transaction
      </button>
    </div>
  );
}

export function App() {
  return (
    <PactProvider network={network} chains={chains} wallets={wallets} onDeployed={onDeployed} theme="kadena">
      <Dashboard />
    </PactProvider>
  );
}
```

## Key Exports

| Category | Exports |
|---|---|
| **Provider & Context** | `PactProvider`, `usePact` |
| **Wallet & Account Hooks** | `useAccount`, `useWallets`, `useConnect`, `useSign` |
| **Chain & Contract Hooks** | `useBalance`, `useBalances`, `useLocalRead`, `useSendTransaction`, `useCrossChainTransfer` |
| **UI Components** | `ConnectButton` (with optional render prop), `ConnectModal`, `AccountAvatar` |

### `<PactProvider>` Props

| Prop | Purpose |
|---|---|
| `network` | Target `Network` (from `virtual:pact-toolbox/network` or `network(...)`) |
| `wallets` / `registry` | Explicit wallet adapters or pre-built `WalletRegistry` (auto-discovers announced Kadena providers by default) |
| `chainId` / `chains` | Default chain ID (`"0"`) and available chains for multi-chain apps |
| `autoReconnect` | Reconnect the last chosen wallet on mount (default `true`) |
| `theme` / `branding` | Default `@pact-toolbox/wallet-ui` theme preset/tokens and branding inherited by `ConnectButton` & `ConnectModal` |
| `onDeployed` | Hot-redeploy subscription from `virtual:pact-toolbox/network` to auto-refresh read hooks after contract edits |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/react.md`](../../site/docs/sdk/react.md)
- **Related:** [`@pact-toolbox/wallet-ui`](../wallet-ui/README.md), [`@pact-toolbox/wallet`](../wallet/README.md), [`@pact-toolbox/unplugin`](../unplugin/README.md)
- **License:** `BSD-3-Clause`

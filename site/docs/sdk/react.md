---
title: "React SDK (@pact-toolbox/react)"
description: "Declarative React 18 & 19 provider, hooks for accounts, balances, local reads, transactions, and cross-chain transfers, plus themed Shadow DOM wallet UI components."
---

# React SDK (`@pact-toolbox/react`)

`@pact-toolbox/react` wraps [`@pact-toolbox/wasm`](/sdk/runtime), [`@pact-toolbox/wallet`](/sdk/wallets), and [`@pact-toolbox/wallet-ui`](/sdk/wallets) into a declarative React 18 & 19 integration. It handles EIP-6963 wallet discovery safely under React StrictMode, remembers the user's last wallet, automatically invalidates read hooks after transactions or `pact dev` hot redeploys, and ships drop-in Shadow DOM wallet components.

## Installation

```bash
npm install @pact-toolbox/react @pact-toolbox/wasm @pact-toolbox/wallet-ecko @pact-toolbox/wallet-chainweaver
```

Peer dependency: `react >= 18.0.0`.

## Setup: `<PactProvider>`

Wrap your application root in `<PactProvider>`. Pair it with `virtual:pact-toolbox/network` (from [`@pact-toolbox/unplugin`](/sdk/bundlers)) for zero-config switching between `pact dev` and production networks.

```tsx
import { PactProvider, ConnectButton } from "@pact-toolbox/react";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";
import { network, chains, onDeployed } from "virtual:pact-toolbox/network";

const wallets = [eckoWallet(), chainweaverWallet()];

export function App() {
  return (
    <PactProvider
      network={network}
      chains={chains}
      chainId={chains[0] ?? "0"}
      wallets={wallets}
      onDeployed={onDeployed}
      theme="kadena"
      branding={{ appName: "Kadena Todo" }}
    >
      <header>
        <ConnectButton />
      </header>
      <main>{/* Your dApp */}</main>
    </PactProvider>
  );
}
```

### `PactProviderProps`

| Prop | Type | Default | Description |
| --- | --- | --- | --- |
| `network` | `Network` | *required* | Target Kadena network descriptor from `virtual:pact-toolbox/network` or `network(...)`. |
| `client` | `Client` | `createClient(network)` | Optional pre-built Chainweb client. Automatically closed on unmount when provider-owned. |
| `fetch` | `Fetch` | `globalThis.fetch` | Optional custom `fetch` forwarded to `createClient` and `accounts`. |
| `registry` | `WalletRegistry` | created internally | Optional pre-constructed `WalletRegistry`. When omitted, `<PactProvider>` creates one and manages EIP-6963 `kadena:announceProvider` discovery inside a StrictMode-safe effect. |
| `wallets` | `readonly Wallet[]` | `[]` | Explicit wallet adapters to register alongside auto-discovered providers. |
| `registryOptions` | `WalletRegistryOptions` | `{}` | Options forwarded to `new WalletRegistry(...)` (`storage`, `storageKey`, `discover`, `runtime`, `targetWindow`). |
| `chainId` | `string \| number` | `"0"` | Default Chainweb chain ID used by `useBalance`, `useLocalRead`, `useSendTransaction`, and `useCrossChainTransfer`. |
| `chains` | `readonly (string \| number)[]` | `[chainId]` | Available chains for multi-chain apps (used as the default chain list in `useBalances`). |
| `autoReconnect` | `boolean` | `true` | Reconnects the previously used wallet on mount (including late-announcing EIP-6963 providers like the dev wallet). |
| `theme` | `WalletUiTheme \| WalletThemePresetName` | `"default"` | Default theme preset (`"default"`, `"midnight"`, `"kadena"`, `"emerald"`, `"violet"`, `"minimal"`) or token overrides inherited by `<ConnectButton>` and `<ConnectModal>`. |
| `branding` | `WalletUiBranding` | `{}` | Default app name, icon, labels, and wallet descriptions inherited by `<ConnectButton>` and `<ConnectModal>`. |
| `onDeployed` | `(listener: () => void) => () => void` | — | Hot-deploy subscription (such as `onDeployed` from `virtual:pact-toolbox/network`). Increments `chainRevision` on every contract redeploy so all read hooks refetch automatically. |

## Hooks Reference

### `usePact()`

Returns the active `PactContextValue`:

```ts
const {
  network,
  client,
  accounts,
  registry,
  chainId,
  chains,
  setChainId,
  theme,
  branding,
  chainRevision,
  notifyChainMutated,
} = usePact();
```

Call `notifyChainMutated()` if you send a transaction directly via `client.send(...)` outside `useSendTransaction` and want `useBalance`, `useBalances`, and `useLocalRead` to refresh immediately.

### `useAccount()`

Subscribes to the active wallet and account via React's `useSyncExternalStore`.

```tsx
import { useAccount, AccountAvatar } from "@pact-toolbox/react";
import { shortenAccount } from "@pact-toolbox/wasm";

function AccountBadge() {
  const {
    account,
    accounts,
    wallet,
    network,
    address,
    publicKey, // keysetKey (`q`-prefixed for SLH-DSA), ready for Transaction#signer
    scheme,
    isConnected,
    status, // "connected" | "disconnected"
    selectAccount,
    disconnect,
  } = useAccount();

  if (!isConnected || !address) return <span>Not connected</span>;

  return (
    <div>
      <AccountAvatar address={address} label={account?.label} size={28} />
      <span>{shortenAccount(address)}</span>
      <button onClick={() => void disconnect()}>Disconnect</button>
    </div>
  );
}
```

### `useWallets()` & `useConnect()`

Use these together when building a completely custom wallet picker instead of `<ConnectButton>` / `<ConnectModal>`.

```tsx
import { useWallets, useConnect } from "@pact-toolbox/react";

function CustomWalletList() {
  const { wallets, detected, isDetecting, refresh } = useWallets();
  const { connect, disconnect, isPending, error, reset } = useConnect();

  return (
    <ul>
      {detected.map(({ wallet, available }) => (
        <li key={wallet.id}>
          <button
            disabled={!available || isPending}
            onClick={() => void connect(wallet.id)}
          >
            {wallet.name} {available ? "(Detected)" : "(Not installed)"}
          </button>
        </li>
      ))}
    </ul>
  );
}
```

### `useSign()`

Signs one or more unsigned Pact commands through the currently connected wallet without submitting them:

```ts
const { sign, isPending, error, reset } = useSign();
const [signed] = await sign([unsignedCmd]);
```

### `useBalance(options?)`

Reads an account's KDA balance on a single chain and refreshes automatically on account switches, successful transactions, or hot redeploys.

```tsx
import { useBalance } from "@pact-toolbox/react";

function BalancePill() {
  const { balance, formatted, isLoading, error, refetch } = useBalance({
    // account: "k:...", // defaults to connected account
    // chainId: "0",     // defaults to <PactProvider chainId>
    // enabled: true,
  });

  if (isLoading) return <span>Loading...</span>;
  return <span>{formatted ?? "0.00 KDA"}</span>;
}
```

### `useBalances(account?, chains?)`

Queries an account across multiple chains in parallel via `accounts.details` and computes an exact arbitrary-precision BigInt decimal sum with zero floating-point rounding.

```tsx
import { useBalances } from "@pact-toolbox/react";

function MultiChainPortfolio() {
  const { balances, details, total, formattedTotal, isLoading, error, refetch } =
    useBalances(undefined, ["0", "1", "2", "3"]);

  return (
    <div>
      <h3>Total: {formattedTotal}</h3>
      {Object.entries(balances).map(([chain, bal]) => (
        <div key={chain}>
          Chain {chain}: {bal ?? "Not created"}
        </div>
      ))}
    </div>
  );
}
```

### `useLocalRead(buildCommand, deps?, options?)`

Declarative read-only `/local` contract query hook. Accepts a builder returning either a fluent `Transaction<R>` (automatically applying `chainId`, default `sender`, and a `150_000` gas limit for read-heavy queries) or a pre-built `Command<R>`, or `null` / `undefined` to skip. In-flight requests are aborted cleanly on dependency changes or unmount.

```tsx
import { useAccount, useLocalRead } from "@pact-toolbox/react";
import { todo } from "./pact/todo.js";

function TodoList() {
  const { address } = useAccount();

  const { data, result, isLoading, error, refetch } = useLocalRead(
    () => (address ? todo.list(address) : null),
    [address],
    {
      enabled: Boolean(address),
      keepPreviousData: true,
      // refetchInterval: 15_000,
      // preflight: false,
      // signatureVerification: false,
      // chainId: "0",
    },
  );

  if (error) return <p role="alert">{error.message}</p>;
  if (isLoading && !data) return <p>Loading todos...</p>;

  return (
    <ul>
      {(data ?? []).map((item) => (
        <li key={item.id}>{item.title}</li>
      ))}
    </ul>
  );
}
```

### `useSendTransaction()`

Handles the entire write lifecycle:

1. If given a `Transaction<R>`, fills in `chainId` (from options or `<PactProvider>`), `sender` (connected account), and automatically adds a `coin.GAS` signer if no signer already covers gas.
2. If `estimateGas: true`, runs `client.estimateGas` with `gasMargin` (default `1.25`) before signing.
3. Signs via `registry.sign` unless the command is already signed (`isSigned(command)`).
4. Submits to `/send`, tracks `requestKey`, and polls `/poll` until mined.
5. Calls `notifyChainMutated()` on success so every `useBalance`, `useBalances`, and `useLocalRead` hook refreshes automatically.

```tsx
import { useAccount, useSendTransaction } from "@pact-toolbox/react";
import { coin } from "./pact/coin.js";
import { todo } from "./pact/todo.js";

function AddTodoButton({ title }: { title: string }) {
  const { address, publicKey } = useAccount();
  const { send, status, isPending, requestKey, gas, events, error, reset } =
    useSendTransaction();

  async function handleAdd() {
    if (!address || !publicKey) return;
    const tx = todo
      .add(address, title)
      .signer(publicKey, [coin.cap.GAS(), todo.cap.ACCOUNT_GUARD(address)]);

    const outcome = await send(tx, { estimateGas: true, gasMargin: 1.25 });
    console.log("Mined:", outcome.requestKey, "gas:", outcome.gas);
  }

  return (
    <button disabled={isPending} onClick={() => void handleAdd()}>
      {status === "signing" && "Approve in wallet..."}
      {status === "sending" && "Broadcasting..."}
      {status === "polling" && "Confirming..."}
      {(status === "idle" || status === "success" || status === "error") && "Add Todo"}
    </button>
  );
}
```

`status` transitions through `"idle" | "signing" | "sending" | "polling" | "success" | "error"`.

### `useCrossChainTransfer()`

Declarative cross-chain KDA transfer hook wrapping `accounts.transfer({ toChain, onState })` and `accounts.resume(state)` with live progress tracking across `"idle" | "starting" | "spv" | "finishing" | "complete" | "error"`.

```tsx
import { useCrossChainTransfer } from "@pact-toolbox/react";

function CrossChainBridgeForm() {
  const { transfer, resume, step, state, result, isPending, error, reset } =
    useCrossChainTransfer();

  async function sendAcrossChains() {
    await transfer({
      to: "k:recipient-pubkey",
      amount: "10.0",
      fromChain: "0",
      toChain: "1",
      onState: (next) => {
        localStorage.setItem("pending-xchain", JSON.stringify(next));
      },
    });
    localStorage.removeItem("pending-xchain");
  }

  async function resumeSaved() {
    const raw = localStorage.getItem("pending-xchain");
    if (!raw) return;
    await resume(JSON.parse(raw));
    localStorage.removeItem("pending-xchain");
  }

  return (
    <div>
      <button disabled={isPending} onClick={() => void sendAcrossChains()}>
        Transfer 0 -&gt; 1 ({step})
      </button>
      {error && <button onClick={() => void resumeSaved()}>Resume Transfer</button>}
    </div>
  );
}
```

## Components

### `<ConnectButton>`

Drop-in wallet connect button and account switcher backed by `@pact-toolbox/wallet-ui`'s Shadow DOM island (lazy-loaded on mount). Automatically fetches and displays the active account's live KDA balance via `useBalance`.

```tsx
import { ConnectButton } from "@pact-toolbox/react";

// Default Shadow DOM pill with live balance and account menu:
<ConnectButton showBalance theme="midnight" />

// Render-prop escape hatch for 100% custom markup while keeping <ConnectModal>:
<ConnectButton>
  {({ isConnected, address, formattedBalance, openConnectModal, disconnect }) =>
    isConnected ? (
      <button onClick={() => void disconnect()}>
        {address} ({formattedBalance})
      </button>
    ) : (
      <button onClick={openConnectModal}>Sign in with Kadena</button>
    )
  }
</ConnectButton>
```

### `<ConnectModal>`

Controlled standalone connect dialog for apps that manage their own trigger button:

```tsx
import { useState } from "react";
import { ConnectModal } from "@pact-toolbox/react";

function Header() {
  const [open, setOpen] = useState(false);

  return (
    <>
      <button onClick={() => setOpen(true)}>Connect Wallet</button>
      <ConnectModal
        open={open}
        onOpenChange={setOpen}
        onConnected={(walletId) => console.log("Connected:", walletId)}
      />
    </>
  );
}
```

### `<AccountAvatar>`

Pure React deterministic gradient monogram avatar derived from any Kadena account address (strips `k:` / `q:` prefixes automatically for the monogram letter):

```tsx
import { AccountAvatar } from "@pact-toolbox/react";

<AccountAvatar address="k:584deb..." label="Alice" size={32} />
```

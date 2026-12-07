---
title: "Wallets, Adapters & Shadow DOM UI"
description: "Headless WalletRegistry, EIP-6963 kadena:announceProvider discovery, wallet adapters, standalone zero-compiler Dev Wallet, and Shadow DOM UI components."
---

# Wallets, Adapters & Shadow DOM UI

The wallet stack is split into four clean, framework-agnostic layers so your dApp only bundles the adapters it needs, verifies every signature in Rust, and renders isolated UI without CSS conflicts:

1. **Core (`@pact-toolbox/wallet`)** — `Wallet` interface, `WalletRegistry`, EIP-6963-style provider discovery, `keypairWallet`, and Rust KIP-15/Chainweaver signature verification.
2. **Adapters** — `@pact-toolbox/wallet-ecko`, `@pact-toolbox/wallet-chainweaver`, `@pact-toolbox/wallet-walletconnect`, `@pact-toolbox/wallet-magic`, and `@pact-toolbox/wallet-dev`.
3. **Standalone Dev Wallet (`@pact-toolbox/dev-wallet`)** — Zero-compiler WASM keystore with IndexedDB storage, worker-isolated Argon2id unlock, and a Rust-enforced `mainnet01` refusal gate.
4. **Shadow DOM UI (`@pact-toolbox/wallet-ui`)** — Drop-in connect button, connect modal, custom elements, 6 theme presets, and the `./dev` wallet panel.

## Live UI Preview

Both `@pact-toolbox/wallet-ui` surfaces render inside isolated Shadow DOM roots and automatically follow your app's light or dark theme:

<div className="kda-doc-preview-grid">
  <figure className="kda-doc-preview-card">
    <div className="kda-doc-preview-stage">
      <img
        src="/screenshots/wallet-connect-light.png"
        alt="ConnectModal rendered by @pact-toolbox/wallet-ui in light mode"
        className="kda-img-light"
      />
      <img
        src="/screenshots/wallet-connect-dark.png"
        alt="ConnectModal rendered by @pact-toolbox/wallet-ui in dark mode"
        className="kda-img-dark"
      />
    </div>
    <figcaption className="kda-doc-preview-caption">
      <strong>ConnectModal</strong> — EIP-6963 wallet discovery with 6 built-in theme presets.
    </figcaption>
  </figure>
  <figure className="kda-doc-preview-card">
    <div className="kda-doc-preview-stage">
      <img
        src="/screenshots/wallet-dev-light.png"
        alt="DevWallet panel rendered by @pact-toolbox/wallet-ui/dev in light mode"
        className="kda-img-light"
      />
      <img
        src="/screenshots/wallet-dev-dark.png"
        alt="DevWallet panel rendered by @pact-toolbox/wallet-ui/dev in dark mode"
        className="kda-img-dark"
      />
    </div>
    <figcaption className="kda-doc-preview-caption">
      <strong>DevWallet</strong> — Multi-account local signer, faucet, and signing history.
    </figcaption>
  </figure>
</div>

## Discovery, Signing & Shadow DOM Flow

```mermaid
sequenceDiagram
  participant Page as dApp / WalletRegistry
  participant Window as window (EIP-6963 Events)
  participant Wallet as Wallet Adapter / DevWallet
  participant Rust as Rust Runtime (WASM / Node)
  participant UI as @pact-toolbox/wallet-ui (Shadow Root)

  Page->>Window: dispatchEvent("kadena:requestProvider")
  Wallet-->>Window: dispatchEvent("kadena:announceProvider", { info, provider })
  Window->>Page: providerToWallet(detail) -> registry.register(wallet)
  UI->>Page: User clicks wallet in ConnectDialog
  Page->>Wallet: connect(networkId) -> Account[]
  Page->>Rust: quicksignRequest(commands, dialect)
  Page->>Wallet: sign(commands)
  Wallet-->>Page: Raw quicksign JSON response
  Page->>Rust: quicksignResponse(commands, response)
  Note over Rust: Verifies command hash & every signature cryptographically
  Rust-->>Page: Verified UnsignedCommand[]
```

## Core: `@pact-toolbox/wallet`

### `WalletRegistry`

`WalletRegistry` is a headless store that discovers announced providers, probes installed wallets in parallel, remembers the last connected wallet per origin (default `localStorage` key `"pact-toolbox:wallet"`), handles StrictMode/concurrent connect races cleanly, and notifies subscribers on changes.

```ts
import { WalletRegistry } from "@pact-toolbox/wallet";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";

const registry = new WalletRegistry(
  [eckoWallet(), chainweaverWallet()],
  {
    discover: true, // listens for `kadena:announceProvider` (default: true)
    // storage: window.localStorage, // pass `null` to disable persistence
    // storageKey: "pact-toolbox:wallet",
  },
);

// Probe all registered + discovered wallets in parallel
const detected = await registry.detect();
// [{ wallet, available: true }, ...]

// Reconnect last wallet if available, or connect explicitly
await registry.reconnect("testnet06");
await registry.connect("ecko", "testnet06");

// Sign commands (every signature is verified in Rust before resolving)
const [signed] = await registry.sign([unsignedCommand]);

// Subscribe to account, network, or connection updates
const unsubscribe = registry.onChange(() => {
  console.log("Active account:", registry.account?.accountName);
});

// Clean up EIP-6963 listener when done
registry.dispose();
```

### EIP-6963-Style Provider Discovery

Instead of multiple wallets racing to overwrite `window.kadena`, `@pact-toolbox/wallet` implements an EIP-6963-style handshake over two DOM events:

- `KADENA_REQUEST_PROVIDER_EVENT` (`"kadena:requestProvider"`) — dispatched by dApps on mount.
- `KADENA_ANNOUNCE_PROVIDER_EVENT` (`"kadena:announceProvider"`) — dispatched by wallets carrying `{ info: KadenaProviderInfo, provider: KadenaProvider }`.

```ts
import {
  announceKadenaProvider,
  discoverKadenaProviders,
  providerToWallet,
} from "@pact-toolbox/wallet";

// Wallet side: announce a standard KadenaProvider without clobbering existing extensions
const stopAnnouncing = announceKadenaProvider(
  {
    info: {
      uuid: crypto.randomUUID(),
      id: "my-wallet",
      name: "My Kadena Wallet",
      rdns: "com.example.mywallet",
      kind: "injected",
    },
    provider: myKadenaProvider,
  },
  { installGlobal: true }, // only sets window.kadena if absent
);

// dApp side (automatic inside WalletRegistry when discover !== false):
const stopDiscovering = discoverKadenaProviders((detail) => {
  registry.register(providerToWallet(detail));
});
```

### `keypairWallet` (Headless Node Scripts & Tests)

For CLI tools, bots, and automated tests, `keypairWallet` implements the exact same `Wallet` interface using in-memory Ed25519 or SLH-DSA secret keys:

```ts
import { keypairWallet } from "@pact-toolbox/wallet";
import { keygen } from "@pact-toolbox/node";

const ed = keygen();
const pq = keygen("SLH-DSA-SHA2-128s");

const wallet = keypairWallet({
  networkId: "development",
  keys: [
    { secret: ed.secretKey, label: "Operator" },
    { secret: pq.secretKey, label: "Post-Quantum Signer" },
  ],
});

await wallet.connect("development");
const [signed] = await wallet.sign([unsignedCmd]);
```

## Wallet Adapters

| Package | Factory | Dialect / Transport | Peer Dependencies |
| --- | --- | --- | --- |
| `@pact-toolbox/wallet-ecko` | `eckoWallet(options?)` | `window.kadena` (`kda_requestQuickSign`, `kip15` `commandSigDatas`) | None |
| `@pact-toolbox/wallet-chainweaver` | `chainweaverWallet(options?)` | Local HTTP `http://127.0.0.1:9467/v1/quicksign` (`chainweaver` `cmdSigDatas`) | None |
| `@pact-toolbox/wallet-walletconnect` | `walletConnectWallet(options)` | WalletConnect v2 `kadena` namespace (`kadena_quicksign_v1`, KIP-38 `kadena_getAccounts_v2`) | `@walletconnect/sign-client` `^2.0.0` |
| `@pact-toolbox/wallet-magic` | `magicWallet(options)` | Magic SpireKey (`loginWithSpireKey`, `signTransactionWithSpireKey`) | `magic-sdk` `^33.14.0`, `@magic-ext/kadena` `^5.8.0` |
| `@pact-toolbox/wallet-dev` | `devWalletAdapter(devWallet, options?)` | Wraps `@pact-toolbox/dev-wallet` as a `Wallet` adapter | None (`@pact-toolbox/dev-wallet` is a direct dependency) |

### Adapter Configuration Examples

```ts
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";
import { walletConnectWallet } from "@pact-toolbox/wallet-walletconnect";
import { magicWallet } from "@pact-toolbox/wallet-magic";

// eckoWALLET (also inspects parent window in same-origin preview iframes)
const ecko = eckoWallet({ detectTimeoutMs: 150 });

// Chainweaver desktop (serializes requests one at a time; silent emptyList probe)
const chainweaver = chainweaverWallet({
  url: "http://127.0.0.1:9467/v1/quicksign",
  detectTimeoutMs: 1500,
});

// WalletConnect v2 (forward URI to ConnectButton / ConnectModal `pairingUri`)
const wc = walletConnectWallet({
  projectId: import.meta.env.VITE_WC_PROJECT_ID,
  metadata: {
    name: "My Kadena dApp",
    description: "Pact 5 application",
    url: window.location.origin,
    icons: [],
  },
  onDisplayUri: (uri) => setPairingUri(uri),
});

// Magic SpireKey
const magic = magicWallet({
  apiKey: import.meta.env.VITE_MAGIC_KEY,
  chainId: "0",
  createAccountsOnChain: true,
});
```

## Standalone Development Wallet (`@pact-toolbox/dev-wallet`)

`@pact-toolbox/dev-wallet` is an isolated, zero-compiler WASM wallet (`kda-pact-dev-wallet-wasm`) built for local development, browser sandboxes, and testnet prototyping.

### Security Architecture

- **Zero compiler dependencies:** Enforced in CI (`just wallets-check`), so the dev wallet never pulls in `kda-pact-vm` or compiler crates.
- **Worker-isolated Argon2id:** By default (`workerBackend()`), all Rust keystore unlocking and signing run in a dedicated Web Worker (`@pact-toolbox/dev-wallet/worker`). Calling `wallet.lock()` terminates and restarts the worker, immediately reclaiming Argon2id memory and clearing unlocked secret material.
- **IndexedDB sealed records:** User-created or imported keys are stored as standard `pact` keystore v1 sealed JSON records in IndexedDB (`indexedDbStore()` in browsers, `memoryStore()` in Node/tests).
- **Rust-enforced `mainnet01` gate:** The network gate executes inside Rust, not JavaScript. `mainnet01` is **unconditionally refused** at all times, `testnet06` (`TESTNET`) is disabled by default until explicitly enabled via `setTestnet(true)`, and local development accounts only ever sign on `localNetwork`.
- **TOCTOU approval pinning:** When a signing request prompts the user, approvals pin the exact reviewed public keys so keys unlocked concurrently cannot sign silently.

```ts
import { DevWallet, TESTNET } from "@pact-toolbox/dev-wallet";
import {
  devWalletAdapter,
  createDevWalletProvider,
  injectDevWalletProvider,
} from "@pact-toolbox/wallet-dev";

const devWallet = new DevWallet({ local: "development" });

// Load published local development accounts (no passphrase; local network only)
await devWallet.holdDevAccounts(devAccounts);

// Create and persist an Argon2id-sealed keystore v1 key (Ed25519 or SLH-DSA)
await devWallet.create("deployer", "strong-passphrase");
await devWallet.create("pq-key", "strong-passphrase", "", "SLH-DSA-SHA2-128s");

// Enable testnet06 signing explicitly (mainnet01 always throws)
await devWallet.setTestnet(true);

// Option A: Register directly with WalletRegistry
registry.register(devWalletAdapter(devWallet, { urls: ["http://127.0.0.1:1848"] }));

// Option B: Announce via EIP-6963 (`kadena:announceProvider`) and fallback `window.kadena`
const provider = createDevWalletProvider(devWallet, {
  urls: ["http://127.0.0.1:1848"],
  onConnectRequest: async (req) => req.accounts,
  onSignRequest: async (req) => confirm(`Sign ${req.reviews.length} command(s)?`),
});
const detach = injectDevWalletProvider(provider);

// Lock wallet (terminates worker & drops all unlocked keys)
await devWallet.lock();
```

## Shadow DOM UI (`@pact-toolbox/wallet-ui`)

`@pact-toolbox/wallet-ui` renders the connect dialog, wallet trigger button, account switcher, and development wallet panel inside an **isolated Shadow DOM root**. Host page CSS frameworks (Tailwind, Bootstrap, resets) cannot break wallet UI layout, and wallet UI styles never leak into your app.

### Imperative Mounting & Custom Elements

Every mounter returns a `MountHandle<P>` — call `handle.update(partialProps)` to update props without tearing down the shadow root or closing open dialogs, and call `handle()` to unmount.

```ts
import {
  mountConnectButton,
  mountConnectDialog,
  registerWalletElements,
} from "@pact-toolbox/wallet-ui";

// 1. Imperative mounting into any DOM container (works in Vue, Svelte, vanilla JS)
const handle = mountConnectButton(document.getElementById("wallet-slot")!, {
  registry,
  networkId: "testnet06",
  balance: "42.50",
  theme: "kadena",
  branding: {
    appName: "Kadena DEX",
    connectLabel: "Connect Wallet",
  },
});

handle.update({ balance: "40.00" }); // live update without remounting
handle(); // unmount

// 2. Or register Web Components once for any framework
registerWalletElements();
// Registers <pact-connect-button> and <pact-connect-dialog>
const el = document.querySelector("pact-connect-button") as HTMLElement & { props: unknown };
el.props = { registry, networkId: "testnet06", theme: "emerald" };
```

### Theme Presets & Customization

`@pact-toolbox/wallet-ui` ships **6 built-in theme presets** (`WALLET_THEME_PRESETS`):

| Preset | Mode | Base | Accent | Radius | Notes |
| --- | --- | --- | --- | --- | --- |
| `"default"` | `"auto"` | `"neutral"` | `"blue"` | `"lg"` | Balanced neutral surfaces following page/system color scheme. |
| `"midnight"` | `"dark"` | `"mist"` | `"blue"` | `"lg"` | Deep slate/navy dark palette (`#090d16` background, `#0f1624` cards). |
| `"kadena"` | `"auto"` | `"zinc"` | `"emerald"` | `"lg"` | Kadena signature emerald accent (`#10b981`) over zinc surfaces. |
| `"emerald"` | `"auto"` | `"neutral"` | `"emerald"` | `"lg"` | Neutral surfaces with emerald accent. |
| `"violet"` | `"auto"` | `"zinc"` | `"violet"` | `"lg"` | Zinc surfaces with violet accent. |
| `"minimal"` | `"auto"` | `"neutral"` | `"neutral"` | `"md"` | Monochrome accent with tighter medium border radius. |

Customize any preset with `WalletUiTheme` or resolve a full theme object via `createWalletTheme`:

```ts
import { createWalletTheme, type WalletUiTheme } from "@pact-toolbox/wallet-ui";

const customTheme: WalletUiTheme = {
  preset: "kadena",
  mode: "dark",
  radius: "full",
  density: "compact",
  fontFamily: "Inter, sans-serif",
  monoFontFamily: "JetBrains Mono, monospace",
  tokens: {
    dark: {
      background: "#0b1117",
      border: "#1e293b",
    },
  },
};

const resolved = createWalletTheme(customTheme);
```

### Development Wallet Panel (`@pact-toolbox/wallet-ui/dev`)

The `./dev` subpath is split out so production apps never bundle development wallet UI. It exports the full account/key management panel and interactive approval modals:

```ts
import {
  mountDevWallet,
  registerDevWalletElement,
  approveSigning,
  approveExternalSigning,
  requestConnection,
  requestUnlock,
  FUND_AMOUNT,
} from "@pact-toolbox/wallet-ui/dev";

// Mount full DevWallet panel in an isolated Shadow DOM container
const devHandle = mountDevWallet(document.getElementById("dev-wallet")!, {
  wallet: devWallet,
  accounts: devAccounts,
  chains: [0, 1],
  chain: 0,
  balances: async (accts) => fetchChainBalances(accts, [0, 1]),
  total: async (values) => sumDecimals(values), // exact Pact decimal sum from @pact-toolbox/toolchain-wasm
  version: 0,
  networkLabel: "development",
  theme: "kadena",
});

// Or register the <pact-dev-wallet> custom element
registerDevWalletElement();
```

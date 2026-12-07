---
title: "Bundler Plugins (@pact-toolbox/unplugin)"
description: "Vite, Rsbuild, Rspack, webpack, and Next.js adapters over pact dev with typed virtual modules, automatic SSR runtime swapping, and production secret scanning."
---

# Bundler Plugins (`@pact-toolbox/unplugin`)

`@pact-toolbox/unplugin` integrates your Pact project (`pact.toml`) directly into your frontend dev server and production build. In development, it starts or attaches to `pact dev`, serves typed virtual modules (`virtual:pact-toolbox/network` and `virtual:pact-toolbox/dev-wallet`), forwards contract deploy errors to your browser, and automatically injects the development wallet. In production, it strips all dev-wallet code, enforces a real target network, and scans every emitted asset for leaked development secret keys.

## Supported Entrypoints

| Bundler / Purpose | Subpath | Export |
| --- | --- | --- |
| **Vite** | `@pact-toolbox/unplugin/vite` | `pactToolbox(options?)` |
| **Rsbuild** | `@pact-toolbox/unplugin/rsbuild` | `pluginPactToolbox(options?)` |
| **Rspack** | `@pact-toolbox/unplugin/rspack` | `pactToolbox(options?)` |
| **webpack** | `@pact-toolbox/unplugin/webpack` | `pactToolbox(options?)` |
| **Next.js (Turbopack & webpack)** | `@pact-toolbox/unplugin/next` | `withPactToolbox(nextConfig?, options?)` |
| **Next.js Root Layout Overlay** | `@pact-toolbox/unplugin/next/dev-wallet` | `PactDevWallet` |
| **TypeScript Virtual Module Types** | `@pact-toolbox/unplugin/client` | Ambient declarations for `virtual:pact-toolbox/*` |

:::warning Rsbuild Export Naming
Notice that the Rsbuild entrypoint follows Rsbuild's plugin naming convention and exports `pluginPactToolbox` (not `pactToolbox`).
:::

## Installation

```bash
npm install -D @pact-toolbox/unplugin @pact-toolbox/toolchain
```

Add the virtual module types once in `src/env.d.ts` (or in `tsconfig.json` under `compilerOptions.types`):

```ts
/// <reference types="@pact-toolbox/unplugin/client" />
```

## Plugin Options (`PactToolboxPluginOptions`)

Every bundler adapter accepts the same options object:

| Option | Type | Default | Description |
| --- | --- | --- | --- |
| `root` | `string` | bundler root or `process.cwd()` | Directory inside (or at) the Pact project containing `pact.toml`. |
| `network` | `string` | local network in dev; `PACT_NETWORK` in prod | Network name from `pact.toml` to run in development or target in production builds. |
| `allowLocal` | `boolean` | `false` | Allows building a production bundle against a local network (intended only for preview / E2E builds). |
| `pactBin` | `string` | bundled `@pact-toolbox/toolchain` `pact` bin | Optional explicit path to a `pact` CLI binary or script. |
| `devWallet` | `boolean` | `true` | Set to `false` to disable automatic dev-wallet injection in development mode. |
| `log` | `(line: string) => void` | `console.log` | Custom logger callback for `pact dev` output lines. |

## Bundler Setup Guides

### Vite

```ts
// vite.config.ts
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { pactToolbox } from "@pact-toolbox/unplugin/vite";

export default defineConfig({
  plugins: [react(), pactToolbox()],
});
```

What the Vite plugin does automatically:
- Sets `build.target: "es2022"` (if unset) so `@pact-toolbox/wasm`'s top-level `await` builds cleanly, and excludes `@pact-toolbox/wasm` and `@pact-toolbox/dev-wallet` from `optimizeDeps` so their `.wasm` files remain beside their JS modules.
- Starts or attaches to `pact dev` inside `configureServer`, forwards contract deploy errors to Vite's HMR error overlay, and auto-reloads once a broken deploy succeeds.
- Becomes a no-op under Vitest (`process.env.VITEST`), letting [`@pact-toolbox/vitest`](/sdk/testing-sdk) supply `virtual:pact-toolbox/network` against each worker's isolated network fork.
- Aliases `@pact-toolbox/wasm` to `@pact-toolbox/node` in server/SSR environments when `@pact-toolbox/node` is installed.
- Scans every emitted chunk and asset in `writeBundle` during production builds.

### Rsbuild

```ts
// rsbuild.config.ts
import { defineConfig } from "@rsbuild/core";
import { pluginReact } from "@rsbuild/plugin-react";
import { pluginPactToolbox } from "@pact-toolbox/unplugin/rsbuild";

export default defineConfig({
  plugins: [pluginReact(), pluginPactToolbox()],
});
```

The Rsbuild plugin uses `api.context.action === "dev"` (never `NODE_ENV`) to distinguish dev from prod, skips network checks on `rsbuild preview`, injects the dev wallet via `source.preEntry` in dev browser builds, aliases `@pact-toolbox/wasm` to `@pact-toolbox/node` for `node` targets, and scans production assets in `processAssets`.

### Rspack

```ts
// rspack.config.mjs
import { pactToolbox } from "@pact-toolbox/unplugin/rspack";

export default {
  plugins: [pactToolbox()],
};
```

### webpack

```ts
// webpack.config.mjs
import { pactToolbox } from "@pact-toolbox/unplugin/webpack";

export default {
  plugins: [pactToolbox()],
};
```

### Next.js (App Router & Pages Router)

Wrap your Next.js config with `withPactToolbox`:

```ts
// next.config.ts
import type { NextConfig } from "next";
import { withPactToolbox } from "@pact-toolbox/unplugin/next";

const nextConfig: NextConfig = {
  // your Next.js config
};

export default withPactToolbox(nextConfig);
```

Then mount `<PactDevWallet />` in your root layout (`app/layout.tsx`). In development (`phase-development-server`), `withPactToolbox` aliases `@pact-toolbox/unplugin/next/dev-wallet` to `.pact/next/dev-wallet.mjs`, which boots the dev wallet and SSE deploy-error banner. In production builds, it resolves to a zero-import no-op returning `null`.

```tsx
// app/layout.tsx
import type { ReactNode } from "react";
import { PactDevWallet } from "@pact-toolbox/unplugin/next/dev-wallet";

export default function RootLayout({ children }: { children: ReactNode }) {
  return (
    <html lang="en">
      <body>
        {children}
        <PactDevWallet />
      </body>
    </html>
  );
}
```

Next.js integration highlights:
- Works identically under both **Turbopack** (`turbopack.resolveAlias`) and **webpack** (`resolve.alias` + `.js` -> `.ts`/`.tsx` `extensionAlias`).
- Decides dev vs prod strictly from Next's `phase === "phase-development-server"`, never `NODE_ENV`, and is a no-op during `next start` (`phase-production-server`).
- Uses `.pact/dev.lock` so Next's config re-forks attach to the single running `pact dev` session instead of spawning duplicates.
- Aliases `@pact-toolbox/wasm` to `@pact-toolbox/node` for Node server bundles while keeping `@pact-toolbox/wasm` for browser bundles.
- Scans the entire `.next` output via both `compiler.runAfterProductionCompile` and webpack `processAssets`.

## Virtual Modules

### `virtual:pact-toolbox/network`

Import your active network configuration without hardcoding endpoints, chain IDs, or namespace bindings:

```ts
import {
  network,
  networks,
  chains,
  namespace,
  graphql,
  explorer,
  accounts,
  onDeployed,
} from "virtual:pact-toolbox/network";
```

| Export | Type | Development (`pact dev`) | Production (`build`) |
| --- | --- | --- | --- |
| `network` | `Network` | Active local network from `.pact/dev.json` with resolved namespace bindings. | Target network selected by `{ network }` or `PACT_NETWORK`. |
| `networks` | `Readonly<Record<string, Network>>` | All networks from `pact.toml`. | Non-local networks from `pact.toml` (local ones excluded unless `allowLocal: true`). |
| `chains` | `readonly number[]` | Active local chain IDs. | Target network's configured chains. |
| `namespace` | `string \| null` | Deployed local namespace. | Target network's deployed namespace. |
| `graphql` | `string \| null` | Local indexer GraphQL URL if running. | `null`. |
| `explorer` | `string \| null` | Local explorer URL if running. | `null`. |
| `accounts` | `readonly PublicDevAccount[]` | **Public half only** (`name`, `account`, `publicKey`, `scheme`, `keysetKey` — never secret keys). | Empty array `[]`. |
| `onDeployed` | `(cb: (ev: DeployedEvent) => void) => () => void` | Subscribes to `pact dev`'s SSE `/dev/events` stream. | No-op returning `() => {}`. |

### `virtual:pact-toolbox/dev-wallet`

Used automatically by the bundler plugins in development mode (you rarely need to import it directly):

- **In development:** instantiates `@pact-toolbox/dev-wallet`, loads the local network's published development accounts, calls `injectDevWalletProvider` so EIP-6963 discovery picks it up immediately, and connects to `/dev/events` to display a bottom error banner when a Pact deploy fails.
- **In production:** emits a tiny stub exporting empty values (`devAccounts = []`, `mountDevWallet() {}`, `PactDevWallet() { return null; }`) with **zero imports**, so neither `@pact-toolbox/dev-wallet` nor any development keys enter your production bundle.

## Production Builds & Secret Scanning

Every production build requires an explicit target network from `pact.toml`, supplied either via plugin options (`{ network: "mainnet" }`) or the `PACT_NETWORK` environment variable:

```bash
PACT_NETWORK=mainnet npm run build
```

Building against a local network fails with an error unless `{ allowLocal: true }` is passed explicitly (for preview/E2E pipelines).

### Automated Secret-Leak Gate

During every production build, `@pact-toolbox/unplugin` runs `scanOutputsForDevSecrets` (or `scanDirectoryForDevSecrets` on `.next/`) across all emitted JavaScript, WASM, CSS, and asset files. It fails the build if **any** Chainweb genesis key or project-derived development secret key (32-byte Ed25519 or 64/96/128-byte SLH-DSA) appears in any of these encodings:

1. **Hex text** (case-insensitive)
2. **Raw bytes** (as embedded inside WASM modules or binary assets)
3. **Base64 or base64url of raw bytes or hex text** at all 3 byte alignments (catching bundler-inlined data URLs)

You can also invoke the scanners directly in custom build scripts or CI checks:

```ts
import { scanDirectoryForDevSecrets, scanOutputsForDevSecrets } from "@pact-toolbox/unplugin";
import { projectInfo } from "@pact-toolbox/toolchain";

const project = projectInfo(process.cwd());
scanDirectoryForDevSecrets("./dist", project.devSecrets);
```

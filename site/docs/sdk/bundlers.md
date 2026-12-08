---
title: "Bundler Plugins (@pactbox/unplugin)"
description: "Vite, Rsbuild, Rspack, webpack, and Next.js adapters over pact dev with typed virtual modules, automatic SSR runtime swapping, and production secret scanning."
---

# Bundler Plugins (`@pactbox/unplugin`)

`@pactbox/unplugin` integrates your Pact project (`pact.toml`) directly into your frontend dev server and production build. In development, it starts or attaches to `pact dev`, serves typed virtual modules (`virtual:pactbox/network` and `virtual:pactbox/dev-wallet`), forwards contract deploy errors to your browser, and automatically injects the development wallet. In production, it strips all dev-wallet code, enforces a real target network, and scans every emitted asset for leaked development secret keys.

## Supported Entrypoints

| Bundler / Purpose | Subpath | Export |
| --- | --- | --- |
| **Vite** | `@pactbox/unplugin/vite` | `pactbox(options?)` |
| **Rsbuild** | `@pactbox/unplugin/rsbuild` | `pluginPactbox(options?)` |
| **Rspack** | `@pactbox/unplugin/rspack` | `pactbox(options?)` |
| **webpack** | `@pactbox/unplugin/webpack` | `pactbox(options?)` |
| **Next.js (Turbopack & webpack)** | `@pactbox/unplugin/next` | `withPactbox(nextConfig?, options?)` |
| **Next.js Root Layout Overlay** | `@pactbox/unplugin/next/dev-wallet` | `PactDevWallet` |
| **TypeScript Virtual Module Types** | `@pactbox/unplugin/client` | Ambient declarations for `virtual:pactbox/*` |

:::warning Rsbuild Export Naming
Notice that the Rsbuild entrypoint follows Rsbuild's plugin naming convention and exports `pluginPactbox` (not `pactbox`).
:::

## Installation

```bash
npm install -D @pactbox/unplugin @pactbox/toolchain
```

Add the virtual module types once in `src/env.d.ts` (or in `tsconfig.json` under `compilerOptions.types`):

```ts
/// <reference types="@pactbox/unplugin/client" />
```

## Plugin Options (`PactboxPluginOptions`)

Every bundler adapter accepts the same options object:

| Option | Type | Default | Description |
| --- | --- | --- | --- |
| `root` | `string` | bundler root or `process.cwd()` | Directory inside (or at) the Pact project containing `pact.toml`. |
| `network` | `string` | local network in dev; `PACT_NETWORK` in prod | Network name from `pact.toml` to run in development or target in production builds. |
| `allowLocal` | `boolean` | `false` | Allows building a production bundle against a local network (intended only for preview / E2E builds). |
| `pactBin` | `string` | bundled `@pactbox/toolchain` `pact` bin | Optional explicit path to a `pact` CLI binary or script. |
| `devWallet` | `boolean` | `true` | Set to `false` to disable automatic dev-wallet injection in development mode. |
| `log` | `(line: string) => void` | `console.log` | Custom logger callback for `pact dev` output lines. |

## Bundler Setup Guides

### Vite

```ts
// vite.config.ts
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { pactbox } from "@pactbox/unplugin/vite";

export default defineConfig({
  plugins: [react(), pactbox()],
});
```

What the Vite plugin does automatically:
- Sets `build.target: "es2022"` (if unset) so `@pactbox/wasm`'s top-level `await` builds cleanly, and excludes `@pactbox/wasm` and `@pactbox/dev-wallet` from `optimizeDeps` so their `.wasm` files remain beside their JS modules.
- Starts or attaches to `pact dev` inside `configureServer`, forwards contract deploy errors to Vite's HMR error overlay, and auto-reloads once a broken deploy succeeds.
- Becomes a no-op under Vitest (`process.env.VITEST`), letting [`@pactbox/vitest`](/sdk/testing-sdk) supply `virtual:pactbox/network` against each worker's isolated network fork.
- Aliases `@pactbox/wasm` to `@pactbox/node` in server/SSR environments when `@pactbox/node` is installed.
- Scans every emitted chunk and asset in `writeBundle` during production builds.

### Rsbuild

```ts
// rsbuild.config.ts
import { defineConfig } from "@rsbuild/core";
import { pluginReact } from "@rsbuild/plugin-react";
import { pluginPactbox } from "@pactbox/unplugin/rsbuild";

export default defineConfig({
  plugins: [pluginReact(), pluginPactbox()],
});
```

The Rsbuild plugin uses `api.context.action === "dev"` (never `NODE_ENV`) to distinguish dev from prod, skips network checks on `rsbuild preview`, injects the dev wallet via `source.preEntry` in dev browser builds, aliases `@pactbox/wasm` to `@pactbox/node` for `node` targets, and scans production assets in `processAssets`.

### Rspack

```ts
// rspack.config.mjs
import { pactbox } from "@pactbox/unplugin/rspack";

export default {
  plugins: [pactbox()],
};
```

### webpack

```ts
// webpack.config.mjs
import { pactbox } from "@pactbox/unplugin/webpack";

export default {
  plugins: [pactbox()],
};
```

### Next.js (App Router & Pages Router)

Wrap your Next.js config with `withPactbox`:

```ts
// next.config.ts
import type { NextConfig } from "next";
import { withPactbox } from "@pactbox/unplugin/next";

const nextConfig: NextConfig = {
  // your Next.js config
};

export default withPactbox(nextConfig);
```

Then mount `<PactDevWallet />` in your root layout (`app/layout.tsx`). In development (`phase-development-server`), `withPactbox` aliases `@pactbox/unplugin/next/dev-wallet` to `.pact/next/dev-wallet.mjs`, which boots the dev wallet and SSE deploy-error banner. In production builds, it resolves to a zero-import no-op returning `null`.

```tsx
// app/layout.tsx
import type { ReactNode } from "react";
import { PactDevWallet } from "@pactbox/unplugin/next/dev-wallet";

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
- Aliases `@pactbox/wasm` to `@pactbox/node` for Node server bundles while keeping `@pactbox/wasm` for browser bundles.
- Scans the entire `.next` output via both `compiler.runAfterProductionCompile` and webpack `processAssets`.

## Virtual Modules

### `virtual:pactbox/network`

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
} from "virtual:pactbox/network";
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

### `virtual:pactbox/dev-wallet`

Used automatically by the bundler plugins in development mode (you rarely need to import it directly):

- **In development:** instantiates `@pactbox/dev-wallet`, loads the local network's published development accounts, calls `injectDevWalletProvider` so EIP-6963 discovery picks it up immediately, and connects to `/dev/events` to display a bottom error banner when a Pact deploy fails.
- **In production:** emits a tiny stub exporting empty values (`devAccounts = []`, `mountDevWallet() {}`, `PactDevWallet() { return null; }`) with **zero imports**, so neither `@pactbox/dev-wallet` nor any development keys enter your production bundle.

## Production Builds & Secret Scanning

Every production build requires an explicit target network from `pact.toml`, supplied either via plugin options (`{ network: "mainnet" }`) or the `PACT_NETWORK` environment variable:

```bash
PACT_NETWORK=mainnet npm run build
```

Building against a local network fails with an error unless `{ allowLocal: true }` is passed explicitly (for preview/E2E pipelines).

### Automated Secret-Leak Gate

During every production build, `@pactbox/unplugin` runs `scanOutputsForDevSecrets` (or `scanDirectoryForDevSecrets` on `.next/`) across all emitted JavaScript, WASM, CSS, and asset files. It fails the build if **any** Chainweb genesis key or project-derived development secret key (32-byte Ed25519 or 64/96/128-byte SLH-DSA) appears in any of these encodings:

1. **Hex text** (case-insensitive)
2. **Raw bytes** (as embedded inside WASM modules or binary assets)
3. **Base64 or base64url of raw bytes or hex text** at all 3 byte alignments (catching bundler-inlined data URLs)

You can also invoke the scanners directly in custom build scripts or CI checks:

```ts
import { scanDirectoryForDevSecrets, scanOutputsForDevSecrets } from "@pactbox/unplugin";
import { projectInfo } from "@pactbox/toolchain";

const project = projectInfo(process.cwd());
scanDirectoryForDevSecrets("./dist", project.devSecrets);
```

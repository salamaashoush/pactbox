# `@pact-toolbox/unplugin`

Bundler plugins for Pact 5 projects across **Vite**, **Rsbuild**, **Rspack**, **webpack**, and **Next.js**. Automatically starts or attaches to `pact dev` in development, exposes `virtual:pact-toolbox/network` and `virtual:pact-toolbox/dev-wallet`, injects the development wallet in dev mode, aliases `@pact-toolbox/wasm` to `@pact-toolbox/node` in server environments, and scans every emitted production asset for leaked development secret keys.

## Installation

```bash
npm install -D @pact-toolbox/unplugin @pact-toolbox/toolchain
# or: bun add -D @pact-toolbox/unplugin @pact-toolbox/toolchain
# or: pnpm add -D @pact-toolbox/unplugin @pact-toolbox/toolchain
```

Add the virtual module types in your `tsconfig.json` (`types: ["@pact-toolbox/unplugin/client"]`) or `env.d.ts`:

```ts
/// <reference types="@pact-toolbox/unplugin/client" />
```

## Quick Start

### Vite (`@pact-toolbox/unplugin/vite`)

```ts
// vite.config.ts
import { defineConfig } from "vite";
import { pactToolbox } from "@pact-toolbox/unplugin/vite";

export default defineConfig({
  plugins: [pactToolbox()],
});
```

### Rsbuild (`@pact-toolbox/unplugin/rsbuild`)

```ts
// rsbuild.config.ts
import { defineConfig } from "@rsbuild/core";
import { pluginPactToolbox } from "@pact-toolbox/unplugin/rsbuild";

export default defineConfig({
  plugins: [pluginPactToolbox()],
});
```

### Next.js (`@pact-toolbox/unplugin/next` & `./next/dev-wallet`)

```ts
// next.config.ts
import { withPactToolbox } from "@pact-toolbox/unplugin/next";

export default withPactToolbox({
  reactStrictMode: true,
});
```

```tsx
// app/layout.tsx
import { PactDevWallet } from "@pact-toolbox/unplugin/next/dev-wallet";

export default function RootLayout({ children }: { children: React.ReactNode }) {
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

### Consuming Virtual Modules in App Code

```ts
import { accounts, chains, network, onDeployed } from "virtual:pact-toolbox/network";
```

## Entrypoints & Exports

| Subpath | Export(s) | Purpose |
|---|---|---|
| `@pact-toolbox/unplugin/vite` | `pactToolbox(options?)` | Vite plugin (automatically inert under Vitest) |
| `@pact-toolbox/unplugin/rsbuild` | `pluginPactToolbox(options?)` | Rsbuild plugin |
| `@pact-toolbox/unplugin/rspack` | `pactToolbox(options?)` | Rspack plugin |
| `@pact-toolbox/unplugin/webpack` | `pactToolbox(options?)` | webpack plugin |
| `@pact-toolbox/unplugin/next` | `withPactToolbox(nextConfig?, options?)` | Next.js wrapper (Turbopack & webpack) |
| `@pact-toolbox/unplugin/next/dev-wallet` | `PactDevWallet` | Dev-only React component (no-op in production builds) |
| `@pact-toolbox/unplugin/client` | Ambient `.d.ts` | TypeScript declarations for `virtual:pact-toolbox/network` & `virtual:pact-toolbox/dev-wallet` |
| `@pact-toolbox/unplugin` | `onDeployed`, `ensureDevSession`, `scanOutputsForDevSecrets`, `scanDirectoryForDevSecrets`, `renderNetworkModule`, `renderDevWalletModule` | Low-level integration helpers |

### `PactToolboxPluginOptions`

| Option | Default | Description |
|---|---|---|
| `root` | bundler root / `process.cwd()` | Directory inside or at the Pact project containing `pact.toml` |
| `network` | `pact.toml` local / `PACT_NETWORK` | Local network to run in dev, or target network for production builds |
| `allowLocal` | `false` | Permit production builds against a local network (preview / E2E only) |
| `pactBin` | `@pact-toolbox/toolchain` bin | Custom path to the `pact` CLI binary |
| `devWallet` | `true` | Set to `false` to disable automatic dev-wallet injection in dev mode |
| `log` | `console.log` | Logger callback for `pact dev` output lines |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/bundlers.md`](../../site/docs/sdk/bundlers.md)
- **Related:** [`@pact-toolbox/toolchain`](../toolchain/README.md), [`@pact-toolbox/vitest`](../vitest/README.md), [`@pact-toolbox/rstest`](../rstest/README.md), [`create-pact-toolbox-app`](../create-pact-toolbox-app/README.md)
- **License:** `BSD-3-Clause`

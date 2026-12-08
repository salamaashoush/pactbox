# `@pactbox/unplugin`

Bundler plugins for Pact 5 projects across **Vite**, **Rsbuild**, **Rspack**, **webpack**, and **Next.js**. Automatically starts or attaches to `pact dev` in development, exposes `virtual:pactbox/network` and `virtual:pactbox/dev-wallet`, injects the development wallet in dev mode, aliases `@pactbox/wasm` to `@pactbox/node` in server environments, and scans every emitted production asset for leaked development secret keys.

## Installation

```bash
npm install -D @pactbox/unplugin @pactbox/toolchain
# or: bun add -D @pactbox/unplugin @pactbox/toolchain
# or: pnpm add -D @pactbox/unplugin @pactbox/toolchain
```

Add the virtual module types in your `tsconfig.json` (`types: ["@pactbox/unplugin/client"]`) or `env.d.ts`:

```ts
/// <reference types="@pactbox/unplugin/client" />
```

## Quick Start

### Vite (`@pactbox/unplugin/vite`)

```ts
// vite.config.ts
import { defineConfig } from "vite";
import { pactbox } from "@pactbox/unplugin/vite";

export default defineConfig({
  plugins: [pactbox()],
});
```

### Rsbuild (`@pactbox/unplugin/rsbuild`)

```ts
// rsbuild.config.ts
import { defineConfig } from "@rsbuild/core";
import { pluginPactbox } from "@pactbox/unplugin/rsbuild";

export default defineConfig({
  plugins: [pluginPactbox()],
});
```

### Next.js (`@pactbox/unplugin/next` & `./next/dev-wallet`)

```ts
// next.config.ts
import { withPactbox } from "@pactbox/unplugin/next";

export default withPactbox({
  reactStrictMode: true,
});
```

```tsx
// app/layout.tsx
import { PactDevWallet } from "@pactbox/unplugin/next/dev-wallet";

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
import { accounts, chains, network, onDeployed } from "virtual:pactbox/network";
```

## Entrypoints & Exports

| Subpath | Export(s) | Purpose |
|---|---|---|
| `@pactbox/unplugin/vite` | `pactbox(options?)` | Vite plugin (automatically inert under Vitest) |
| `@pactbox/unplugin/rsbuild` | `pluginPactbox(options?)` | Rsbuild plugin |
| `@pactbox/unplugin/rspack` | `pactbox(options?)` | Rspack plugin |
| `@pactbox/unplugin/webpack` | `pactbox(options?)` | webpack plugin |
| `@pactbox/unplugin/next` | `withPactbox(nextConfig?, options?)` | Next.js wrapper (Turbopack & webpack) |
| `@pactbox/unplugin/next/dev-wallet` | `PactDevWallet` | Dev-only React component (no-op in production builds) |
| `@pactbox/unplugin/client` | Ambient `.d.ts` | TypeScript declarations for `virtual:pactbox/network` & `virtual:pactbox/dev-wallet` |
| `@pactbox/unplugin` | `onDeployed`, `ensureDevSession`, `scanOutputsForDevSecrets`, `scanDirectoryForDevSecrets`, `renderNetworkModule`, `renderDevWalletModule` | Low-level integration helpers |

### `PactboxPluginOptions`

| Option | Default | Description |
|---|---|---|
| `root` | bundler root / `process.cwd()` | Directory inside or at the Pact project containing `pact.toml` |
| `network` | `pact.toml` local / `PACT_NETWORK` | Local network to run in dev, or target network for production builds |
| `allowLocal` | `false` | Permit production builds against a local network (preview / E2E only) |
| `pactBin` | `@pactbox/toolchain` bin | Custom path to the `pact` CLI binary |
| `devWallet` | `true` | Set to `false` to disable automatic dev-wallet injection in dev mode |
| `log` | `console.log` | Logger callback for `pact dev` output lines |

## Related Packages & Docs

- **Root README:** [`../../README.md`](../../README.md)
- **SDK Docs:** [`../../site/docs/sdk/bundlers.md`](../../site/docs/sdk/bundlers.md)
- **Related:** [`@pactbox/toolchain`](../toolchain/README.md), [`@pactbox/vitest`](../vitest/README.md), [`@pactbox/rstest`](../rstest/README.md), [`create-pactbox-app`](../create-pactbox-app/README.md)
- **License:** `BSD-3-Clause`

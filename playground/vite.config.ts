import { existsSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import barq from "@barqjs/vite";
import { defineConfig, type PluginOption } from "vite";

const REPO_ROOT = fileURLToPath(new URL("..", import.meta.url));
const BARQ_ROOT = fileURLToPath(new URL("../../barq", import.meta.url));

/**
 * Fallback resolver while `../../barq/packages/arc-code` shares dependencies
 * installed under `../../barq/packages/arc/node_modules`.
 */
function resolveBarqArcCodeDeps(): PluginOption {
  const arcNodeModules = path.join(BARQ_ROOT, "packages", "arc", "node_modules");
  return {
    name: "kadena:barq-arc-code-fallback",
    resolveId(source, importer) {
      if (!importer?.includes("/packages/arc-code/src/")) return null;
      if (!source.startsWith("@codemirror/") && !source.startsWith("@lezer/")) return null;
      const pkgName = source.split("/").slice(0, 2).join("/");
      const candidate = path.join(arcNodeModules, pkgName);
      if (!existsSync(candidate)) return null;
      return this.resolve(source, path.join(BARQ_ROOT, "packages", "arc", "src", "index.ts"), {
        skipSelf: true,
      });
    },
  };
}

export default defineConfig({
  plugins: [barq() as unknown as PluginOption, resolveBarqArcCodeDeps()],
  server: {
    // Bind explicitly to IPv4 loopback so Vite detects collisions on 127.0.0.1:5173
    // and bumps cleanly to 5174 instead of dual-stack colliding on [::1]:5173.
    host: "127.0.0.1",
    fs: {
      // Allow serving linked local packages (`../packages/*` wasm assets and `../../barq`).
      allow: [REPO_ROOT, BARQ_ROOT],
    },
  },
  optimizeDeps: {
    // Keep wasm loaders unbundled so `new URL("./*.wasm", import.meta.url)` resolves cleanly.
    exclude: [
      "@pact-toolbox/toolchain-wasm",
      "@pact-toolbox/dev-wallet",
      "@pact-toolbox/wasm",
      "@pact-toolbox/zk-wasm",
      "@midnight-ntwrk/compact-runtime",
      "midnight-zkir-wasm",
      "esbuild-wasm",
    ],
  },
  resolve: {
    // The linked barq packages resolve their imports from the barq checkout;
    // these must be the one copy the page uses, or signals and editor state
    // split in two.
    dedupe: [
      "@barqjs/arc",
      "@barqjs/arc-code",
      "@barqjs/arc-monaco",
      "@barqjs/arc-workbench",
      "@barqjs/aria",
      "@barqjs/core",
      "@barqjs/css",
      "@barqjs/lucide",
      "@barqjs/primitives",
      "@barqjs/router",
      "@barqjs/server",
      "@barqjs/ui",
      "@barqjs/web",
      "monaco-editor",
      "@pact-toolbox/dev-wallet",
      "@pact-toolbox/wallet",
    ],
  },
  worker: { format: "es" },
  build: {
    target: "es2022",
    rollupOptions: {
      input: {
        main: fileURLToPath(new URL("./index.html", import.meta.url)),
        // The development wallet alone, mounted in a shadow root.
        wallet: fileURLToPath(new URL("./wallet.html", import.meta.url)),
      },
    },
  },
});

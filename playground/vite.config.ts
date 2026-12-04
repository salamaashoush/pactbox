import { fileURLToPath } from "node:url";

import barq from "@barqjs/vite";
import { defineConfig, type PluginOption } from "vite";

const REPO_ROOT = fileURLToPath(new URL("..", import.meta.url));

export default defineConfig({
  plugins: [
    barq({
      linked: "../../barq",
      boot: { workbench: "pact-playground", label: "Loading the Pact playground" },
    }) as unknown as PluginOption,
  ],
  server: {
    // Bind explicitly to IPv4 loopback so Vite detects collisions on 127.0.0.1:5173
    // and bumps cleanly to 5174 instead of dual-stack colliding on [::1]:5173.
    host: "127.0.0.1",
    fs: {
      // The toolchain's linked packages (`../packages/*`) and their wasm.
      allow: [REPO_ROOT],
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
    // The toolkit's own linked packages, one copy each beside the page's.
    dedupe: ["@pact-toolbox/dev-wallet", "@pact-toolbox/wallet"],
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

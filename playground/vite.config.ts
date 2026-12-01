import { fileURLToPath } from "node:url";

import barq from "@barqjs/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [barq()],
  server: {
    fs: {
      // Allow serving linked local packages (`../packages/*` wasm assets and `../../barq`).
      allow: [
        fileURLToPath(new URL("..", import.meta.url)),
        fileURLToPath(new URL("../../barq", import.meta.url)),
      ],
    },
  },
  optimizeDeps: {
    // Keep wasm loaders unbundled so `new URL("./wasm/*.wasm", import.meta.url)` resolves cleanly.
    exclude: ["@pact-toolbox/toolchain-wasm", "@pact-toolbox/dev-wallet", "@pact-toolbox/wasm"],
  },
  resolve: {
    // The linked barq packages resolve their imports from the barq checkout;
    // these must be the one copy the page uses, or signals and editor state
    // split in two.
    dedupe: [
      "@barqjs/arc",
      "@barqjs/aria",
      "@barqjs/core",
      "@barqjs/css",
      "@barqjs/lucide",
      "@barqjs/primitives",
      "@barqjs/router",
      "@barqjs/server",
      "@barqjs/ui",
      "@barqjs/web",
      "ghostty-web",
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

import barq from "@barqjs/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [barq()],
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
      "@codemirror/language",
      "@codemirror/state",
      "@codemirror/view",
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
        main: new URL("./index.html", import.meta.url).pathname,
        // The development wallet alone, mounted in a shadow root.
        wallet: new URL("./wallet.html", import.meta.url).pathname,
      },
    },
  },
});

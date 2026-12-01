import { createReadStream, existsSync, statSync } from "node:fs";
import type { IncomingMessage, ServerResponse } from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

import barq from "@barqjs/vite";
import { defineConfig, type PluginOption } from "vite";

const REPO_ROOT = fileURLToPath(new URL("..", import.meta.url));
const BARQ_ROOT = fileURLToPath(new URL("../../barq", import.meta.url));
const LINUX_BIN_DIR = path.join(REPO_ROOT, "target", "aarch64-unknown-linux-musl", "release");

const KADENA_LINUX_BINS: Readonly<Record<string, string>> = {
  pact: "pact",
  pactup: "pactup",
  "chainweb-node": "kda-chainweb-node",
  "kda-chainweb-node": "kda-chainweb-node",
};

function handleLinuxBinRequest(req: IncomingMessage, res: ServerResponse, next: () => void): void {
  const url = (req.url ?? "").split("?")[0] ?? "";
  if (!url.startsWith("/_kadena-bin/")) {
    next();
    return;
  }
  const name = url.slice("/_kadena-bin/".length);
  const targetBin = KADENA_LINUX_BINS[name];
  if (!targetBin) {
    res.writeHead(404, { "content-type": "text/plain; charset=utf-8" });
    res.end(`Unknown Kadena Linux binary: ${name}\n`);
    return;
  }

  const filePath = path.join(LINUX_BIN_DIR, targetBin);
  if (!existsSync(filePath)) {
    res.writeHead(404, { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store" });
    res.end(`Linux binary '${targetBin}' not built yet. Run \`just linux-bins\` at the repo root.\n`);
    return;
  }

  const st = statSync(filePath);
  const etag = `"${st.size.toString(16)}-${Math.floor(st.mtimeMs).toString(16)}"`;
  const headers = {
    "content-type": "application/octet-stream",
    "content-length": String(st.size),
    "cache-control": "no-cache",
    etag,
  };
  if (req.headers["if-none-match"] === etag) {
    res.writeHead(304, headers);
    res.end();
    return;
  }
  res.writeHead(200, headers);
  if (req.method === "HEAD") {
    res.end();
    return;
  }
  const stream = createReadStream(filePath);
  stream.on("error", () => res.destroy());
  stream.pipe(res);
}

/**
 * Serves cross-compiled static `aarch64-unknown-linux-musl` Kadena CLI binaries
 * (`pact`, `pactup`, `chainweb-node`) at `/_kadena-bin/<tool>` so the in-browser
 * `unkernel` Linux VM can install them lazily via host `fetchRoutes()`.
 */
function serveKadenaLinuxBins(): PluginOption {
  return {
    name: "kadena:linux-bins",
    configureServer(server) {
      server.middlewares.use(handleLinuxBinRequest);
    },
    configurePreviewServer(server) {
      server.middlewares.use(handleLinuxBinRequest);
    },
  };
}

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
  plugins: [barq(), serveKadenaLinuxBins(), resolveBarqArcCodeDeps()],
  server: {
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
      "esbuild-wasm",
      "unkernel",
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
      "@barqjs/arc-terminal",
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
      "@wterm/core",
      "@wterm/dom",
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

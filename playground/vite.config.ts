import { existsSync, readFileSync, readdirSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);

import { type PreviewOrigin, servePreviewOrigin } from "@barqjs/arc-playground/origin";
import barq from "@barqjs/vite";
import { defineConfig, type PluginOption } from "vite";

const REPO_ROOT = fileURLToPath(new URL("..", import.meta.url));

/** Each `@pactbox/*` package the dApp preview installs from this repository, by its built folder. */
const HOST_PACKAGE_DIRS = [
  "runtime/dist/wasm",
  "wallet/dist",
  "wallet-ecko/dist",
  "wallet-chainweaver/dist",
  "wallet-walletconnect/dist",
  "wallet-magic/dist",
  "wallet-dev/dist",
  "dev-wallet/dist",
  "wallet-ui/dist",
  "react/dist",
  "test/dist",
  "vitest/dist",
  "rstest/dist",
];

const HOST_PACKAGES = "virtual:pactbox/host-packages";
const HOST_PACKAGES_PATH = "host-packages/";
const STARTER_EXAMPLES = "virtual:pactbox/starter-examples";
const TYPE_LIBS = "virtual:pactbox/type-libs";

interface HostPackage {
  /** The package's folder under `host-packages/`. */
  dir: string;
  /** Its files by path from the package root, what a browser loads only. */
  files: string[];
}

function shipped(file: string): boolean {
  return !file.endsWith(".d.ts") && !file.endsWith(".map");
}

/** The built packages by name, each with the folder it is read from. */
function hostPackages(): Map<string, HostPackage & { root: string }> {
  const out = new Map<string, HostPackage & { root: string }>();
  for (const dir of HOST_PACKAGE_DIRS) {
    const root = path.join(REPO_ROOT, "packages", dir);
    let manifest: { name?: string };
    try {
      manifest = JSON.parse(readFileSync(path.join(root, "package.json"), "utf8")) as { name?: string };
    } catch {
      throw new Error(`packages/${dir} is not built: run \`just templates-check\` or the package's build first`);
    }
    if (manifest.name === undefined) throw new Error(`packages/${dir}/package.json has no name`);
    const files: string[] = [];
    for (const entry of readdirSync(root, { recursive: true, withFileTypes: true })) {
      if (!entry.isFile() || !shipped(entry.name)) continue;
      files.push(path.relative(root, path.join(entry.parentPath, entry.name)).split(path.sep).join("/"));
    }
    out.set(manifest.name, { dir: manifest.name.replace(/^@pactbox\//, ""), files: files.sort(), root });
  }
  return out;
}

const MIME: Record<string, string> = {
  ".js": "text/javascript; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".wasm": "application/wasm",
};

/**
 * The `@pactbox/*` packages the dApp preview installs from the
 * playground rather than the registry, as built in this repository: a module
 * listing each package's files, which the playground fetches from
 * `host-packages/` (served by the dev server, emitted by a build) when the
 * preview starts.
 */
function servedHostPackages(): PluginOption {
  const resolved = `\0${HOST_PACKAGES}`;
  let packages: ReturnType<typeof hostPackages> | undefined;
  const all = () => (packages ??= hostPackages());
  return {
    name: "pact-playground:host-packages",
    resolveId: (id) => (id === HOST_PACKAGES ? resolved : undefined),
    load(id) {
      if (id !== resolved) return undefined;
      const listed: Record<string, HostPackage> = {};
      for (const [name, one] of all()) {
        listed[name] = { dir: one.dir, files: one.files };
        this.addWatchFile(path.join(one.root, "package.json"));
      }
      return `export default ${JSON.stringify(listed)};`;
    },
    configureServer(server) {
      server.middlewares.use(`/${HOST_PACKAGES_PATH}`, (req, res, next) => {
        const rel = decodeURIComponent((req.url ?? "").split("?")[0] ?? "").replace(/^\/+/, "");
        const slash = rel.indexOf("/");
        const dir = rel.slice(0, slash);
        const file = rel.slice(slash + 1);
        const found = [...all().values()].find((one) => one.dir === dir);
        if (slash < 0 || found === undefined || !found.files.includes(file)) return next();
        res.setHeader("Content-Type", MIME[path.extname(file)] ?? "application/octet-stream");
        res.setHeader("Cache-Control", "no-cache");
        res.end(readFileSync(path.join(found.root, file)));
      });
    },
    generateBundle() {
      for (const one of all().values()) {
        for (const file of one.files) {
          this.emitFile({
            type: "asset",
            fileName: `${HOST_PACKAGES_PATH}${one.dir}/${file}`,
            source: readFileSync(path.join(one.root, file)),
          });
        }
      }
    },
  };
}

/**
 * Generates the playground's built-in full-stack dApp examples straight from
 * the Rust toolchain (`templates()` + `scaffoldWith()` + `Playground.codegen()`)
 * so the playground and `pact new` always run the exact same template files
 * with zero drift.
 */
function starterExamples(): PluginOption {
  const resolved = `\0${STARTER_EXAMPLES}`;
  let cached: string | undefined;
  return {
    name: "pact-playground:starter-examples",
    resolveId: (id) => (id === STARTER_EXAMPLES ? resolved : undefined),
    async load(id) {
      if (id !== resolved) return undefined;
      if (cached !== undefined) return cached;
      const toolchainPath = path.join(REPO_ROOT, "packages/toolchain/dist/node/index.js");
      const tc = (await import(toolchainPath)) as {
        templates(): readonly {
          id: string;
          title: string;
          description: string;
          defaultName: string;
        }[];
        scaffoldWith(
          name: string,
          options: {
            kind: "app";
            template: string;
            framework: "react";
            bundler: "vite";
            testRunner: "vitest";
          },
        ): readonly { path: string; contents: string }[];
        Playground: new () => {
          setFile(p: string, text: string): void;
          codegen(opts: { runtime: "wasm" }): {
            files: Record<string, string>;
            errors: readonly { message: string }[];
          };
        };
      };
      const items = tc.templates().map((tpl) => {
        const scaffolded = tc.scaffoldWith(tpl.defaultName, {
          kind: "app",
          template: tpl.id,
          framework: "react",
          bundler: "vite",
          testRunner: "vitest",
        });
        const files: Record<string, string> = {};
        const pg = new tc.Playground();
        for (const f of scaffolded) {
          files[f.path] = f.contents;
          pg.setFile(f.path, f.contents);
        }
        const generated = pg.codegen({ runtime: "wasm" });
        for (const [rel, contents] of Object.entries(generated.files)) {
          files[`src/pact/${rel}`] = contents;
        }
        return {
          id: tpl.id,
          title: tpl.title,
          description: tpl.description,
          entry: "src/dapp/AppView.tsx",
          files,
        };
      });
      cached = `export default ${JSON.stringify(items)};`;
      return cached;
    },
  };
}

/**
 * The dApp preview's own origin: beside the dev server, on a free port of
 * `localhost` while the playground is on `127.0.0.1`, so the two share
 * neither origin nor cookies. A build reads it from
 * `PLAYGROUND_PREVIEW_ORIGIN`, where `previewOriginFiles()` of
 * `@barqjs/arc-playground/origin` are deployed; without one, the preview says
 * it is unavailable.
 */
function previewOrigin(): PluginOption {
  let origin: PreviewOrigin | undefined;
  return {
    name: "pact-playground:preview-origin",
    async config(_config, env) {
      if (env.command === "serve") origin = await servePreviewOrigin({ host: "localhost" });
      const served = origin?.origin ?? process.env.PLAYGROUND_PREVIEW_ORIGIN ?? "";
      return { define: { "import.meta.env.VITE_PREVIEW_ORIGIN": JSON.stringify(served) } };
    },
    configureServer(server) {
      server.httpServer?.once("close", () => void origin?.close());
    },
  };
}

/**
 * Serves and emits `esbuild.wasm` at `<base>/esbuild.wasm` so single-origin
 * `srcdoc` previews (such as GitHub Pages) compile TypeScript/JSX without
 * depending on a third-party CDN.
 */
function selfHostedEsbuildWasm(): PluginOption {
  const wasmPath = require.resolve("esbuild-wasm/esbuild.wasm");
  return {
    name: "pact-playground:esbuild-wasm",
    configureServer(server) {
      server.middlewares.use("/esbuild.wasm", (_req, res) => {
        res.setHeader("Content-Type", "application/wasm");
        res.setHeader("Cache-Control", "public, max-age=31536000, immutable");
        res.end(readFileSync(wasmPath));
      });
    },
    generateBundle() {
      this.emitFile({
        type: "asset",
        fileName: "esbuild.wasm",
        source: readFileSync(wasmPath),
      });
    },
  };
}

/**
 * Collects `.d.ts` and `package.json` files for all workspace `@pactbox/*`
 * packages plus React/Vite types so Monaco's built-in TypeScript worker has
 * complete IntelliSense, hover docs, diagnostics, and Go to Definition across
 * every starter project.
 */
function typeLibs(): PluginOption {
  const resolved = `\0${TYPE_LIBS}`;
  let cached: string | undefined;
  const workspacePkg = (dir: string) => path.join(REPO_ROOT, "packages", dir);
  const installedPkg = (name: string) => path.join(path.dirname(fileURLToPath(import.meta.url)), "node_modules", name);

  const WORKSPACE_PKGS: readonly string[] = [
    ...HOST_PACKAGE_DIRS,
    "unplugin/dist",
  ];
  const INSTALLED_PKGS: readonly (readonly [string, readonly string[]])[] = [
    ["@types/react", [".", "ts5.0"]],
    ["@types/react-dom", ["."]],
    ["csstype", ["."]],
    ["vite", [".", "types", "dist/node"]],
  ];

  return {
    name: "pact-playground:type-libs",
    resolveId: (id) => (id === TYPE_LIBS ? resolved : undefined),
    load(id) {
      if (id !== resolved) return undefined;
      if (cached !== undefined) return cached;
      const libs: Record<string, string> = {};

      for (const dir of WORKSPACE_PKGS) {
        const root = workspacePkg(dir);
        const manifestPath = path.join(root, "package.json");
        if (!existsSync(manifestPath)) continue;
        const manifest = JSON.parse(readFileSync(manifestPath, "utf8")) as { name?: string };
        if (manifest.name === undefined) continue;
        libs[`node_modules/${manifest.name}/package.json`] = readFileSync(manifestPath, "utf8");
        for (const entry of readdirSync(root, { recursive: true, withFileTypes: true })) {
          if (!entry.isFile() || !entry.name.endsWith(".d.ts")) continue;
          const full = path.join(entry.parentPath, entry.name);
          const rel = path.relative(root, full).split(path.sep).join("/");
          libs[`node_modules/${manifest.name}/${rel}`] = readFileSync(full, "utf8");
        }
      }

      // Also expose `virtual:pactbox/network` & `virtual:pactbox/dev-wallet`
      // as a global ambient declaration so every file sees them without needing a manual
      // `/// <reference types="@pactbox/unplugin/client" />`.
      const clientDts = path.join(REPO_ROOT, "packages/unplugin/dist/client.d.ts");
      if (existsSync(clientDts)) {
        libs["node_modules/@pactbox/unplugin-client-globals.d.ts"] = readFileSync(clientDts, "utf8");
      }

      for (const [name, roots] of INSTALLED_PKGS) {
        const folder = installedPkg(name);
        const manifestPath = path.join(folder, "package.json");
        if (!existsSync(manifestPath)) continue;
        libs[`node_modules/${name}/package.json`] = readFileSync(manifestPath, "utf8");
        for (const sub of roots) {
          const base = path.join(folder, sub);
          if (!existsSync(base)) continue;
          for (const entry of readdirSync(base, { recursive: sub !== ".", withFileTypes: true })) {
            if (!entry.isFile() || !entry.name.endsWith(".d.ts")) continue;
            const full = path.join(entry.parentPath, entry.name);
            const rel = path.relative(folder, full).split(path.sep).join("/");
            libs[`node_modules/${name}/${rel}`] = readFileSync(full, "utf8");
          }
        }
      }

      cached = `export default ${JSON.stringify(libs)};`;
      return cached;
    },
  };
}

/**
 * `@pactbox/wallet-ui` is linked to its workspace source outside
 * `playground/`, where `@barqjs/*` are peer deps. Route its `@barqjs/*`
 * imports through the playground's `node_modules` so Vite resolves the
 * installed registry packages.
 */
function resolveWorkspaceBarq(): PluginOption {
  const importer = path.join(REPO_ROOT, "playground/src/main.tsx");
  const walletUiDir = path.join(REPO_ROOT, "packages/wallet-ui/");
  return {
    name: "pact-playground:resolve-workspace-barq",
    enforce: "pre",
    resolveId(source, from, opts) {
      if (!from || !from.startsWith(walletUiDir) || !source.startsWith("@barqjs/")) {
        return null;
      }
      return this.resolve(source, importer, { ...opts, skipSelf: true });
    },
  };
}

export default defineConfig({
  base: process.env.PLAYGROUND_BASE_PATH ?? "/",
  plugins: [
    resolveWorkspaceBarq(),
    barq({
      boot: { workbench: "pact-playground", label: "Loading PactBox playground" },
    }),
    previewOrigin(),
    selfHostedEsbuildWasm(),
    servedHostPackages(),
    starterExamples(),
    typeLibs(),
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
      "@pactbox/toolchain-wasm",
      "@pactbox/dev-wallet",
      "@pactbox/wasm",
      "@pactbox/evm-wasm",
      "@pactbox/zk-wasm",
      "@midnight-ntwrk/compact-runtime",
      "midnight-zkir-wasm",
      "esbuild-wasm",
      "@wterm/dom",
    ],
  },
  resolve: {
    // The toolkit's own linked packages, one copy each beside the page's.
    dedupe: ["@pactbox/dev-wallet", "@pactbox/wallet"],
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

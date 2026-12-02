// Builds `@pact-toolbox/wallet-ui` framework-agnostic Shadow DOM / Custom Elements
// bundle into `packages/wallet-ui/dist` so React, Next.js, Rsbuild, and Vanilla apps
// can import `@pact-toolbox/wallet-ui` or `@pact-toolbox/wallet-ui/elements` without
// needing a Barq compiler.

import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "../..");
const playgroundNodeModules = join(repoRoot, "playground", "node_modules");

const cargo = readFileSync(join(repoRoot, "Cargo.toml"), "utf8");
const version = /\[workspace\.package\][^[]*?version\s*=\s*"([^"]+)"/s.exec(cargo)[1];

const { build } = await import(pathToFileURL(join(playgroundNodeModules, "vite", "dist", "node", "index.js")).href);
const barqMod = await import(pathToFileURL(join(playgroundNodeModules, "@barqjs", "vite", "dist", "index.js")).href);
const barq = barqMod.default ?? barqMod.barq;

const dist = join(here, "dist");
rmSync(dist, { recursive: true, force: true });

const playgroundImporter = join(repoRoot, "playground", "src", "main.tsx");

function resolveFromPlayground() {
  return {
    name: "wallet-ui:resolve-from-playground",
    async resolveId(source, importer, opts) {
      if (!importer || source.startsWith(".") || source.startsWith("/") || source.startsWith("\0")) {
        return null;
      }
      if (source === "@pact-toolbox/dev-wallet" || source === "@pact-toolbox/wallet") {
        return null;
      }
      const direct = await this.resolve(source, importer, { ...opts, skipSelf: true });
      if (direct && !direct.id.endsWith(".d.ts")) return direct;
      return this.resolve(source, playgroundImporter, { ...opts, skipSelf: true });
    },
  };
}

async function barqSafe() {
  const raw = await barq();
  const flat = [];
  const walk = (item) => {
    if (Array.isArray(item)) {
      for (const child of item) walk(child);
    } else if (item && typeof item === "object") {
      flat.push(item);
    }
  };
  walk(raw);
  return flat.map((plugin) => {
    if (!plugin || plugin.name !== "barq-compiler" || !plugin.transform) return plugin;
    const orig = typeof plugin.transform === "function" ? plugin.transform : plugin.transform.handler;
    const wrapped = function (code, id, options) {
      if (id.includes("/barq/packages/core/dist/") || id.includes("/node_modules/@barqjs/core/dist/")) {
        return null;
      }
      return orig.call(this, code, id, options);
    };
    return {
      ...plugin,
      transform:
        typeof plugin.transform === "function"
          ? wrapped
          : { ...plugin.transform, handler: wrapped },
    };
  });
}

await build({
  configFile: false,
  root: join(repoRoot, "playground"),
  plugins: [...(await barqSafe()), resolveFromPlayground()],
  build: {
    outDir: dist,
    emptyOutDir: true,
    target: "es2022",
    minify: true,
    cssCodeSplit: false,
    lib: {
      entry: join(here, "src", "elements.ts"),
      formats: ["es"],
      fileName: () => "elements.js",
      cssFileName: "styles",
    },
    rollupOptions: {
      external: ["@pact-toolbox/dev-wallet", "@pact-toolbox/wallet"],
    },
  },
});

// Embed the compiled CSS inside elements.js so Shadow DOM mounts are 100%
// self-contained in React, Next.js, Rsbuild, and Vanilla apps with zero CSS setup.
const compiledCss = readFileSync(join(dist, "styles.css"), "utf8");
const elementsPath = join(dist, "elements.js");
const elementsJs = readFileSync(elementsPath, "utf8");
writeFileSync(
  elementsPath,
  `globalThis.__PACT_WALLET_UI_CSS__ = ${JSON.stringify(compiledCss)};\n${elementsJs}`,
);

const dts = readFileSync(join(here, "types", "elements.d.ts"), "utf8");
writeFileSync(join(dist, "elements.d.ts"), dts);

writeFileSync(
  join(dist, "package.json"),
  `${JSON.stringify(
    {
      name: "@pact-toolbox/wallet-ui",
      description:
        "Framework-agnostic Kadena wallet UI (connect dialog, account picker, signing approval, and dev wallet panel) in an isolated shadow root",
      version,
      type: "module",
      license: "BSD-3-Clause",
      exports: {
        ".": { types: "./elements.d.ts", default: "./elements.js" },
        "./elements": { types: "./elements.d.ts", default: "./elements.js" },
        "./styles.css": "./styles.css",
      },
      dependencies: {
        "@pact-toolbox/dev-wallet": `^${version}`,
        "@pact-toolbox/wallet": `^${version}`,
      },
    },
    null,
    2,
  )}\n`,
);

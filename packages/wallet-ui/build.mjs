// Builds `@pact-toolbox/wallet-ui` into `packages/wallet-ui/dist` for apps
// without a barq compiler: `index.js`, the connect dialog and wallet button,
// and `dev.js`, the development wallet panel and its dialogs. Each carries its
// own stylesheet, so a production app that never imports `./dev` holds none of
// the development wallet. What a first press does not need, the phone sheet
// and the pairing code, comes as chunks beside them loaded on demand.

import { execFileSync } from "node:child_process";
import { cpSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const arg = (name) => {
  const i = process.argv.indexOf(name);
  return i < 0 ? undefined : process.argv[i + 1];
};
const tsc = arg("--tsc") ?? "tsc";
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

for (const entry of ["index", "dev"]) {
  await build({
    configFile: false,
    root: join(repoRoot, "playground"),
    plugins: [...(await barqSafe()), resolveFromPlayground()],
    build: {
      outDir: dist,
      emptyOutDir: false,
      target: "es2022",
      minify: true,
      cssCodeSplit: false,
      lib: {
        entry: join(here, "src", `${entry}.ts`),
        formats: ["es"],
        fileName: () => `${entry}.js`,
        cssFileName: entry,
      },
      rollupOptions: {
        external: ["@pact-toolbox/dev-wallet", "@pact-toolbox/wallet"],
      },
    },
  });
  // The compiled stylesheet becomes the `__PACT_WALLET_UI_CSS__` constant
  // `shadow.tsx` reads, so each module styles its own shadow roots. Declared
  // once rather than substituted, since the identifier appears more than once
  // and each substitution would carry the whole stylesheet again.
  const js = join(dist, `${entry}.js`);
  const css = join(dist, `${entry}.css`);
  writeFileSync(js, `const __PACT_WALLET_UI_CSS__ = ${JSON.stringify(readFileSync(css, "utf8"))};\n${readFileSync(js, "utf8")}`);
  rmSync(css);
}

execFileSync(
  tsc,
  [
    "-p",
    join(here, "tsconfig.json"),
    "--noEmit",
    "false",
    "--declaration",
    "--emitDeclarationOnly",
    "--outDir",
    dist,
    "--rootDir",
    join(here, "src"),
  ],
  { stdio: "inherit" },
);
// The sources import each other as `.ts` and `.tsx`; the declarations sit beside `.js`.
for (const file of readdirSync(dist).filter((f) => f.endsWith(".d.ts"))) {
  const path = join(dist, file);
  writeFileSync(path, readFileSync(path, "utf8").replace(/(from "\.\/[^"]+)\.tsx?"/g, '$1.js"'));
}

cpSync(join(here, "README.md"), join(dist, "README.md"));
cpSync(join(repoRoot, "LICENSE"), join(dist, "LICENSE"));

writeFileSync(
  join(dist, "package.json"),
  `${JSON.stringify(
    {
      name: "@pact-toolbox/wallet-ui",
      description:
        "Kadena wallet UI in an isolated shadow root: the connect dialog, the wallet button and its account menu, and under ./dev the development wallet panel",
      version,
      type: "module",
      license: "BSD-3-Clause",
      repository: {
        type: "git",
        url: "git+https://github.com/salamaashoush/kadena-rs.git",
        directory: "packages/wallet-ui",
      },
      homepage: "https://salamaashoush.github.io/kadena-rs/",
      bugs: {
        url: "https://github.com/salamaashoush/kadena-rs/issues",
      },
      exports: {
        ".": { types: "./index.d.ts", default: "./index.js" },
        "./dev": { types: "./dev.d.ts", default: "./dev.js" },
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

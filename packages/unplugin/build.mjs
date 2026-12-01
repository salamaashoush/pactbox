// Builds `@pact-toolbox/unplugin` into `packages/unplugin/dist` at the workspace version.
//
//   node build.mjs --tsc <tsc>

import { execFileSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const arg = (name) => {
  const i = process.argv.indexOf(name);
  return i < 0 ? undefined : process.argv[i + 1];
};
const tsc = arg("--tsc") ?? "tsc";
const cargo = readFileSync(join(here, "../../Cargo.toml"), "utf8");
const version = /\[workspace\.package\][^[]*?version\s*=\s*"([^"]+)"/s.exec(cargo)[1];

const dist = join(here, "dist");
rmSync(dist, { recursive: true, force: true });
execFileSync(tsc, ["-p", join(here, "tsconfig.json")], { stdio: "inherit" });
rmSync(join(dist, "ambient.d.ts"), { force: true });

const binSrc = join(here, "bin/migrate.mjs");
let binField = {};
if (existsSync(binSrc)) {
  mkdirSync(join(dist, "bin"), { recursive: true });
  const binOut = join(dist, "bin/migrate.mjs");
  cpSync(binSrc, binOut);
  chmodSync(binOut, 0o755);
  binField = { bin: { "pact-toolbox-unplugin": "./bin/migrate.mjs" } };
}

writeFileSync(
  join(dist, "package.json"),
  `${JSON.stringify(
    {
      name: "@pact-toolbox/unplugin",
      description:
        "Bundler plugins for Pact projects: Vite, Rsbuild, Rspack, webpack, and Next.js adapters over `pact dev` with virtual modules and production key scanning",
      version,
      type: "module",
      sideEffects: false,
      license: "BSD-3-Clause",
      ...binField,
      exports: {
        ".": { types: "./index.d.ts", default: "./index.js" },
        "./vite": { types: "./vite.d.ts", default: "./vite.js" },
        "./rsbuild": { types: "./rsbuild.d.ts", default: "./rsbuild.js" },
        "./rspack": { types: "./rspack.d.ts", default: "./rspack.js" },
        "./webpack": { types: "./webpack.d.ts", default: "./webpack.js" },
        "./next": { types: "./next.d.ts", default: "./next.js" },
        "./next/dev-wallet": { types: "./next-dev-wallet.d.ts", default: "./next-dev-wallet.js" },
      },
      dependencies: {
        "@pact-toolbox/toolchain": version,
      },
    },
    null,
    2,
  )}\n`,
);

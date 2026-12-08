// Builds `@pactbox/unplugin` into `packages/unplugin/dist` at the workspace version.
//
//   node build.mjs --tsc <tsc>

import { execFileSync } from "node:child_process";
import { cpSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const arg = (name) => {
  const i = process.argv.indexOf(name);
  return i < 0 ? undefined : process.argv[i + 1];
};
const tsc = arg("--tsc") ?? "tsc";
const cargo = readFileSync(join(here, "../../Cargo.toml"), "utf8");
const versionMatch = /\[workspace\.package\][^[]*?version\s*=\s*"([^"]+)"/s.exec(cargo);
if (!versionMatch) {
  throw new Error("Could not find workspace version in Cargo.toml");
}
const version = versionMatch[1];

const dist = join(here, "dist");
rmSync(dist, { recursive: true, force: true });
execFileSync(tsc, ["-p", join(here, "tsconfig.json")], { stdio: "inherit" });
rmSync(join(dist, "ambient.d.ts"), { force: true });
cpSync(join(here, "src/client.d.ts"), join(dist, "client.d.ts"));
cpSync(join(here, "README.md"), join(dist, "README.md"));
cpSync(join(here, "../../LICENSE"), join(dist, "LICENSE"));

writeFileSync(
  join(dist, "package.json"),
  `${JSON.stringify(
    {
      name: "@pactbox/unplugin",
      description:
        "Bundler plugins for Pact projects: Vite, Rsbuild, Rspack, webpack, and Next.js adapters over `pact dev` with virtual modules and production key scanning",
      version,
      type: "module",
      sideEffects: false,
      license: "BSD-3-Clause",
      repository: {
        type: "git",
        url: "git+https://github.com/salamaashoush/pactbox.git",
        directory: "packages/unplugin",
      },
      homepage: "https://salamaashoush.github.io/pactbox/",
      bugs: {
        url: "https://github.com/salamaashoush/pactbox/issues",
      },
      exports: {
        ".": { types: "./index.d.ts", default: "./index.js" },
        "./client": { types: "./client.d.ts" },
        "./virtual": { types: "./render.d.ts", default: "./render.js" },
        "./vite": { types: "./vite.d.ts", default: "./vite.js" },
        "./rsbuild": { types: "./rsbuild.d.ts", default: "./rsbuild.js" },
        "./rspack": { types: "./rspack.d.ts", default: "./rspack.js" },
        "./webpack": { types: "./webpack.d.ts", default: "./webpack.js" },
        "./next": { types: "./next.d.ts", default: "./next.js" },
        "./next/dev-wallet": { types: "./next-dev-wallet.d.ts", default: "./next-dev-wallet.js" },
        "./package.json": "./package.json",
      },
      dependencies: {
        "@pactbox/toolchain": `^${version}`,
      },
    },
    null,
    2,
  )}\n`,
);

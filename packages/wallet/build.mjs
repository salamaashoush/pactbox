// Builds `@pact-toolbox/wallet` into `packages/wallet/dist` at the workspace version.
//
//   node build.mjs --tsc <tsc>

import { execFileSync } from "node:child_process";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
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

writeFileSync(
  join(dist, "package.json"),
  `${JSON.stringify(
    {
      name: "@pact-toolbox/wallet",
      description: "Wallet-agnostic Kadena signing interface, registry, keypair signer, and Rust signature verification",
      version,
      type: "module",
      sideEffects: false,
      license: "BSD-3-Clause",
      exports: {
        ".": { types: "./index.d.ts", default: "./index.js" },
        "./package.json": "./package.json",
      },
      peerDependencies: {
        "@pact-toolbox/wasm": `^${version}`,
        "@pact-toolbox/node": `^${version}`,
      },
      peerDependenciesMeta: {
        "@pact-toolbox/wasm": { optional: true },
        "@pact-toolbox/node": { optional: true },
      },
    },
    null,
    2,
  )}\n`,
);

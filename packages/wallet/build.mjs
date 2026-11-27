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
const version = /\[workspace\.package\][^[]*?version\s*=\s*"([^"]+)"/s.exec(cargo)[1];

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
      exports: { ".": { types: "./index.d.ts", default: "./index.js" } },
      peerDependencies: {
        "@pact-toolbox/wasm": `^${version}`,
      },
      peerDependenciesMeta: {
        "@pact-toolbox/wasm": { optional: true },
      },
    },
    null,
    2,
  )}\n`,
);

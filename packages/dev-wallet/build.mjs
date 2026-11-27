// Builds `@pact-toolbox/dev-wallet` into `packages/dev-wallet/dist` at the workspace version.
//
//   node build.mjs --tsc <tsc>

import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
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
cpSync(join(here, "src/native.d.ts"), join(dist, "native.d.ts"));

mkdirSync(join(dist, "wasm"), { recursive: true });
for (const file of ["kda_pact_dev_wallet_wasm.js", "kda_pact_dev_wallet_wasm_bg.wasm"]) {
  cpSync(join(here, "src/wasm", file), join(dist, "wasm", file));
}

writeFileSync(
  join(dist, "package.json"),
  `${JSON.stringify(
    {
      name: "@pact-toolbox/dev-wallet",
      description:
        "Standalone Kadena development wallet: Rust keystore records in IndexedDB, worker-isolated Argon2id unlock, and Rust-enforced network gate (no compiler)",
      version,
      type: "module",
      sideEffects: false,
      license: "BSD-3-Clause",
      exports: {
        ".": { types: "./index.d.ts", default: "./index.js" },
        "./worker": { types: "./worker.d.ts", default: "./worker.js" },
      },
      imports: {
        "#native": {
          node: "./load-wasm-file.js",
          default: "./load-wasm.js",
        },
      },
    },
    null,
    2,
  )}\n`,
);

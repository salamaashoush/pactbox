// Builds `@pact-toolbox/rstest` into `packages/rstest/dist` at the workspace version.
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
rmSync(join(dist, "ambient.d.ts"), { force: true });

writeFileSync(
  join(dist, "package.json"),
  `${JSON.stringify(
    {
      name: "@pact-toolbox/rstest",
      description: "Rstest preset, fixtures and matchers for Kadena Pact contracts and apps",
      version,
      type: "module",
      sideEffects: false,
      license: "BSD-3-Clause",
      exports: {
        ".": { types: "./index.d.ts", default: "./index.js" },
        "./global-setup": { types: "./global-setup.d.ts", default: "./global-setup.js" },
        "./setup": { types: "./setup.d.ts", default: "./setup.js" },
      },
      dependencies: {
        "@pact-toolbox/test": `^${version}`,
      },
      peerDependencies: {
        "@pact-toolbox/toolchain": `^${version}`,
        "@rstest/core": ">=0.12.0 || >=1.0.0-beta.1",
      },
    },
    null,
    2,
  )}\n`,
);

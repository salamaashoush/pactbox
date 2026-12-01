// Builds `@pact-toolbox/vitest` into `packages/vitest/dist` at the workspace version.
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
// Remove build-only ambient shims from published dist.
rmSync(join(dist, "ambient.d.ts"), { force: true });

writeFileSync(
  join(dist, "package.json"),
  `${JSON.stringify(
    {
      name: "@pact-toolbox/vitest",
      description: "Vitest plugin, fixtures and matchers for Kadena Pact contracts and apps",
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
        vitest: ">=3.1.0",
      },
    },
    null,
    2,
  )}\n`,
);

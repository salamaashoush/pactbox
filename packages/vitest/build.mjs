// Builds `@pact-toolbox/vitest` into `packages/vitest/dist` at the workspace version.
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
// Remove build-only ambient shims from published dist.
rmSync(join(dist, "ambient.d.ts"), { force: true });
cpSync(join(here, "src/client.d.ts"), join(dist, "client.d.ts"));
cpSync(join(here, "README.md"), join(dist, "README.md"));
cpSync(join(here, "../../LICENSE"), join(dist, "LICENSE"));

writeFileSync(
  join(dist, "package.json"),
  `${JSON.stringify(
    {
      name: "@pact-toolbox/vitest",
      description: "Vitest plugin, fixtures and matchers for Kadena Pact contracts and apps",
      version,
      type: "module",
      sideEffects: ["./setup.js"],
      license: "BSD-3-Clause",
      repository: {
        type: "git",
        url: "git+https://github.com/salamaashoush/kadena-rs.git",
        directory: "packages/vitest",
      },
      homepage: "https://salamaashoush.github.io/kadena-rs/",
      bugs: {
        url: "https://github.com/salamaashoush/kadena-rs/issues",
      },
      exports: {
        ".": { types: "./index.d.ts", default: "./index.js" },
        "./plugin": { types: "./plugin.d.ts", default: "./plugin.js" },
        "./client": { types: "./client.d.ts" },
        "./global-setup": { types: "./global-setup.d.ts", default: "./global-setup.js" },
        "./setup": { types: "./setup.d.ts", default: "./setup.js" },
        "./package.json": "./package.json",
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

// Builds `@pact-toolbox/test` into `packages/test/dist` at the workspace version.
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
const version = /\[workspace\.package\][^[]*?version\s*=\s*"([^"]+)"/s.exec(cargo)[1];

const dist = join(here, "dist");
rmSync(dist, { recursive: true, force: true });
execFileSync(tsc, ["-p", join(here, "tsconfig.json")], { stdio: "inherit" });
cpSync(join(here, "README.md"), join(dist, "README.md"));
cpSync(join(here, "../../LICENSE"), join(dist, "LICENSE"));

writeFileSync(
  join(dist, "package.json"),
  `${JSON.stringify(
    {
      name: "@pact-toolbox/test",
      description: "Runner-agnostic test core for Kadena Pact contracts and apps: worker leases, snapshots, fixtures, time travel and matchers",
      version,
      type: "module",
      sideEffects: false,
      license: "BSD-3-Clause",
      repository: {
        type: "git",
        url: "git+https://github.com/salamaashoush/kadena-rs.git",
        directory: "packages/test",
      },
      homepage: "https://salamaashoush.github.io/kadena-rs/",
      bugs: {
        url: "https://github.com/salamaashoush/kadena-rs/issues",
      },
      exports: {
        ".": { types: "./index.d.ts", default: "./index.js" },
      },
      peerDependencies: {
        "@pact-toolbox/node": `^${version}`,
        "@pact-toolbox/wasm": `^${version}`,
      },
      peerDependenciesMeta: {
        "@pact-toolbox/node": { optional: true },
        "@pact-toolbox/wasm": { optional: true },
      },
    },
    null,
    2,
  )}\n`,
);

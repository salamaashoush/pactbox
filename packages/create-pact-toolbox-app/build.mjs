// Builds `create-pact-toolbox-app` into `packages/create-pact-toolbox-app/dist`.
//
//   node build.mjs

import { chmodSync, cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const cargo = readFileSync(join(here, "../../Cargo.toml"), "utf8");
const versionMatch = /\[workspace\.package\][^[]*?version\s*=\s*"([^"]+)"/s.exec(cargo);
if (!versionMatch) {
  throw new Error("Could not find workspace version in Cargo.toml");
}
const version = versionMatch[1];

const dist = join(here, "dist");
rmSync(dist, { recursive: true, force: true });
mkdirSync(join(dist, "bin"), { recursive: true });

const binOut = join(dist, "bin/create-pact-toolbox-app.mjs");
cpSync(join(here, "bin/create-pact-toolbox-app.mjs"), binOut);
chmodSync(binOut, 0o755);
cpSync(join(here, "README.md"), join(dist, "README.md"));
cpSync(join(here, "../../LICENSE"), join(dist, "LICENSE"));

writeFileSync(
  join(dist, "package.json"),
  `${JSON.stringify(
    {
      name: "create-pact-toolbox-app",
      description: "Create a new Pact smart contract and dApp project (delegates to `pact new`)",
      version,
      type: "module",
      license: "BSD-3-Clause",
      repository: {
        type: "git",
        url: "git+https://github.com/salamaashoush/kadena-rs.git",
        directory: "packages/create-pact-toolbox-app",
      },
      homepage: "https://salamaashoush.github.io/kadena-rs/",
      bugs: {
        url: "https://github.com/salamaashoush/kadena-rs/issues",
      },
      bin: {
        "create-pact-toolbox-app": "./bin/create-pact-toolbox-app.mjs",
      },
      dependencies: {
        "@pact-toolbox/toolchain": `^${version}`,
      },
    },
    null,
    2,
  )}\n`,
);

// Builds `@pactbox/wallet-magic` into `packages/wallet-magic/dist` at the workspace version.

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
      name: "@pactbox/wallet-magic",
      description: "Magic Kadena adapter for @pactbox/wallet",
      version,
      type: "module",
      sideEffects: false,
      license: "BSD-3-Clause",
      repository: {
        type: "git",
        url: "git+https://github.com/salamaashoush/pactbox.git",
        directory: "packages/wallet-magic",
      },
      homepage: "https://salamaashoush.github.io/pactbox/",
      bugs: {
        url: "https://github.com/salamaashoush/pactbox/issues",
      },
      exports: { ".": { types: "./index.d.ts", default: "./index.js" } },
      dependencies: {
        "@pactbox/wallet": `^${version}`,
      },
      peerDependencies: {
        "magic-sdk": "^33.14.0",
        "@magic-ext/kadena": "^5.8.0",
      },
    },
    null,
    2,
  )}\n`,
);

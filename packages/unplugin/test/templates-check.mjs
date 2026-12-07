// Scaffolds every shell/bundler combination and all 7 full-stack starters with
// `pact new`, installs them against the workspace's built packages, typechecks
// with `tsc --noEmit`, runs `pact test` (both `.repl` and Vitest/Rstest JS
// tests), builds for production against testnet with each template's own
// bundler (plus Rspack and webpack for vanilla), and scans the output for
// development secrets. Needs network access for npm and every package built
// (`just templates-check` does both).
//
//   node templates-check.mjs [TEMPLATE]...

import { execFileSync } from "node:child_process";
import { appendFileSync, mkdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = realpathSync(resolve(here, "../../.."));
mkdirSync(join(root, "target"), { recursive: true });
const work = join(realpathSync(join(root, "target")), "templates-check");
const pact = join(root, "packages/toolchain/dist/node/bin/pact.mjs");

const TEMPLATES = {
  "react-vite": { flags: ["--template", "todo", "--framework", "react", "--bundler", "vite", "--test", "vitest"], out: ["dist"] },
  "vanilla-vite": { flags: ["--template", "todo", "--framework", "vanilla", "--bundler", "vite", "--test", "vitest"], out: ["dist"] },
  "react-rsbuild": { flags: ["--template", "todo", "--framework", "react", "--bundler", "rsbuild", "--test", "rstest"], out: ["dist"] },
  next: { flags: ["--template", "todo", "--framework", "next", "--test", "vitest"], out: [".next"] },
  token: { flags: ["--template", "token", "--framework", "react", "--bundler", "vite", "--test", "vitest"], out: ["dist"] },
  nft: { flags: ["--template", "nft", "--framework", "react", "--bundler", "vite", "--test", "vitest"], out: ["dist"] },
  escrow: { flags: ["--template", "escrow", "--framework", "react", "--bundler", "vite", "--test", "vitest"], out: ["dist"] },
  crowdfund: { flags: ["--template", "crowdfund", "--framework", "react", "--bundler", "vite", "--test", "vitest"], out: ["dist"] },
  multisig: { flags: ["--template", "multisig", "--framework", "react", "--bundler", "vite", "--test", "vitest"], out: ["dist"] },
  amm: { flags: ["--template", "amm", "--framework", "react", "--bundler", "vite", "--test", "vitest"], out: ["dist"] },
};

const PACKAGES = [
  "runtime/dist/wasm",
  "runtime/dist/node",
  "toolchain/dist/node",
  "unplugin/dist",
  "wallet/dist",
  "wallet-ecko/dist",
  "wallet-chainweaver/dist",
  "wallet-dev/dist",
  "wallet-ui/dist",
  "dev-wallet/dist",
  "react/dist",
  "test/dist",
  "vitest/dist",
  "rstest/dist",
];

// The versions the Rspack and webpack builds of the vanilla project use.
const BUNDLERS = { "@rspack/core": "^2.3.6", webpack: "^5.113.0", "esbuild-loader": "^4.5.0" };

const chosen = process.argv.slice(2);
for (const name of chosen) {
  if (!(name in TEMPLATES)) throw new Error(`unknown template ${name}: ${Object.keys(TEMPLATES).join(", ")}`);
}
const templates = chosen.length > 0 ? chosen : Object.keys(TEMPLATES);

const run = (cmd, args, cwd, env = {}) =>
  execFileSync(cmd, args, { cwd, stdio: "inherit", env: { ...process.env, NEXT_TELEMETRY_DISABLED: "1", ...env } });

rmSync(work, { recursive: true, force: true });
const packs = join(work, "packs");
mkdirSync(packs, { recursive: true });

const tarballs = {};
for (const pkg of PACKAGES) {
  const [packed] = JSON.parse(
    execFileSync("npm", ["pack", join(root, "packages", pkg), "--json", "--pack-destination", packs], {
      encoding: "utf8",
    }),
  );
  tarballs[packed.name] = `file:${join(packs, packed.filename)}`;
}

function link(dir, extraDev = {}) {
  const file = join(dir, "package.json");
  const manifest = JSON.parse(readFileSync(file, "utf8"));
  for (const field of ["dependencies", "devDependencies"]) {
    for (const name of Object.keys(manifest[field] ?? {})) {
      if (name.startsWith("@pact-toolbox/")) {
        if (!(name in tarballs)) throw new Error(`${name} is not built into a package here`);
        manifest[field][name] = tarballs[name];
      }
    }
  }
  manifest.devDependencies = { ...manifest.devDependencies, ...extraDev };
  manifest.overrides = { ...tarballs };
  writeFileSync(file, `${JSON.stringify(manifest, null, 2)}\n`);
}

const TESTNET = `
[networks.testnet]
url = "https://api.testnet.chainweb-community.org"
network-id = "testnet06"
namespace = { principal = "admin" }
gas-payer = { account = "k:0000000000000000000000000000000000000000000000000000000000000000", signer = "deployer" }

[networks.testnet.signers]
deployer = { env = "DEPLOYER_SECRET_KEY", public = "0000000000000000000000000000000000000000000000000000000000000000" }
`;

const BUNDLE = `import { rspack } from "@rspack/core";
import webpack from "webpack";
import { pactToolbox as rspackPlugin } from "@pact-toolbox/unplugin/rspack";
import { pactToolbox as webpackPlugin } from "@pact-toolbox/unplugin/webpack";

const config = (out, plugin, rule) => ({
  mode: "production",
  context: process.cwd(),
  entry: "./src/main.ts",
  output: { path: new URL(out, import.meta.url).pathname, clean: true },
  resolve: { extensions: [".ts", ".js"], extensionAlias: { ".js": [".ts", ".js"] } },
  module: { rules: [{ test: /\\.ts$/, exclude: /node_modules/, ...rule }] },
  plugins: [plugin()],
});

const build = (compiler, options) =>
  new Promise((done, fail) =>
    compiler(options, (error, stats) => {
      if (error) return fail(error);
      if (stats.hasErrors()) return fail(new Error(stats.toString({ all: false, errors: true })));
      done();
    }),
  );

await build(
  rspack,
  config("dist-rspack", rspackPlugin, {
    loader: "builtin:swc-loader",
    options: { jsc: { parser: { syntax: "typescript" }, target: "es2022" } },
    type: "javascript/auto",
  }),
);
await build(
  webpack,
  config("dist-webpack", webpackPlugin, {
    loader: "esbuild-loader",
    options: { target: "es2022" },
  }),
);
`;

const failures = [];
for (const template of templates) {
  const { flags, out } = TEMPLATES[template];
  const name = template.replaceAll("-", "");
  const dir = join(work, name);
  console.log(`\n== ${template}`);
  try {
    run("node", [pact, "new", name, ...flags, "--no-install", "--no-git", "-y"], work);
    appendFileSync(join(dir, "pact.toml"), TESTNET);
    const vanilla = template === "vanilla-vite";
    link(dir, vanilla ? BUNDLERS : {});
    run("npm", ["install", "--no-audit", "--no-fund", "--loglevel=error"], dir);
    run("npx", ["tsc", "--noEmit"], dir);
    run("node", [pact, "test"], dir);
    run("npm", ["run", "build"], dir, { PACT_NETWORK: "testnet" });
    const outputs = [...out];
    if (vanilla) {
      writeFileSync(join(dir, "bundle.mjs"), BUNDLE);
      run("node", ["bundle.mjs"], dir, { PACT_NETWORK: "testnet" });
      outputs.push("dist-rspack", "dist-webpack");
    }
    run("node", [join(here, "secrets-check.mjs"), "--project", dir, ...outputs.map((o) => join(dir, o))], dir);
  } catch (e) {
    failures.push(`${template}: ${e instanceof Error ? e.message.split("\n")[0] : String(e)}`);
  }
}
if (failures.length > 0) {
  console.error(`\ntemplates failing:\n  ${failures.join("\n  ")}`);
  process.exit(1);
}
console.log(`\nall ${templates.length} templates typechecked, tested, built, and scanned clean`);

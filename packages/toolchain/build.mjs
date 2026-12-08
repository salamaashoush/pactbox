// Assembles the toolchain pair from one TypeScript source: `tsc` compiles
// `src` once, then each package gets the compiled glue, its own loader
// behind `#native`, its native module and its manifest, all at the
// workspace's version.
//
//   node build.mjs --tsc <tsc> [--addon <compiled addon> | --addons-dir <dir>]

import { execFileSync } from "node:child_process";
import { chmodSync, cpSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { assemblePlatformPackages } from "../platforms.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const argument = (name) => {
  const i = process.argv.indexOf(name);
  return i < 0 ? undefined : process.argv[i + 1];
};
const tsc = argument("--tsc") ?? "tsc";
const addon = argument("--addon");
const addonsDir = argument("--addons-dir");

const cargo = readFileSync(join(here, "../../Cargo.toml"), "utf8");
const versionMatch = /\[workspace\.package\][^[]*?version\s*=\s*"([^"]+)"/s.exec(cargo);
if (!versionMatch) {
  throw new Error("Could not find workspace version in Cargo.toml");
}
const version = versionMatch[1];

const dist = join(here, "dist");
rmSync(dist, { recursive: true, force: true });
execFileSync(tsc, ["-p", join(here, "tsconfig.json")], { stdio: "inherit" });
const js = join(dist, "js");
cpSync(join(here, "src/native.d.ts"), join(js, "native.d.ts"));

const loaders = ["load-wasm", "load-wasm-file", "load-node"];
const common = {
  version,
  type: "module",
  license: "BSD-3-Clause",
  repository: {
    type: "git",
    url: "git+https://github.com/salamaashoush/pactbox.git",
    directory: "packages/toolchain",
  },
  homepage: "https://salamaashoush.github.io/pactbox/",
  bugs: {
    url: "https://github.com/salamaashoush/pactbox/issues",
  },
  exports: {
    ".": { types: "./index.d.ts", default: "./index.js" },
    "./package.json": "./package.json",
  },
};

function assemble(dir, pkgName, description, imports, keep, extra, extraPkg = {}) {
  const out = join(dist, dir);
  mkdirSync(out, { recursive: true });
  for (const file of readdirSync(js)) {
    const base = file.replace(/\.(d\.ts|js)$/, "");
    if (loaders.includes(base) && !keep.includes(base)) continue;
    cpSync(join(js, file), join(out, file), { recursive: true });
  }
  extra(out);
  cpSync(join(here, "README.md"), join(out, "README.md"));
  cpSync(join(here, "../../LICENSE"), join(out, "LICENSE"));
  writeFileSync(
    join(out, "package.json"),
    `${JSON.stringify({ name: pkgName, description, ...common, ...extraPkg, imports: { "#native": imports } }, null, 2)}\n`,
  );
}

assemble(
  "wasm",
  "@pactbox/toolchain-wasm",
  "The Pact compiler, type checker, REPL, LSP, formatter, codegen and in-process network over wasm",
  { node: "./load-wasm-file.js", default: "./load-wasm.js" },
  ["load-wasm", "load-wasm-file"],
  (out) => {
    mkdirSync(join(out, "wasm"), { recursive: true });
    for (const file of ["pactbox_toolchain_wasm.js", "pactbox_toolchain_wasm_bg.wasm"]) {
      cpSync(join(here, "src/wasm", file), join(out, "wasm", file));
    }
  },
  { sideEffects: ["./load-wasm.js", "./load-wasm-file.js"] },
);

if (addonsDir !== undefined) {
  const optionalDependencies = assemblePlatformPackages({
    distDir: dist,
    pkgPrefix: "@pactbox/toolchain",
    artifactPrefix: "pactbox-toolchain",
    binaryName: "toolchain.node",
    description: "Native toolchain addon for @pactbox/toolchain",
    version,
    addonsDir,
    licensePath: join(here, "../../LICENSE"),
    repository: common.repository,
    homepage: common.homepage,
    bugs: common.bugs,
  });
  assemble(
    "node",
    "@pactbox/toolchain",
    "The Pact compiler, type checker, REPL, LSP, formatter, codegen, CLI and in-process network as a native addon",
    "./load-node.js",
    ["load-node"],
    (out) => {
      mkdirSync(join(out, "bin"), { recursive: true });
      const binOut = join(out, "bin/pact.mjs");
      cpSync(join(here, "bin/pact.mjs"), binOut);
      chmodSync(binOut, 0o755);
    },
    { sideEffects: ["./load-node.js"], bin: { pact: "./bin/pact.mjs" }, optionalDependencies },
  );
} else if (addon !== undefined) {
  assemble(
    "node",
    "@pactbox/toolchain",
    "The Pact compiler, type checker, REPL, LSP, formatter, codegen, CLI and in-process network as a native addon",
    "./load-node.js",
    ["load-node"],
    (out) => {
      cpSync(addon, join(out, "toolchain.node"));
      mkdirSync(join(out, "bin"), { recursive: true });
      const binOut = join(out, "bin/pact.mjs");
      cpSync(join(here, "bin/pact.mjs"), binOut);
      chmodSync(binOut, 0o755);
    },
    { sideEffects: ["./load-node.js"], bin: { pact: "./bin/pact.mjs" } },
  );
}

rmSync(js, { recursive: true, force: true });

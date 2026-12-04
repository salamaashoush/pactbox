// Fails when any built output holds a development secret key, as hex text
// or raw bytes: the development genesis keys always, and the derived keys
// of each project named with `--project`. Needs the built toolchain and
// unplugin (`just toolchain`, `node packages/unplugin/build.mjs`).
//
//   node secrets-check.mjs [--project DIR]... PATH...

import { readdirSync, statSync } from "node:fs";
import { join } from "node:path";

import { Playground, projectInfo } from "../../toolchain/dist/node/index.js";
import { scanDirectoryForDevSecrets } from "../dist/scan.js";

const projects = [];
const paths = [];
const args = process.argv.slice(2);
for (let i = 0; i < args.length; i++) {
  if (args[i] === "--project") projects.push(args[++i]);
  else paths.push(args[i]);
}
if (paths.length === 0) {
  console.error("usage: secrets-check.mjs [--project DIR]... PATH...");
  process.exit(2);
}

const playground = new Playground();
const secrets = new Set(playground.devAccounts().accounts.map((a) => a.secret));
playground.free();
for (const dir of projects) {
  for (const s of projectInfo(dir).devSecrets) secrets.add(s);
}

const count = (path) =>
  statSync(path).isFile()
    ? 1
    : readdirSync(path, { recursive: true }).filter((f) => statSync(join(path, f)).isFile()).length;

let failed = false;
for (const path of paths) {
  try {
    scanDirectoryForDevSecrets(path, [...secrets]);
    console.log(`clean: ${path} (${count(path)} files, ${secrets.size} secrets)`);
  } catch (e) {
    failed = true;
    console.error(`LEAK: ${path}: ${e instanceof Error ? e.message : String(e)}`);
  }
}
process.exit(failed ? 1 : 0);

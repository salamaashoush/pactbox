#!/usr/bin/env node
import { resolve } from "node:path";

import { migrateProject } from "../migrate.js";

const args = process.argv.slice(2);
const command = args[0] === "migrate" ? args.slice(1) : args;
const dryRun = command.includes("--dry-run");
const target = command.find((a) => !a.startsWith("-")) ?? ".";
const root = resolve(target);

const results = migrateProject({ root, dryRun });
if (results.length === 0) {
  console.log("[pact-migrate] No files needed changes.");
} else {
  for (const res of results) {
    const prefix = dryRun ? "[dry-run] " : "";
    console.log(`${prefix}${res.file}`);
    for (const note of res.notes) {
      console.log(`  - ${note}`);
    }
  }
}

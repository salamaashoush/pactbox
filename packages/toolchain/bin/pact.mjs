#!/usr/bin/env node
import { runCli } from "../index.js";

try {
  const code = runCli(["pact", ...process.argv.slice(2)]);
  process.exitCode = code;
} catch (error) {
  const message = error instanceof Error ? error.message : String(error);
  console.error(`pact: ${message}`);
  process.exitCode = 1;
}

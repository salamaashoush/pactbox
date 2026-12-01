#!/usr/bin/env node
import { runCli } from "../index.js";

const code = runCli(["pact", ...process.argv.slice(2)]);
process.exitCode = code;

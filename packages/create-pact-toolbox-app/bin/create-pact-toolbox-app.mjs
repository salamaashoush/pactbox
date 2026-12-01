#!/usr/bin/env node
import { runCli } from "@pact-toolbox/toolchain";

const userArgs = process.argv.slice(2);
const hasKind = userArgs.includes("--app") || userArgs.includes("--contracts");
const cliArgs = ["pact", "new", ...(hasKind ? [] : ["--app"]), ...userArgs];

process.exitCode = runCli(cliArgs);

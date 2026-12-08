#!/usr/bin/env node
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { runCli } from "@pactbox/toolchain";

const here = dirname(fileURLToPath(import.meta.url));
const pkg = JSON.parse(readFileSync(join(here, "../package.json"), "utf8"));
const userArgs = process.argv.slice(2);

const USAGE = `Usage: create-pactbox-app <name> [options]

Create a new Pact smart contract and dApp project (delegates to \`pact new\`).

Options:
  --app                       Scaffold a dApp + contracts project (default)
  --contracts                 Scaffold a contracts-only project
  -t, --template <template>   Starter: todo, token, nft, escrow, crowdfund, multisig, or amm
  --framework <framework>     App framework: react, vanilla, or next
  --bundler <bundler>         App bundler: vite or rsbuild
  --test <runner>             JS test runner: vitest, rstest, or none
  --pm <pm>                   Package manager: npm, pnpm, yarn, or bun
  --no-install                Skip running <pm> install
  --no-git                    Skip running git init
  --force                     Add missing files without overwriting existing ones
  -y, --yes                   Accept defaults for unanswered prompts
  -V, --version               Print version and exit
  -h, --help                  Print this help message and exit
`;

if (userArgs.includes("-V") || userArgs.includes("--version")) {
  console.log(`create-pactbox-app ${pkg.version}`);
  process.exit(0);
}

if (userArgs.includes("-h") || userArgs.includes("--help")) {
  console.log(USAGE);
  process.exit(0);
}

const ddIndex = userArgs.indexOf("--");
const flagPart = ddIndex >= 0 ? userArgs.slice(0, ddIndex) : userArgs;
const positional = [
  ...(ddIndex >= 0 ? userArgs.slice(ddIndex + 1) : []),
];
const VALUE_FLAGS = new Set(["-t", "--template", "--framework", "--bundler", "--test", "--pm"]);
for (let i = 0; i < flagPart.length; i++) {
  const arg = flagPart[i];
  if (VALUE_FLAGS.has(arg)) {
    i++;
    continue;
  }
  if (!arg.startsWith("-")) {
    positional.push(arg);
  }
}

const isInteractive =
  Boolean(process.stdin.isTTY) &&
  Boolean(process.stdout.isTTY) &&
  !process.env.CI &&
  !flagPart.includes("-y") &&
  !flagPart.includes("--yes");

if (positional.length === 0 && !isInteractive) {
  console.error("create-pactbox-app: missing project name\n");
  console.error(USAGE);
  process.exit(2);
}

const hasKind = flagPart.includes("--app") || flagPart.includes("--contracts");
const cliArgs = ["pact", "new", ...(hasKind ? [] : ["--app"]), ...userArgs];

try {
  process.exitCode = runCli(cliArgs);
} catch (error) {
  const message = error instanceof Error ? error.message : String(error);
  console.error(`create-pactbox-app: ${message}`);
  process.exitCode = 1;
}

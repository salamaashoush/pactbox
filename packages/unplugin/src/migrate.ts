import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { extname, join } from "node:path";

export interface MigrateFileResult {
  readonly file: string;
  readonly changed: boolean;
  readonly notes: readonly string[];
  readonly output: string;
}

export interface MigrateProjectOptions {
  readonly root: string;
  readonly dryRun?: boolean;
  /** Optional list of contract file basenames listed in `pact.toml` (e.g. `["todos.pact"]`). */
  readonly knownContracts?: readonly string[];
}

const REMOVED_SUBPATHS: Readonly<Record<string, string>> = {
  rollup: "use generated TypeScript from `pact codegen` with `@pact-toolbox/wasm`",
  esbuild: "use generated TypeScript from `pact codegen` with `@pact-toolbox/wasm`",
  farm: "use `@pact-toolbox/unplugin/vite` or `@pact-toolbox/unplugin/rsbuild`",
  astro: "use `@pact-toolbox/unplugin/vite` inside `astro.config.mjs`'s `vite.plugins`",
  nuxt: "use `@pact-toolbox/unplugin/vite` inside `nuxt.config.ts`'s `vite.plugins`",
  jest: "migrate tests to `@pact-toolbox/vitest` or `@pact-toolbox/rstest`",
  loader: "replaced by generated TypeScript files from `pact codegen`",
  transform: "replaced by generated TypeScript files from `pact codegen`",
};

const SOURCE_EXTENSIONS = new Set([".ts", ".tsx", ".mts", ".js", ".jsx", ".mjs", ".cjs"]);

/**
 * Rewrites a single TypeScript/JavaScript source file from legacy
 * `pact-toolbox` v0.x idioms to the new `@pact-toolbox/*` APIs:
 *
 * - Next.js curried `withPactToolbox()(nextConfig)` -> `withPactToolbox(nextConfig)`
 * - Next.js `withPactToolbox(opts)(nextConfig)` -> `withPactToolbox(nextConfig, opts)`
 * - Removed `@pact-toolbox/unplugin/*` subpaths flagged with migration comments
 * - Test files using `createPactTestEnv`:
 *   - switches `vitest` test/expect imports to `@pact-toolbox/vitest`
 *   - removes `createPactTestEnv`, `env.start()`, `env.stop()`, and standard
 *     `beforeAll`/`afterAll` hooks
 *   - removes `env.client.deployContract(...)` for known project contracts, or
 *     leaves a `// TODO(pact-migrate):` comment naming the line for unlisted ones
 *   - rewrites `env.client` -> `client` and injects `{ client, accounts }` into `test(...)`
 */
export function migrateSource(
  filePath: string,
  source: string,
  knownContracts?: readonly string[],
): MigrateFileResult {
  let out = source;
  const notes: string[] = [];

  // 1. Rewrite curried Next.js `withPactToolbox()(cfg)` and `withPactToolbox(opts)(cfg)`.
  const curriedEmpty = /withPactToolbox\(\s*\)\s*\(([^)]+)\)/g;
  if (curriedEmpty.test(out)) {
    out = out.replace(curriedEmpty, "withPactToolbox($1)");
    notes.push("rewrote curried `withPactToolbox()(nextConfig)` to `withPactToolbox(nextConfig)`");
  }
  const curriedOpts = /withPactToolbox\((\{[\s\S]*?\})\)\s*\(([^)]+)\)/g;
  if (curriedOpts.test(out)) {
    out = out.replace(curriedOpts, "withPactToolbox($2, $1)");
    notes.push("rewrote curried `withPactToolbox(opts)(nextConfig)` to `withPactToolbox(nextConfig, opts)`");
  }

  // 2. Flag removed `@pact-toolbox/unplugin/<subpath>` imports.
  for (const [subpath, replacement] of Object.entries(REMOVED_SUBPATHS)) {
    const pattern = new RegExp(`(["'])@pact-toolbox/unplugin/${subpath}\\1`, "g");
    if (pattern.test(out)) {
      notes.push(`removed subpath \`@pact-toolbox/unplugin/${subpath}\`: ${replacement}`);
      out = out.replace(
        new RegExp(`^(.*@pact-toolbox/unplugin/${subpath}.*)$`, "gm"),
        `// TODO(pact-migrate): @pact-toolbox/unplugin/${subpath} was removed; ${replacement}\n$1`,
      );
    }
  }

  // 3. Rewrite test files that use `createPactTestEnv`.
  if (out.includes("createPactTestEnv")) {
    out = rewriteTestEnvFile(filePath, out, knownContracts, notes);
  }

  return {
    file: filePath,
    changed: out !== source,
    notes,
    output: out,
  };
}

function rewriteTestEnvFile(
  filePath: string,
  input: string,
  knownContracts: readonly string[] | undefined,
  notes: string[],
): string {
  let out = input;

  // Remove `createPactTestEnv` import from `@pact-toolbox/test`.
  out = out.replace(
    /import\s*\{[^}]*\bcreatePactTestEnv\b[^}]*\}\s*from\s*["']@pact-toolbox\/test["'];?\s*\n?/g,
    "",
  );

  // Rewrite `vitest` imports containing `test` or `it` to `@pact-toolbox/vitest`.
  const vitestImport = /import\s*\{([^}]*)\}\s*from\s*["']vitest["'];?/g;
  out = out.replace(vitestImport, (_match, inner: string) => {
    const names = inner
      .split(",")
      .map((s) => s.trim())
      .filter((s) => s.length > 0 && s !== "beforeAll" && s !== "afterAll");
    if (names.length === 0) return "";
    notes.push("switched `vitest` import to `@pact-toolbox/vitest`");
    return `import { ${names.join(", ")} } from "@pact-toolbox/vitest";`;
  });

  // Remove `let env = ...` / `const env = createPactTestEnv(...)` declarations.
  out = out.replace(/^\s*(?:const|let)\s+\w+\s*=\s*(?:await\s+)?createPactTestEnv\([^)]*\);?\s*\n?/gm, "");
  out = out.replace(/^\s*let\s+env\s*(?::[^;=]+)?;\s*\n?/gm, "");

  // Handle `env.client.deployContract("...")` lines.
  const lines = out.split("\n");
  const processedLines: string[] = [];
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i] ?? "";
    const deployMatch = /deployContract\(\s*["']([^"']+)["']/.exec(line);
    if (deployMatch) {
      const target = deployMatch[1] ?? "";
      const base = target.split("/").pop() ?? target;
      const isKnown =
        knownContracts === undefined ||
        knownContracts.some((c) => c === target || c === base || c.endsWith(`/${base}`));
      if (isKnown) {
        notes.push(`removed redundant \`deployContract("${target}")\` (deployed automatically by host)`);
        continue;
      }
      const lineNo = i + 1;
      notes.push(`left TODO at ${filePath}:${lineNo} for unlisted contract "${target}"`);
      processedLines.push(
        `// TODO(pact-migrate): line ${lineNo} deploys "${target}" which is not listed in pact.toml`,
      );
      processedLines.push(line);
      continue;
    }
    if (/^\s*(?:await\s+)?env\.(?:start|stop)\(\s*\);?\s*$/.test(line)) {
      continue;
    }
    processedLines.push(line);
  }
  out = processedLines.join("\n");

  // Remove now-empty `beforeAll(async () => { ... })` / `afterAll(async () => { ... })` blocks.
  out = out.replace(/\b(?:beforeAll|afterAll)\s*\(\s*(?:async\s*)?\(\s*\)\s*=>\s*\{\s*\}\s*\);?\s*\n?/g, "");
  out = out.replace(
    /\b(?:beforeAll|afterAll)\s*\(\s*(?:async\s*)?\(\s*\)\s*=>\s*(?:await\s+)?env\.(?:start|stop)\(\s*\)\s*\);?\s*\n?/g,
    "",
  );

  // Rewrite `env.client` -> `client`.
  if (out.includes("env.client")) {
    out = out.replace(/\benv\.client\b/g, "client");
    notes.push("rewrote `env.client` to `client` fixture");
  }

  // Inject `{ client, accounts }` into `test("...", async () => ...)` / `it("...", async () => ...)`.
  out = out.replace(
    /\b(test|it)\s*\(\s*(["'`][^"'`]+["'`])\s*,\s*async\s*\(\s*\)\s*=>/g,
    "$1($2, async ({ client, accounts }) =>",
  );

  // Clean up extra blank lines left by removed hooks.
  out = out.replace(/\n{3,}/g, "\n\n").trimStart();
  return out;
}

/** Walks a project directory and migrates every `.ts/.tsx/.js/.mjs` file. */
export function migrateProject(options: MigrateProjectOptions): readonly MigrateFileResult[] {
  const results: MigrateFileResult[] = [];
  walkSources(options.root, (fullPath) => {
    const original = readFileSync(fullPath, "utf8");
    const res = migrateSource(fullPath, original, options.knownContracts);
    if (res.changed || res.notes.length > 0) {
      if (res.changed && !options.dryRun) {
        writeFileSync(fullPath, res.output);
      }
      results.push(res);
    }
  });
  return results;
}

function walkSources(dir: string, visit: (fullPath: string) => void): void {
  if (!existsSync(dir)) return;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      if (
        entry.name === "node_modules" ||
        entry.name === "dist" ||
        entry.name === ".next" ||
        entry.name === ".pact" ||
        entry.name === ".git"
      ) {
        continue;
      }
      walkSources(full, visit);
    } else if (entry.isFile() && SOURCE_EXTENSIONS.has(extname(entry.name).toLowerCase())) {
      visit(full);
    }
  }
}

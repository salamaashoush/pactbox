import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { extname, join } from "node:path";

export interface OutputFile {
  readonly file: string;
  readonly content: string;
}

const SCANNABLE_EXTENSIONS = new Set([
  ".js",
  ".mjs",
  ".cjs",
  ".jsx",
  ".ts",
  ".tsx",
  ".html",
  ".htm",
  ".json",
  ".map",
  ".txt",
  ".css",
]);

/**
 * Scans emitted production bundle files for any development secret key (the
 * ten genesis keys and every project-derived development account key).
 * Throws an Error naming the leaking file and redacted prefix if any key is found.
 */
export function scanOutputsForDevSecrets(
  outputs: Iterable<OutputFile>,
  devSecrets: readonly string[],
): void {
  const needles = devSecrets
    .map((s) => s.trim().toLowerCase())
    .filter((s) => s.length >= 32);
  if (needles.length === 0) return;

  for (const { file, content } of outputs) {
    if (content.length === 0) continue;
    const ext = extname(file).toLowerCase();
    if (ext !== "" && !SCANNABLE_EXTENSIONS.has(ext)) continue;
    const lower = content.toLowerCase();
    for (const secret of needles) {
      if (lower.includes(secret)) {
        const prefix = secret.slice(0, 8);
        throw new Error(
          `[pact-toolbox] Production build leaked a development secret key (prefix ${prefix}...) in "${file}". Development keys must never ship in production bundles.`,
        );
      }
    }
  }
}

/**
 * Recursively scans a build output directory (e.g. `.next/` or `dist/`) for
 * leaked development secret keys.
 */
export function scanDirectoryForDevSecrets(dir: string, devSecrets: readonly string[]): void {
  if (!existsSync(dir)) return;
  const outputs: OutputFile[] = [];
  walk(dir, dir, outputs);
  scanOutputsForDevSecrets(outputs, devSecrets);
}

function walk(root: string, current: string, out: OutputFile[]): void {
  let entries;
  try {
    entries = readdirSync(current, { withFileTypes: true });
  } catch {
    return;
  }
  for (const entry of entries) {
    const full = join(current, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "cache" || entry.name === "node_modules") continue;
      walk(root, full, out);
    } else if (entry.isFile()) {
      const ext = extname(entry.name).toLowerCase();
      if (!SCANNABLE_EXTENSIONS.has(ext)) continue;
      try {
        const st = statSync(full);
        if (st.size > 32 * 1024 * 1024) continue;
        const content = readFileSync(full, "utf8");
        const rel = full.startsWith(root) ? full.slice(root.length).replace(/^[/\\]/, "") : full;
        out.push({ file: rel || entry.name, content });
      } catch {
        // ignore unreadable files
      }
    }
  }
}

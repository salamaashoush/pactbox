import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

export interface OutputFile {
  readonly file: string;
  readonly content: string | Uint8Array;
}

interface Needle {
  readonly prefix: string;
  readonly raw: Buffer;
}

function needles(devSecrets: readonly string[]): { readonly hex: RegExp | null; readonly raw: readonly Needle[] } {
  const secrets = [...new Set(devSecrets.map((s) => s.trim().toLowerCase()))];
  for (const s of secrets) {
    if (!/^[0-9a-f]{64}$/.test(s)) {
      throw new Error(`[pact-toolbox] a development secret to scan for is not 64 hex digits (prefix ${s.slice(0, 8)}...)`);
    }
  }
  return {
    hex: secrets.length === 0 ? null : new RegExp(secrets.join("|"), "i"),
    raw: secrets.map((s) => ({ prefix: s.slice(0, 8), raw: Buffer.from(s, "hex") })),
  };
}

function leaked(file: string, prefix: string, form: string): Error {
  return new Error(
    `[pact-toolbox] Production build leaked a development secret key (prefix ${prefix}..., as ${form}) in "${file}". Development keys must never ship in production bundles.`,
  );
}

/**
 * Throws naming the first output holding any of `devSecrets` (the genesis
 * keys and a project's derived development keys) as hex text in any case,
 * or as its 32 raw bytes, which is how a wasm module or native addon holds it.
 */
export function scanOutputsForDevSecrets(outputs: Iterable<OutputFile>, devSecrets: readonly string[]): void {
  const { hex, raw } = needles(devSecrets);
  if (hex === null) return;
  for (const { file, content } of outputs) {
    const bytes = typeof content === "string" ? Buffer.from(content, "utf8") : Buffer.from(content);
    const text = bytes.toString("latin1");
    const found = hex.exec(text);
    if (found !== null) throw leaked(file, found[0].slice(0, 8).toLowerCase(), "hex text");
    for (const n of raw) {
      if (bytes.indexOf(n.raw) >= 0) throw leaked(file, n.prefix, "raw bytes");
    }
  }
}

/**
 * Scans every file under `path` (a build output directory such as `.next/`
 * or `dist/`, or one file) for leaked development secret keys.
 */
export function scanDirectoryForDevSecrets(path: string, devSecrets: readonly string[]): void {
  const outputs: OutputFile[] = [];
  if (statSync(path).isFile()) {
    outputs.push({ file: path, content: readFileSync(path) });
  } else {
    walk(path, path, outputs);
  }
  scanOutputsForDevSecrets(outputs, devSecrets);
}

function walk(root: string, current: string, out: OutputFile[]): void {
  for (const entry of readdirSync(current, { withFileTypes: true })) {
    const full = join(current, entry.name);
    if (entry.isDirectory()) {
      // Next's `cache/` holds the bundler's own caches, development builds'
      // included, and is never served.
      if (entry.name === "cache" && current === root) continue;
      walk(root, full, out);
    } else if (entry.isFile()) {
      out.push({ file: relative(root, full), content: readFileSync(full) });
    }
  }
}

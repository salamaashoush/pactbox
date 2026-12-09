import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

export interface OutputFile {
  readonly file: string;
  readonly content: string | Uint8Array;
}

interface Needle {
  readonly prefix: string;
  readonly raw: Buffer;
  /** Base64 and base64url text of the key, as raw bytes and as hex text, at each byte alignment. */
  readonly encoded: readonly { readonly text: string; readonly form: string }[];
}

/**
 * The characters of `bytes` base64-encoded that depend on `bytes` alone,
 * when they start `alignment` bytes into a three-byte group of a longer
 * stream: what a data URL holding them contains wherever they sit in it.
 */
function base64Inside(bytes: Buffer, alignment: number): string {
  const padded = new Uint8Array(alignment + bytes.length);
  padded.set(bytes, alignment);
  const text = Buffer.from(padded).toString("base64");
  const bits = 8 * (alignment + bytes.length);
  return text.slice(Math.ceil((8 * alignment) / 6), Math.floor(bits / 6));
}

function encodings(raw: Buffer, hexText: Buffer): Needle["encoded"] {
  const out: { text: string; form: string }[] = [];
  for (const [source, of] of [
    [raw, "raw bytes"],
    [hexText, "hex text"],
  ] as const) {
    for (const alignment of [0, 1, 2]) {
      const base64 = base64Inside(source, alignment);
      const url = base64.replaceAll("+", "-").replaceAll("/", "_");
      out.push({ text: base64, form: `base64 of ${of}` });
      if (url !== base64) out.push({ text: url, form: `base64url of ${of}` });
    }
  }
  return out;
}

function needles(devSecrets: readonly string[]): { readonly hex: RegExp | null; readonly raw: readonly Needle[] } {
  const secrets = [...new Set(devSecrets.map((s) => s.trim().toLowerCase()))];
  for (const s of secrets) {
    // An Ed25519 seed is 32 bytes; an Ed448 seed 57; an SLH-DSA secret key 64, 96 or 128.
    if (!/^(?:[0-9a-f]{64}){1,4}$|^[0-9a-f]{114}$/.test(s)) {
      throw new Error(
        `[pactbox] a development secret to scan for is not 64 hex digits (Ed25519), 114 (Ed448), nor an SLH-DSA secret key's 128, 192 or 256 (prefix ${s.slice(0, 8)}...)`,
      );
    }
  }
  return {
    hex: secrets.length === 0 ? null : new RegExp(secrets.join("|"), "i"),
    raw: secrets.map((s) => {
      const raw = Buffer.from(s, "hex");
      return { prefix: s.slice(0, 8), raw, encoded: encodings(raw, Buffer.from(s, "latin1")) };
    }),
  };
}

function leaked(file: string, prefix: string, form: string): Error {
  return new Error(
    `[pactbox] Production build leaked a development secret key (prefix ${prefix}..., as ${form}) in "${file}". Development keys must never ship in production bundles.`,
  );
}

/**
 * Throws naming the first output holding any of `devSecrets` (the genesis
 * keys and a project's derived development keys) as hex text in any case,
 * as its raw bytes, which is how a wasm module or native addon holds it,
 * or as either of those in base64 or base64url, which is how a bundler
 * inlines a small asset as a data URL.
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
      for (const e of n.encoded) {
        if (text.includes(e.text)) throw leaked(file, n.prefix, e.form);
      }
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

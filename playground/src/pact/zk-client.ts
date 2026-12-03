import { type CompileTarget, TARGET_INFO } from "./target.ts";

export interface ModelDirectiveInfo {
  readonly kind: string;
  readonly summary: string;
  readonly line: number;
}

export interface CircuitInfo {
  readonly name: string;
  readonly line: number;
  readonly explicitZk: boolean;
  readonly fieldBits?: string;
  readonly circuitBound?: string;
}

export interface IntrinsicUsage {
  readonly name: string;
  readonly count: number;
  readonly lines: readonly number[];
}

export interface TableAdtInfo {
  readonly name: string;
  readonly schema: string;
  readonly privacy: "private-table" | "nullifier-table" | "ledger-table" | "table";
  readonly adt: string;
  readonly line: number;
}

export interface ZkSourceInspection {
  readonly path: string;
  readonly target: CompileTarget;
  readonly modules: readonly { readonly name: string; readonly line: number }[];
  readonly directives: readonly ModelDirectiveInfo[];
  readonly circuits: readonly CircuitInfo[];
  readonly intrinsics: readonly IntrinsicUsage[];
  readonly tables: readonly TableAdtInfo[];
}

export interface ZkCompileArtifact {
  readonly path: string;
  readonly kind: "text" | "binary";
  readonly size: number;
  readonly preview?: string;
}

export interface ZkCompileResult {
  readonly target: CompileTarget;
  readonly path: string;
  readonly wasmAvailable: boolean;
  readonly wasmUnavailableReason?: string;
  readonly inspection: ZkSourceInspection;
  readonly artifacts: readonly ZkCompileArtifact[];
  readonly error?: string;
  readonly cliCommands: readonly { readonly label: string; readonly command: string }[];
}

export type ZkWorkerRequest =
  | {
      readonly id: number;
      readonly action: "inspect";
      readonly target: CompileTarget;
      readonly path: string;
      readonly source: string;
    }
  | {
      readonly id: number;
      readonly action: "compile";
      readonly target: CompileTarget;
      readonly path: string;
      readonly source: string;
    };

export type ZkWorkerResponse =
  | { readonly id: number; readonly kind: "inspect"; readonly result: ZkSourceInspection }
  | { readonly id: number; readonly kind: "compile"; readonly result: ZkCompileResult }
  | { readonly id: number; readonly kind: "error"; readonly message: string };

const KNOWN_DIRECTIVES = new Set([
  "target",
  "zk-system",
  "zk",
  "witness",
  "public",
  "private",
  "field-bits",
  "circuit-bound",
  "private-table",
  "nullifier-table",
  "ledger-table",
]);

const TRACKED_INTRINSICS = [
  "zk.witness",
  "zk.disclose",
  "zk.checkpoint",
  "zk.commit",
  "zk.persistent-hash",
  "zk.transient-hash",
  "zk.merkle-member",
] as const;

function lineAt(source: string, index: number): number {
  let line = 1;
  for (let i = 0; i < index && i < source.length; i += 1) {
    if (source.charCodeAt(i) === 10) line += 1;
  }
  return line;
}

/** Replaces `;` comments with spaces (preserving newlines and offsets). */
function stripComments(source: string): string {
  let out = "";
  let inString = false;
  let i = 0;
  while (i < source.length) {
    const ch = source[i]!;
    if (inString) {
      out += ch;
      if (ch === "\\" && i + 1 < source.length) {
        out += source[i + 1]!;
        i += 2;
        continue;
      }
      if (ch === '"') inString = false;
      i += 1;
      continue;
    }
    if (ch === '"') {
      inString = true;
      out += ch;
      i += 1;
      continue;
    }
    if (ch === ";") {
      while (i < source.length && source[i] !== "\n") {
        out += " ";
        i += 1;
      }
      continue;
    }
    out += ch;
    i += 1;
  }
  return out;
}

/** Finds matching closing delimiter (`)` or `]`) starting at `openIndex`. */
function findMatchingClose(source: string, openIndex: number, openChar: string, closeChar: string): number {
  let depth = 0;
  let inString = false;
  for (let i = openIndex; i < source.length; i += 1) {
    const ch = source[i]!;
    if (inString) {
      if (ch === "\\") {
        i += 1;
        continue;
      }
      if (ch === '"') inString = false;
      continue;
    }
    if (ch === '"') {
      inString = true;
      continue;
    }
    if (ch === openChar) depth += 1;
    else if (ch === closeChar) {
      depth -= 1;
      if (depth === 0) return i;
    }
  }
  return -1;
}

function collapseWs(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

function formatAdtName(raw: string | undefined, privacy: TableAdtInfo["privacy"], target: CompileTarget): string {
  if (raw) {
    const lower = raw.toLowerCase();
    if (lower === "historic-merkle-tree") return "HistoricMerkleTree";
    if (lower === "merkle-tree") return "MerkleTree";
    if (lower === "set") return "Set";
    if (lower === "counter") return "Counter";
    if (lower === "map") return "Map";
    if (lower === "cell") return "Cell";
    return raw;
  }
  if (target === "midnight") {
    if (privacy === "private-table") return "HistoricMerkleTree";
    if (privacy === "nullifier-table") return "Set";
    return "Map";
  }
  if (privacy === "nullifier-table") return "Nullifier Table";
  if (privacy === "private-table") return "Shielded Notes";
  return "Relational Table";
}

/**
 * Pure static analyzer for Pact source files under ZK/Midnight targets.
 * Extracts `@model` directives, `@model [(zk)]` circuits, `zk.*` intrinsics,
 * and `deftable` ADT mappings with exact 1-based line numbers.
 */
export function inspectPactZkSource(
  path: string,
  source: string,
  target: CompileTarget,
): ZkSourceInspection {
  const clean = stripComments(source);

  const modules: { name: string; line: number }[] = [];
  const modRe = /\(\s*module\s+([A-Za-z_][A-Za-z0-9_-]*)/g;
  for (let m = modRe.exec(clean); m !== null; m = modRe.exec(clean)) {
    modules.push({ name: m[1]!, line: lineAt(clean, m.index) });
  }

  const directives: ModelDirectiveInfo[] = [];
  const tableDirectives = new Map<
    string,
    { privacy: "private-table" | "nullifier-table" | "ledger-table"; adt?: string }
  >();

  // Scan all `@model [ ... ]` blocks and extract top-level `(directive ...)` forms inside them.
  const modelRe = /@model\s*\[/g;
  for (let m = modelRe.exec(clean); m !== null; m = modelRe.exec(clean)) {
    const bracketStart = clean.indexOf("[", m.index);
    if (bracketStart === -1) continue;
    const bracketEnd = findMatchingClose(clean, bracketStart, "[", "]");
    if (bracketEnd === -1) continue;
    let cursor = bracketStart + 1;
    while (cursor < bracketEnd) {
      const ch = clean[cursor]!;
      if (ch === "(") {
        const end = findMatchingClose(clean, cursor, "(", ")");
        if (end === -1 || end > bracketEnd) break;
        const form = collapseWs(clean.slice(cursor, end + 1));
        const headMatch = /^\(\s*([A-Za-z][A-Za-z0-9_-]*)/.exec(form);
        const kind = headMatch?.[1];
        if (kind && KNOWN_DIRECTIVES.has(kind)) {
          directives.push({
            kind,
            summary: form,
            line: lineAt(clean, cursor),
          });
          if (
            kind === "private-table" ||
            kind === "nullifier-table" ||
            kind === "ledger-table"
          ) {
            const tblMatch = /^\(\s*(?:private-table|nullifier-table|ledger-table)\s+([A-Za-z_][A-Za-z0-9_-]*)/.exec(
              form,
            );
            const adtMatch = /'adt\s*:\s*(?:'|"?)([A-Za-z0-9_-]+)/.exec(form);
            if (tblMatch?.[1]) {
              tableDirectives.set(tblMatch[1], {
                privacy: kind,
                adt: adtMatch?.[1],
              });
            }
          }
        }
        cursor = end + 1;
        continue;
      }
      cursor += 1;
    }
  }

  // Extract `(defun name ...)` / `(defpact name ...)` bodies that declare `(zk)` or call `zk.*`.
  const circuits: CircuitInfo[] = [];
  const fnRe = /\(\s*(?:defun|defpact)\s+([A-Za-z_][A-Za-z0-9_-]*)/g;
  for (let m = fnRe.exec(clean); m !== null; m = fnRe.exec(clean)) {
    const fnEnd = findMatchingClose(clean, m.index, "(", ")");
    if (fnEnd === -1) continue;
    const body = clean.slice(m.index, fnEnd + 1);
    const hasExplicitZk = /@model\s*\[[^\]]*\(\s*zk\s*\)/.test(body);
    const usesZk = /\bzk\.[A-Za-z][A-Za-z0-9_-]*/.test(body);
    if (!hasExplicitZk && !usesZk) continue;
    const fieldBitsMatch = /\(\s*field-bits\s+(\{[^}]*\})\s*\)/.exec(body);
    const boundMatch = /\(\s*circuit-bound\s+(\{[^}]*\})\s*\)/.exec(body);
    circuits.push({
      name: m[1]!,
      line: lineAt(clean, m.index),
      explicitZk: hasExplicitZk,
      fieldBits: fieldBitsMatch?.[1] ? collapseWs(fieldBitsMatch[1]) : undefined,
      circuitBound: boundMatch?.[1] ? collapseWs(boundMatch[1]) : undefined,
    });
  }

  // Track `zk.*` intrinsic usage (ignoring string literals).
  const noStrings = clean.replace(/"(?:\\.|[^"\\])*"/g, (s) => " ".repeat(s.length));
  const intrinsics: IntrinsicUsage[] = [];
  for (const name of TRACKED_INTRINSICS) {
    const escaped = name.replace(".", "\\.");
    const re = new RegExp(`(?<![A-Za-z0-9_.-])${escaped}(?![A-Za-z0-9_-])`, "g");
    const lines: number[] = [];
    for (let m = re.exec(noStrings); m !== null; m = re.exec(noStrings)) {
      lines.push(lineAt(noStrings, m.index));
    }
    if (lines.length > 0) {
      intrinsics.push({ name, count: lines.length, lines });
    }
  }

  // Extract `(deftable name:{schema})` declarations.
  const tables: TableAdtInfo[] = [];
  const tableRe = /\(\s*deftable\s+([A-Za-z_][A-Za-z0-9_-]*)\s*:\s*\{([^}]+)\}/g;
  for (let m = tableRe.exec(clean); m !== null; m = tableRe.exec(clean)) {
    const name = m[1]!;
    const schema = m[2]!.trim();
    const meta = tableDirectives.get(name);
    const privacy = meta?.privacy ?? "table";
    tables.push({
      name,
      schema,
      privacy,
      adt: formatAdtName(meta?.adt, privacy, target),
      line: lineAt(clean, m.index),
    });
  }

  return { path, target, modules, directives, circuits, intrinsics, tables };
}

/**
 * Lazy wrapper around `zk.worker.ts`.
 *
 * The underlying Web Worker is NEVER spawned while `compileTarget === "kadena"`
 * (zero startup or memory cost in default Kadena mode).
 */
export class LazyZkClient {
  private worker: Worker | null = null;
  private nextId = 1;
  private pending = new Map<
    number,
    { resolve: (value: ZkWorkerResponse) => void; reject: (err: Error) => void }
  >();

  private ensureWorker(): Worker {
    if (this.worker !== null) return this.worker;
    const worker = new Worker(new URL("../worker/zk.worker.ts", import.meta.url), {
      type: "module",
    });
    worker.onmessage = (event: MessageEvent<ZkWorkerResponse>) => {
      const data = event.data;
      const entry = this.pending.get(data.id);
      if (entry === undefined) return;
      this.pending.delete(data.id);
      if (data.kind === "error") {
        entry.reject(new Error(data.message));
      } else {
        entry.resolve(data);
      }
    };
    worker.onerror = (event) => {
      const err = new Error(event.message || "ZK worker failed");
      for (const entry of this.pending.values()) entry.reject(err);
      this.pending.clear();
      this.dispose();
    };
    this.worker = worker;
    return worker;
  }

  async compile(
    target: CompileTarget,
    path: string,
    source: string,
  ): Promise<ZkCompileResult> {
    if (target === "kadena") {
      return {
        target,
        path,
        wasmAvailable: false,
        wasmUnavailableReason: "Switch to Kadena ZK or Midnight to run ZK target compilation.",
        inspection: inspectPactZkSource(path, source, target),
        artifacts: [],
        cliCommands: TARGET_INFO.kadena.cliCommands,
      };
    }
    const id = this.nextId++;
    const worker = this.ensureWorker();
    const response = await new Promise<ZkWorkerResponse>((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      const request: ZkWorkerRequest = { id, action: "compile", target, path, source };
      worker.postMessage(request);
    });
    if (response.kind !== "compile") {
      throw new Error("Unexpected response from ZK worker");
    }
    return response.result;
  }

  dispose(): void {
    if (this.worker !== null) {
      this.worker.terminate();
      this.worker = null;
    }
    for (const entry of this.pending.values()) {
      entry.reject(new Error("ZK worker disposed"));
    }
    this.pending.clear();
  }
}

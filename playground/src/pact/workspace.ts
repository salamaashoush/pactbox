import type { VirtualFs, VirtualFsTree } from "@barqjs/arc-workbench";

import { EXAMPLES } from "../examples/index.ts";
import type { Files } from "./protocol.ts";

/** What a shared link carries. */
export interface SharedWorkspace {
  tree: VirtualFsTree;
  active: string;
}

export const SHARE_KEY = "workspace";

export const ROOT_URI = "file:///workspace/";

export function uriOf(path: string): string {
  return ROOT_URI + path;
}

export function pathOf(uri: string): string {
  return uri.startsWith(ROOT_URI) ? uri.slice(ROOT_URI.length) : uri;
}

/** What the language server reads: Pact modules and REPL scripts, not the manifest. */
export function isPact(path: string): boolean {
  return path.endsWith(".pact") || path.endsWith(".repl");
}

export function languageOf(path: string): string | undefined {
  if (isPact(path)) return "pact";
  if (path.endsWith(".toml")) return "toml";
  if (path.endsWith(".tsx") || path.endsWith(".ts") || path.endsWith(".mts")) return "typescript";
  if (path.endsWith(".jsx") || path.endsWith(".js") || path.endsWith(".mjs")) return "javascript";
  if (path.endsWith(".json")) return "json";
  if (path.endsWith(".html")) return "html";
  if (path.endsWith(".css")) return "css";
  if (path.endsWith(".md")) return "markdown";
  return undefined;
}

/** Whether a workspace contains a web dApp entrypoint that can be previewed live in the browser. */
export function appEntryOf(files: readonly string[]): string | undefined {
  const candidates = [
    "src/main.tsx",
    "src/index.tsx",
    "src/App.tsx",
    "src/app/page.tsx",
    "src/main.ts",
    "src/index.ts",
  ];
  return candidates.find((c) => files.includes(c));
}

const CHAIN_URI = "pact-chain:/";
const LEGACY_CHAIN_URI = "pact-chain:///";

/** A module's code as a chain holds it, open read-only beside the workspace. */
export interface ChainDoc {
  chain: number;
  name: string;
  code: string;
}

/** The tab of `name`'s code on `chain`. */
export function chainTab(chain: number, name: string): string {
  return `chain:${String(chain)}/${name}`;
}

/** Where the language server reads `name`'s code on `chain`, apart from the workspace. */
export function chainUri(chain: number, name: string): string {
  return `${CHAIN_URI}${String(chain)}/${name}.pact`;
}

/** The chain and module a deployed module's document is, if `uri` names one. */
export function chainDocOf(uri: string): { chain: number; name: string } | undefined {
  let rest: string;
  if (uri.startsWith(LEGACY_CHAIN_URI)) {
    rest = uri.slice(LEGACY_CHAIN_URI.length);
  } else if (uri.startsWith(CHAIN_URI)) {
    rest = uri.slice(CHAIN_URI.length);
  } else {
    return undefined;
  }
  const slash = rest.indexOf("/");
  if (slash === -1) return undefined;
  const chain = Number(rest.slice(0, slash));
  const file = rest.slice(slash + 1);
  if (!Number.isInteger(chain) || file.length === 0) return undefined;
  return { chain, name: file.replace(/\.pact$/, "") };
}

/** The tab a document the language server names is shown in. */
export function tabOf(uri: string): string {
  const doc = chainDocOf(uri);
  return doc === undefined ? pathOf(uri) : chainTab(doc.chain, doc.name);
}

export function exampleTree(id: string): VirtualFsTree {
  const example = EXAMPLES.find((e) => e.id === id) ?? EXAMPLES[0]!;
  return { ...example.files };
}

export function isShared(value: unknown): value is SharedWorkspace {
  if (typeof value !== "object" || value === null) return false;
  const w = value as Partial<SharedWorkspace>;
  return typeof w.active === "string" && typeof w.tree === "object" && w.tree !== null;
}

/** Every file's text by path, as the session worker's `load` reads them. */
export function filesOf(fs: VirtualFs): Files {
  const files: Files = {};
  for (const path of fs.files()) files[path] = fs.read(path) ?? "";
  return files;
}

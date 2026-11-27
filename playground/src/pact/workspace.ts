import type { VirtualFs, VirtualFsTree } from "@barqjs/arc";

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
  return path.endsWith(".toml") ? "toml" : undefined;
}

const CHAIN_URI = "pact-chain:///";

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

/** The tab a document the language server names is shown in. */
export function tabOf(uri: string): string {
  if (!uri.startsWith(CHAIN_URI)) return pathOf(uri);
  const [chain = "0", file = ""] = uri.slice(CHAIN_URI.length).split("/");
  return chainTab(Number(chain), file.replace(/\.pact$/, ""));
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

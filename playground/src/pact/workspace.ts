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

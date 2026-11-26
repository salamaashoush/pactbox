import { readUrlState, writeUrlState } from "@barqjs/primitives";

import { EXAMPLES } from "../examples/index.ts";
import type { Files } from "./protocol.ts";

/** Everything a shared link carries. */
export interface Workspace {
  files: Files;
  active: string;
  entry: string;
}

function valid(value: unknown): value is Workspace {
  if (typeof value !== "object" || value === null) return false;
  const w = value as Partial<Workspace>;
  return (
    typeof w.active === "string" &&
    typeof w.entry === "string" &&
    typeof w.files === "object" &&
    w.files !== null &&
    Object.values(w.files).every((text) => typeof text === "string")
  );
}

export function exampleWorkspace(id: string): Workspace {
  const example = EXAMPLES.find((e) => e.id === id) ?? EXAMPLES[0]!;
  return { files: { ...example.files }, active: example.entry, entry: example.entry };
}

/** The workspace a link opened, if it carries one. */
export async function sharedWorkspace(): Promise<Workspace | undefined> {
  const shared = await readUrlState<unknown>();
  return valid(shared) ? shared : undefined;
}

/** Puts the workspace into the address bar and returns the link. */
export function share(workspace: Workspace): Promise<string> {
  return writeUrlState(workspace);
}

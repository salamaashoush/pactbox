/**
 * Remote deploy journals (`docs/plans/project-and-deploy.md` §2.5): each key
 * holds append-only JSONL `Record` lines keyed by `<networkId>:<genesisHash>`.
 * Records are persisted *before* any command is sent to a remote node so
 * reloads can resume pending transactions without double-sending.
 */

import { indexedKeyValueStore } from "@barqjs/primitives/storage";

const journals = indexedKeyValueStore("pact-playground:journals");

export function journalKey(networkId: string, genesis: string, project = ""): string {
  return `${networkId}:${genesis || "default"}:${project}`;
}

export async function loadJournal(key: string): Promise<string> {
  return ((await journals.get<string[]>(key)) ?? []).join("\n");
}

export async function appendJournal(key: string, newLines: readonly string[]): Promise<void> {
  if (newLines.length === 0) return;
  const existing = (await journals.get<string[]>(key)) ?? [];
  await journals.set(key, [...existing, ...newLines]);
}

export async function clearJournal(key: string): Promise<void> {
  await journals.delete(key);
}

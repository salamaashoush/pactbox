/**
 * IndexedDB persistence for remote deploy journals (`docs/plans/project-and-deploy.md` §2.5).
 * Each key holds append-only JSONL `Record` lines keyed by `<networkId>:<genesisHash>`.
 * Records are persisted *before* any command is sent to a remote node so reloads can
 * resume pending transactions without double-sending.
 */

import { idbRequest, idbTransactionDone, openIdb } from "./idb.ts";

const DB_NAME = "pact-playground-journals";
const STORE_NAME = "journals";

interface JournalEntry {
  key: string;
  lines: string[];
  updatedAt: number;
}

const memoryFallback = new Map<string, string[]>();

export function journalKey(networkId: string, genesis: string, project = ""): string {
  return `${networkId}:${genesis || "default"}:${project}`;
}

export async function loadJournal(key: string): Promise<string> {
  const db = await openIdb(DB_NAME, STORE_NAME, "key");
  if (db === null) {
    return (memoryFallback.get(key) ?? []).join("\n");
  }
  try {
    const tx = db.transaction(STORE_NAME, "readonly");
    const entry = (await idbRequest(tx.objectStore(STORE_NAME).get(key))) as JournalEntry | undefined;
    return entry ? entry.lines.join("\n") : "";
  } catch {
    return "";
  } finally {
    db.close();
  }
}

export async function appendJournal(key: string, newLines: readonly string[]): Promise<void> {
  if (newLines.length === 0) return;
  const db = await openIdb(DB_NAME, STORE_NAME, "key");
  if (db === null) {
    const existing = memoryFallback.get(key) ?? [];
    memoryFallback.set(key, [...existing, ...newLines]);
    return;
  }
  try {
    const tx = db.transaction(STORE_NAME, "readwrite");
    const store = tx.objectStore(STORE_NAME);
    const existing = ((await idbRequest(store.get(key))) as JournalEntry | undefined)?.lines ?? [];
    const entry: JournalEntry = {
      key,
      lines: [...existing, ...newLines],
      updatedAt: Date.now(),
    };
    store.put(entry);
    await idbTransactionDone(tx);
  } finally {
    db.close();
  }
}

export async function clearJournal(key: string): Promise<void> {
  memoryFallback.delete(key);
  const db = await openIdb(DB_NAME, STORE_NAME, "key");
  if (db === null) return;
  try {
    const tx = db.transaction(STORE_NAME, "readwrite");
    tx.objectStore(STORE_NAME).delete(key);
    await idbTransactionDone(tx);
  } catch {
    // ignore storage errors
  } finally {
    db.close();
  }
}

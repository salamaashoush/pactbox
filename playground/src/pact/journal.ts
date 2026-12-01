/**
 * IndexedDB persistence for remote deploy journals (`docs/plans/project-and-deploy.md` §2.5).
 * Each key holds append-only JSONL `Record` lines keyed by `<networkId>:<genesisHash>`.
 * Records are persisted *before* any command is sent to a remote node so reloads can
 * resume pending transactions without double-sending.
 */

const DB_NAME = "pact-playground-journals";
const DB_VERSION = 1;
const STORE_NAME = "journals";

interface JournalEntry {
  key: string;
  lines: string[];
  updatedAt: number;
}

const memoryFallback = new Map<string, string[]>();

function openDb(): Promise<IDBDatabase | null> {
  if (typeof indexedDB === "undefined") return Promise.resolve(null);
  return new Promise((resolve) => {
    try {
      const req = indexedDB.open(DB_NAME, DB_VERSION);
      req.onupgradeneeded = () => {
        const db = req.result;
        if (!db.objectStoreNames.contains(STORE_NAME)) {
          db.createObjectStore(STORE_NAME, { keyPath: "key" });
        }
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => resolve(null);
    } catch {
      resolve(null);
    }
  });
}

export function journalKey(networkId: string, genesis: string, project = ""): string {
  return `${networkId}:${genesis || "default"}:${project}`;
}

export async function loadJournal(key: string): Promise<string> {
  const db = await openDb();
  if (db === null) {
    return (memoryFallback.get(key) ?? []).join("\n");
  }
  return new Promise((resolve) => {
    try {
      const tx = db.transaction(STORE_NAME, "readonly");
      const req = tx.objectStore(STORE_NAME).get(key);
      req.onsuccess = () => {
        const entry = req.result as JournalEntry | undefined;
        resolve(entry ? entry.lines.join("\n") : "");
      };
      req.onerror = () => resolve("");
    } catch {
      resolve("");
    } finally {
      db.close();
    }
  });
}

export async function appendJournal(key: string, newLines: readonly string[]): Promise<void> {
  if (newLines.length === 0) return;
  const db = await openDb();
  if (db === null) {
    const existing = memoryFallback.get(key) ?? [];
    memoryFallback.set(key, [...existing, ...newLines]);
    return;
  }
  return new Promise((resolve, reject) => {
    try {
      const tx = db.transaction(STORE_NAME, "readwrite");
      const store = tx.objectStore(STORE_NAME);
      const getReq = store.get(key);
      getReq.onsuccess = () => {
        const existing = (getReq.result as JournalEntry | undefined)?.lines ?? [];
        const entry: JournalEntry = {
          key,
          lines: [...existing, ...newLines],
          updatedAt: Date.now(),
        };
        store.put(entry);
      };
      tx.oncomplete = () => {
        db.close();
        resolve();
      };
      tx.onerror = () => {
        db.close();
        reject(tx.error ?? new Error("IndexedDB journal write failed"));
      };
    } catch (error) {
      db.close();
      reject(error instanceof Error ? error : new Error(String(error)));
    }
  });
}

export async function clearJournal(key: string): Promise<void> {
  memoryFallback.delete(key);
  const db = await openDb();
  if (db === null) return;
  return new Promise((resolve) => {
    try {
      const tx = db.transaction(STORE_NAME, "readwrite");
      tx.objectStore(STORE_NAME).delete(key);
      tx.oncomplete = () => {
        db.close();
        resolve();
      };
      tx.onerror = () => {
        db.close();
        resolve();
      };
    } catch {
      db.close();
      resolve();
    }
  });
}

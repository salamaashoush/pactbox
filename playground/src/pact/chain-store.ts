/**
 * Per-workspace IndexedDB persistence for the Playground's in-process Chainweb
 * devnet state (exported post-prelude mined blocks + deploy journal JSON).
 *
 * Each saved project (`projectId`) and each built-in example (`example:<id>`)
 * keeps its own isolated local chain history across browser reloads. Clicking
 * "Reset network" clears that workspace's persisted entry back to genesis.
 */

const DB_NAME = "pact-playground-chain-state";
const STORE_NAME = "chains";

interface ChainStateRecord {
  readonly id: string;
  readonly stateJson: string;
  readonly updatedAt: number;
}

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    if (typeof indexedDB === "undefined") {
      reject(new Error("IndexedDB is unavailable"));
      return;
    }
    const req = indexedDB.open(DB_NAME, 1);
    req.onupgradeneeded = () => {
      const db = req.result;
      if (!db.objectStoreNames.contains(STORE_NAME)) {
        db.createObjectStore(STORE_NAME, { keyPath: "id" });
      }
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error("Failed to open chain state IndexedDB"));
  });
}

/** Loads the persisted chain state JSON for `workspaceKey`, or `null` if none exists. */
export async function loadChainState(workspaceKey: string): Promise<string | null> {
  try {
    const db = await openDb();
    try {
      return await new Promise<string | null>((resolve, reject) => {
        const tx = db.transaction(STORE_NAME, "readonly");
        const req = tx.objectStore(STORE_NAME).get(workspaceKey);
        req.onsuccess = () => {
          const rec = req.result as ChainStateRecord | undefined;
          resolve(typeof rec?.stateJson === "string" && rec.stateJson.length > 0 ? rec.stateJson : null);
        };
        req.onerror = () => reject(req.error ?? new Error("Failed to read chain state"));
      });
    } finally {
      db.close();
    }
  } catch {
    return null;
  }
}

/** Saves the exported chain state JSON for `workspaceKey` into IndexedDB. */
export async function saveChainState(workspaceKey: string, stateJson: string): Promise<void> {
  try {
    const db = await openDb();
    try {
      await new Promise<void>((resolve, reject) => {
        const tx = db.transaction(STORE_NAME, "readwrite");
        const record: ChainStateRecord = {
          id: workspaceKey,
          stateJson,
          updatedAt: Date.now(),
        };
        tx.objectStore(STORE_NAME).put(record);
        tx.oncomplete = () => resolve();
        tx.onerror = () => reject(tx.error ?? new Error("Failed to save chain state"));
      });
    } finally {
      db.close();
    }
  } catch {
    // Ignore storage quota or private browsing failures gracefully.
  }
}

/** Removes the persisted chain state for `workspaceKey` (used by Reset network and project deletion). */
export async function clearChainState(workspaceKey: string): Promise<void> {
  try {
    const db = await openDb();
    try {
      await new Promise<void>((resolve, reject) => {
        const tx = db.transaction(STORE_NAME, "readwrite");
        tx.objectStore(STORE_NAME).delete(workspaceKey);
        tx.oncomplete = () => resolve();
        tx.onerror = () => reject(tx.error ?? new Error("Failed to clear chain state"));
      });
    } finally {
      db.close();
    }
  } catch {
    // Ignore storage errors gracefully.
  }
}

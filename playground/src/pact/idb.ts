/**
 * Minimal IndexedDB helper shared by chain-state, deploy-journal, and project
 * persistence. Always closes `IDBDatabase` handles once a transaction finishes
 * and degrades gracefully when `indexedDB` is unavailable.
 */

export function openIdb(
  dbName: string,
  storeName: string,
  keyPath: string,
  version = 1,
): Promise<IDBDatabase | null> {
  if (typeof indexedDB === "undefined") return Promise.resolve(null);
  return new Promise((resolve) => {
    try {
      const req = indexedDB.open(dbName, version);
      req.onupgradeneeded = () => {
        const db = req.result;
        if (!db.objectStoreNames.contains(storeName)) {
          db.createObjectStore(storeName, { keyPath });
        }
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => resolve(null);
    } catch {
      resolve(null);
    }
  });
}

export async function withStore<T>(
  dbName: string,
  storeName: string,
  keyPath: string,
  mode: IDBTransactionMode,
  fallback: T,
  run: (store: IDBObjectStore, tx: IDBTransaction) => Promise<T>,
): Promise<T> {
  const db = await openIdb(dbName, storeName, keyPath);
  if (db === null) return fallback;
  try {
    const tx = db.transaction(storeName, mode);
    const store = tx.objectStore(storeName);
    return await run(store, tx);
  } catch {
    return fallback;
  } finally {
    db.close();
  }
}

export function idbRequest<T>(req: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error("IndexedDB request failed"));
  });
}

export function idbTransactionDone(tx: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error ?? new Error("IndexedDB transaction failed"));
    tx.onabort = () => reject(tx.error ?? new Error("IndexedDB transaction aborted"));
  });
}

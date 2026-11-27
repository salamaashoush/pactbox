/**
 * The development wallet's sealed keys, kept in IndexedDB as the keystore's
 * own records: opaque text here, sealed and opened only in Rust.
 */

const DB = "pact-playground-wallet";
const STORE = "keys";

/** A sealed key as the wallet keeps it. */
export interface StoredRecord {
  name: string;
  public: string;
  /** The keystore record's text, which `pact`'s keystore reads as it is. */
  record: string;
}

function open(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DB, 1);
    request.onupgradeneeded = () => {
      request.result.createObjectStore(STORE, { keyPath: "name" });
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error("IndexedDB did not open"));
  });
}

async function run<T>(
  mode: IDBTransactionMode,
  act: (store: IDBObjectStore) => IDBRequest<T>,
): Promise<T> {
  const db = await open();
  try {
    return await new Promise<T>((resolve, reject) => {
      const request = act(db.transaction(STORE, mode).objectStore(STORE));
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error ?? new Error("IndexedDB refused the request"));
    });
  } finally {
    db.close();
  }
}

export function storedRecords(): Promise<StoredRecord[]> {
  return run("readonly", (store) => store.getAll() as IDBRequest<StoredRecord[]>);
}

export async function storeRecord(record: StoredRecord): Promise<void> {
  await run("readwrite", (store) => store.put(record));
}

export async function forgetRecord(name: string): Promise<void> {
  await run("readwrite", (store) => store.delete(name));
}

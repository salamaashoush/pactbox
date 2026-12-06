import type { SigningScheme } from "./native.js";

/** A sealed keystore record as the development wallet stores it, with its clear fields. */
export interface StoredRecord {
  readonly name: string;
  /** The public key in hex, as a command's signer names it. */
  readonly public: string;
  readonly scheme: SigningScheme;
  /** The key as a keyset holds it: hex for Ed25519, `q` and hex for SLH-DSA. */
  readonly keysetKey: string;
  /** The key's own account: `k:` for Ed25519, `q:` for SLH-DSA. */
  readonly account: string;
  /** The keystore record's JSON text, identical to `pact`'s keystore files. */
  readonly record: string;
}

/** Persistent storage for opaque sealed keystore records (IndexedDB in browsers). */
export interface RecordStore {
  list(): Promise<StoredRecord[]>;
  put(record: StoredRecord): Promise<void>;
  delete(name: string): Promise<void>;
}

const DEFAULT_DB = "pact-toolbox-dev-wallet";
const STORE = "keys";

function openDb(dbName: string): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(dbName, 1);
    request.onupgradeneeded = () => {
      request.result.createObjectStore(STORE, { keyPath: "name" });
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error("IndexedDB did not open"));
  });
}

async function runTx<T>(
  dbName: string,
  mode: IDBTransactionMode,
  act: (store: IDBObjectStore) => IDBRequest<T>,
): Promise<T> {
  const db = await openDb(dbName);
  try {
    return await new Promise<T>((resolve, reject) => {
      const tx = db.transaction(STORE, mode);
      const request = act(tx.objectStore(STORE));
      let hasResult = false;
      let result!: T;
      request.onsuccess = () => {
        hasResult = true;
        result = request.result;
      };
      request.onerror = () => reject(request.error ?? new Error("IndexedDB refused the request"));
      tx.oncomplete = () => {
        if (hasResult) resolve(result);
        else resolve(request.result);
      };
      tx.onerror = () => reject(tx.error ?? request.error ?? new Error("IndexedDB transaction failed"));
      tx.onabort = () => reject(tx.error ?? new Error("IndexedDB transaction aborted"));
    });
  } finally {
    db.close();
  }
}

/** IndexedDB store holding sealed keystore records per origin. */
export function indexedDbStore(dbName = DEFAULT_DB): RecordStore {
  return {
    list(): Promise<StoredRecord[]> {
      return runTx(dbName, "readonly", (store) => store.getAll() as IDBRequest<StoredRecord[]>);
    },
    async put(record: StoredRecord): Promise<void> {
      await runTx(dbName, "readwrite", (store) => store.put(record));
    },
    async delete(name: string): Promise<void> {
      await runTx(dbName, "readwrite", (store) => store.delete(name));
    },
  };
}

/** In-memory record store for Node, tests, and environments without IndexedDB. */
export function memoryStore(initial: readonly StoredRecord[] = []): RecordStore {
  const map = new Map<string, StoredRecord>(initial.map((r) => [r.name, r]));
  return {
    list(): Promise<StoredRecord[]> {
      return Promise.resolve([...map.values()]);
    },
    put(record: StoredRecord): Promise<void> {
      map.set(record.name, record);
      return Promise.resolve();
    },
    delete(name: string): Promise<void> {
      map.delete(name);
      return Promise.resolve();
    },
  };
}

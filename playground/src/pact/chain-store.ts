/**
 * Per-workspace IndexedDB persistence for the Playground's in-process Chainweb
 * devnet state (exported post-prelude mined blocks + deploy journal JSON).
 *
 * Each saved project (`projectId`) and each built-in example (`example:<id>`)
 * keeps its own isolated local chain history across browser reloads. Clicking
 * "Reset network" clears that workspace's persisted entry back to genesis.
 */

import { idbRequest, idbTransactionDone, withStore } from "./idb.ts";

const DB_NAME = "pact-playground-chain-state";
const STORE_NAME = "chains";

interface ChainStateRecord {
  readonly id: string;
  readonly stateJson: string;
  readonly updatedAt: number;
}

/** Loads the persisted chain state JSON for `workspaceKey`, or `null` if none exists. */
export function loadChainState(workspaceKey: string): Promise<string | null> {
  return withStore<string | null>(DB_NAME, STORE_NAME, "id", "readonly", null, async (store) => {
    const rec = (await idbRequest(store.get(workspaceKey))) as ChainStateRecord | undefined;
    return typeof rec?.stateJson === "string" && rec.stateJson.length > 0 ? rec.stateJson : null;
  });
}

/** Saves the exported chain state JSON for `workspaceKey` into IndexedDB. */
export async function saveChainState(workspaceKey: string, stateJson: string): Promise<void> {
  await withStore<void>(DB_NAME, STORE_NAME, "id", "readwrite", undefined, async (store, tx) => {
    const record: ChainStateRecord = {
      id: workspaceKey,
      stateJson,
      updatedAt: Date.now(),
    };
    store.put(record);
    await idbTransactionDone(tx);
  });
}

/** Removes the persisted chain state for `workspaceKey` (used by Reset network & Delete project). */
export async function clearChainState(workspaceKey: string): Promise<void> {
  await withStore<void>(DB_NAME, STORE_NAME, "id", "readwrite", undefined, async (store, tx) => {
    store.delete(workspaceKey);
    await idbTransactionDone(tx);
  });
}

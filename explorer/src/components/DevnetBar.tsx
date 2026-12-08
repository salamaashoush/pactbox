import { Show, createSignal } from "@barqjs/core";

import {
  advanceDevTime,
  mineDevBlocks,
  revertDevSnapshot,
  takeDevSnapshot,
} from "../api/devnet.ts";
import {
  devInfo,
  pushToast,
  refreshAll,
  setSnapshotId,
  snapshotId,
} from "../state/store.ts";
import { IconBox, IconCamera, IconClock, IconUndo } from "./Icons.tsx";

export function DevnetBar() {
  const [busy, setBusy] = createSignal<string | null>(null);

  const runAction = async (name: string, fn: () => Promise<void>) => {
    if (busy() !== null) return;
    setBusy(name);
    try {
      await fn();
    } catch (err) {
      pushToast(err instanceof Error ? err.message : String(err), "error");
    } finally {
      setBusy(null);
    }
  };

  return (
    <Show when={devInfo() !== null}>
      {() => {
        const info = devInfo()!;
        return (
          <div class="exp-devbar" aria-label="Devnet Controls">
            <div class="exp-devbar-title">
              <span class="badge badge-emerald">Devnet</span>
              <span>{`${info.networkId} · ${info.mining} mining`}</span>
            </div>
            <div class="exp-devbar-actions">
              <button
                type="button"
                class="btn btn-sm btn-primary"
                disabled={busy() !== null}
                onClick={() =>
                  void runAction("mine", async () => {
                    await mineDevBlocks(1, "0");
                    pushToast("Mined 1 block round across chains", "success");
                    await refreshAll(false);
                  })
                }
              >
                <IconBox size={13} />
                {busy() === "mine" ? "Mining…" : "Mine Block"}
              </button>

              <button
                type="button"
                class="btn btn-sm"
                disabled={busy() !== null}
                onClick={() =>
                  void runAction("time", async () => {
                    await advanceDevTime(3600);
                    pushToast("Advanced devnet clock +1 hour", "info");
                    await refreshAll(false);
                  })
                }
              >
                <IconClock size={13} />
                +1h Clock
              </button>

              <button
                type="button"
                class="btn btn-sm"
                disabled={busy() !== null}
                onClick={() =>
                  void runAction("snap", async () => {
                    const id = await takeDevSnapshot();
                    setSnapshotId(id);
                    pushToast(`Captured snapshot #${id}`, "success");
                  })
                }
              >
                <IconCamera size={13} />
                Snapshot
              </button>

              <Show when={snapshotId() !== null}>
                <button
                  type="button"
                  class="btn btn-sm"
                  disabled={busy() !== null}
                  onClick={() =>
                    void runAction("revert", async () => {
                      const id = snapshotId();
                      if (id === null) return;
                      await revertDevSnapshot(id);
                      pushToast(`Reverted devnet to snapshot #${id}`, "info");
                      await refreshAll(true);
                    })
                  }
                >
                  <IconUndo size={13} />
                  {`Revert #${snapshotId()}`}
                </button>
              </Show>
            </div>
          </div>
        );
      }}
    </Show>
  );
}

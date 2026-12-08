import { createEffect, createSignal, onCleanup } from "@barqjs/core";

import {
  probeDevInfo,
  subscribeDevEvents,
  type DevStreamEvent,
} from "../api/devnet.ts";
import {
  BLOCK_SUMMARY_FIELDS,
  IndexerUnavailableError,
  TX_DETAIL_FIELDS,
  TX_SUMMARY_FIELDS,
  fetchNetworkMetrics,
  fetchOverview,
  mapBlockSummary,
  mapTxDetail,
  mapTxSummary,
  runPactQuery,
  type RawBlockNode,
  type RawTxDetail,
  type RawTxNode,
} from "../api/graphql.ts";
import {
  fetchRestNodeInfo,
  fetchRestRecentBlocks,
  runRestLocal,
  subscribeRestHeaderUpdates,
  type RestNodeInfo,
} from "../api/rest.ts";
import type {
  BlockSummary,
  DevNodeInfo,
  NetworkInfo,
  ToastItem,
  TxDetail,
  TxSummary,
} from "../api/types.ts";
import { GraphqlWsClient, type WsStatus } from "../api/ws.ts";
import { reconcileKeyedList } from "./reconcile.ts";

export type DataMode = "connecting" | "indexer" | "rest";

// Shared 1-second clock for `<RelativeTime />` text nodes only.
const [nowMs, setNowMs] = createSignal(Date.now());
export { nowMs };

// Primary explorer state
const [mode, setMode] = createSignal<DataMode>("connecting");
const [live, setLive] = createSignal(true);
const [wsStatus, setWsStatus] = createSignal<WsStatus>("idle");
const [loading, setLoading] = createSignal(true);
const [error, setError] = createSignal<string | null>(null);
const [restNoticeDismissed, setRestNoticeDismissed] = createSignal(false);

const [networkInfo, setNetworkInfo] = createSignal<NetworkInfo | null>(null);
const [restInfo, setRestInfo] = createSignal<RestNodeInfo | null>(null);
const [lastBlockHeight, setLastBlockHeight] = createSignal(0);
const [blocks, setBlocks] = createSignal<readonly BlockSummary[]>([]);
const [transactions, setTransactions] = createSignal<readonly TxSummary[]>([]);
const [freshBlocks, setFreshBlocks] = createSignal<ReadonlySet<string>>(new Set());
const [freshTxs, setFreshTxs] = createSignal<ReadonlySet<string>>(new Set());
const [refreshSeq, setRefreshSeq] = createSignal(0);

// Devnet state & toasts
const [devInfo, setDevInfo] = createSignal<DevNodeInfo | null>(null);
const [snapshotId, setSnapshotId] = createSignal<number | null>(null);
const [toasts, setToasts] = createSignal<readonly ToastItem[]>([]);

export {
  blocks,
  devInfo,
  error,
  freshBlocks,
  freshTxs,
  lastBlockHeight,
  live,
  loading,
  mode,
  networkInfo,
  refreshSeq,
  restInfo,
  restNoticeDismissed,
  setLive,
  setRestNoticeDismissed,
  setSnapshotId,
  snapshotId,
  toasts,
  transactions,
  wsStatus,
};

let toastSeq = 1;
export function pushToast(message: string, tone: ToastItem["tone"] = "info"): void {
  const id = toastSeq++;
  setToasts((prev) => [...prev.slice(-3), { id, tone, message }]);
  setTimeout(() => {
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, 4200);
}

export function dismissToast(id: number): void {
  setToasts((prev) => prev.filter((t) => t.id !== id));
}

const wsClient = new GraphqlWsClient((status) => {
  setWsStatus(status);
});

const blockSort = (a: BlockSummary, b: BlockSummary): number =>
  b.height !== a.height ? b.height - a.height : a.chainId - b.chainId;

const txSort = (a: TxSummary, b: TxSummary): number => {
  const ah = a.blockHeight ?? Number.MAX_SAFE_INTEGER;
  const bh = b.blockHeight ?? Number.MAX_SAFE_INTEGER;
  if (bh !== ah) return bh - ah;
  return Date.parse(b.creationTime) - Date.parse(a.creationTime);
};

function flashFreshBlocks(keys: ReadonlySet<string>): void {
  if (keys.size === 0) return;
  setFreshBlocks((prev) => new Set([...prev, ...keys]));
  setTimeout(() => {
    setFreshBlocks((prev) => {
      const next = new Set(prev);
      for (const k of keys) next.delete(k);
      return next;
    });
  }, 950);
}

function flashFreshTxs(keys: ReadonlySet<string>): void {
  if (keys.size === 0) return;
  setFreshTxs((prev) => new Set([...prev, ...keys]));
  setTimeout(() => {
    setFreshTxs((prev) => {
      const next = new Set(prev);
      for (const k of keys) next.delete(k);
      return next;
    });
  }, 950);
}

function mergeIncomingBlocks(incoming: readonly BlockSummary[], seed = false): void {
  if (incoming.length === 0) return;
  let maxH = lastBlockHeight();
  for (const b of incoming) {
    if (b.height > maxH) maxH = b.height;
  }
  if (maxH > lastBlockHeight()) setLastBlockHeight(maxH);

  const res = reconcileKeyedList(blocks(), incoming, (b) => b.hash, {
    limit: 96,
    sort: blockSort,
    seed,
  });
  setBlocks(res.items);
  flashFreshBlocks(res.addedKeys);
}

function mergeIncomingTxs(incoming: readonly TxSummary[], seed = false): void {
  if (incoming.length === 0) return;
  const res = reconcileKeyedList(transactions(), incoming, (t) => t.hash, {
    limit: 30,
    sort: txSort,
    merge: (prev, next) =>
      prev.status !== next.status || prev.blockHeight !== next.blockHeight ? next : prev,
    seed,
  });
  setTransactions(res.items);
  flashFreshTxs(res.addedKeys);
}

let metricsTimer: ReturnType<typeof setTimeout> | null = null;
function scheduleMetricsRefresh(): void {
  if (metricsTimer !== null || mode() !== "indexer") return;
  metricsTimer = setTimeout(() => {
    metricsTimer = null;
    void fetchNetworkMetrics()
      .then((m) => {
        setNetworkInfo(m.networkInfo);
        setLastBlockHeight(m.lastBlockHeight);
      })
      .catch(() => {
        // Keep existing metrics silently on transient blip.
      });
  }, 450);
}

let loadSeq = 0;
export async function refreshAll(hardReset = false): Promise<void> {
  const seq = ++loadSeq;
  if (hardReset) {
    setBlocks([]);
    setTransactions([]);
  }
  try {
    const data = await fetchOverview();
    if (seq !== loadSeq) return;
    setMode("indexer");
    setError(null);
    setNetworkInfo(data.networkInfo);
    setLastBlockHeight(data.lastBlockHeight);
    mergeIncomingBlocks(data.blocks, blocks().length === 0 || hardReset);
    mergeIncomingTxs(data.transactions, transactions().length === 0 || hardReset);
    setRefreshSeq((n) => n + 1);
  } catch (err) {
    if (seq !== loadSeq) return;
    if (err instanceof IndexerUnavailableError) {
      setMode("rest");
      setError(null);
      const info = await fetchRestNodeInfo();
      if (seq !== loadSeq) return;
      if (info) {
        setRestInfo(info);
        setLastBlockHeight(info.cutHeight);
        const restBlocks = await fetchRestRecentBlocks(info, { window: 6 });
        if (seq !== loadSeq) return;
        mergeIncomingBlocks(restBlocks, blocks().length === 0 || hardReset);
      } else {
        setError("Unable to reach Chainweb node on /graphql or /info.");
      }
      setRefreshSeq((n) => n + 1);
    } else {
      // Fall back to REST probe if /graphql failed completely on initial load
      if (mode() === "connecting") {
        const info = await fetchRestNodeInfo();
        if (seq !== loadSeq) return;
        if (info) {
          setMode("rest");
          setRestInfo(info);
          setLastBlockHeight(info.cutHeight);
          const restBlocks = await fetchRestRecentBlocks(info, { window: 6 });
          if (seq !== loadSeq) return;
          mergeIncomingBlocks(restBlocks, true);
          setError(null);
          return;
        }
      }
      setError(err instanceof Error ? err.message : String(err));
    }
  } finally {
    if (seq === loadSeq) setLoading(false);
  }
}

export function activeChains(): readonly string[] {
  const net = networkInfo();
  if (net && net.nodeChains.length > 0) {
    return [...net.nodeChains].sort((a, b) => Number(a) - Number(b));
  }
  const rest = restInfo();
  if (rest && rest.chains.length > 0) return rest.chains;
  const dev = devInfo();
  if (dev && dev.chains.length > 0) {
    return [...dev.chains].sort((a, b) => a - b).map(String);
  }
  return [];
}

export function activeNetworkId(): string {
  return (
    networkInfo()?.networkId ??
    restInfo()?.networkId ??
    devInfo()?.networkId ??
    "development"
  );
}

/**
 * Unified read-only Pact evaluation that works in BOTH Indexer (`pactQuery`)
 * and REST-only (`/pact/api/v1/local`) modes.
 */
export async function runPactRead(
  chainId: string,
  code: string,
): Promise<{ status: string; result: unknown; error: string | null }> {
  if (mode() === "indexer") {
    try {
      return await runPactQuery(chainId, code);
    } catch {
      // Fallback to /local if GraphQL pactQuery had no chain state
    }
  }
  return runRestLocal(activeNetworkId(), chainId, code);
}

/**
 * Subscribes to live status transitions (`pending` -> `mined`) for a single
 * transaction via `graphql-transport-ws` when the indexer is active.
 */
export function subscribeTxLive(
  requestKey: string,
  onUpdate: (detail: TxDetail) => void,
): () => void {
  if (mode() !== "indexer") return () => {};
  return wsClient.subscribe<{ transaction: RawTxDetail | null }>(
    `
      subscription TxLive($rk: String!) {
        transaction(requestKey: $rk) { ${TX_DETAIL_FIELDS} }
      }
    `,
    { rk: requestKey },
    {
      onNext: (data) => {
        if (data.transaction) {
          onUpdate(mapTxDetail(data.transaction));
        }
      },
    },
  );
}

/**
 * Initializes reactive clocks, live WebSocket / SSE subscriptions, fallback
 * polling, and devnet SSE monitoring inside the root component scope.
 */
export function useExplorerStore(): void {
  // 1s shared relative-time clock
  const clockId = setInterval(() => {
    if (typeof document === "undefined" || document.visibilityState === "visible") {
      setNowMs(Date.now());
    }
  }, 1000);
  onCleanup(() => clearInterval(clockId));

  // Initial overview + devnet probe (once on load)
  void refreshAll(false);
  void probeDevInfo().then((info) => {
    if (info) setDevInfo(info);
  });

  // Devnet SSE notifications (`deployed`, `failed`, `reverted`)
  createEffect(
    () => devInfo(),
    (info) => {
      if (!info) return;
      const stop = subscribeDevEvents((ev: DevStreamEvent) => {
        if (ev.kind === "deployed") {
          const mods = ev.modules && ev.modules.length > 0 ? ev.modules.join(", ") : `rev #${ev.revision ?? ""}`;
          pushToast(`Deployed ${mods}`, "success");
          void refreshAll(false);
        } else if (ev.kind === "reverted") {
          pushToast(`Reverted devnet to snapshot #${ev.id ?? ""}`, "info");
          void refreshAll(true);
        } else if (ev.kind === "failed") {
          pushToast(`Deploy failed: ${ev.message ?? "see terminal"}`, "error");
        }
      });
      return stop;
    },
  );

  // Live push stream: GraphQL WS in indexer mode, SSE `/header/updates` in REST mode
  createEffect(
    () => ({ mode: mode(), live: live(), net: restInfo()?.networkId ?? null }),
    (cfg) => {
      if (!cfg.live) {
        wsClient.disconnect();
        return;
      }

      if (cfg.mode === "indexer") {
        const stopBlocks = wsClient.subscribe<{ newBlocks: RawBlockNode[] | null }>(
          `
            subscription LiveBlocks {
              newBlocks(quantity: 20) { ${BLOCK_SUMMARY_FIELDS} }
            }
          `,
          undefined,
          {
            onNext: (data) => {
              if (data.newBlocks && data.newBlocks.length > 0) {
                mergeIncomingBlocks(data.newBlocks.map(mapBlockSummary), false);
                scheduleMetricsRefresh();
              }
            },
          },
        );
        const stopTxs = wsClient.subscribe<{ transactions: RawTxNode[] | null }>(
          `
            subscription LiveTxs {
              transactions(quantity: 20) { ${TX_SUMMARY_FIELDS} }
            }
          `,
          undefined,
          {
            onNext: (data) => {
              if (data.transactions && data.transactions.length > 0) {
                mergeIncomingTxs(data.transactions.map(mapTxSummary), false);
                scheduleMetricsRefresh();
              }
            },
          },
        );
        return () => {
          stopBlocks();
          stopTxs();
        };
      }

      if (cfg.mode === "rest" && cfg.net) {
        let sseFailed = false;
        const stopSse = subscribeRestHeaderUpdates(
          cfg.net,
          (blk) => {
            mergeIncomingBlocks([blk], false);
          },
          () => {
            sseFailed = true;
          },
        );
        const pollId = setInterval(() => {
          if (sseFailed && document.visibilityState === "visible") {
            void refreshAll(false);
          }
        }, 4000);
        return () => {
          stopSse();
          clearInterval(pollId);
        };
      }
      return undefined;
    },
  );

  // Automatic polling fallback ONLY when WS fails (`wsStatus === "fallback"`)
  createEffect(
    () => ({ mode: mode(), live: live(), ws: wsStatus() }),
    (cfg) => {
      if (cfg.mode !== "indexer" || !cfg.live || cfg.ws !== "fallback") return;
      const id = setInterval(() => {
        if (document.visibilityState === "visible") {
          void refreshAll(false);
        }
      }, 3500);
      return () => clearInterval(id);
    },
  );
}

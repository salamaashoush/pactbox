import { For, Show, createEffect, createSignal } from "@barqjs/core";

import { fetchBlocks } from "../api/graphql.ts";
import { fetchRestRecentBlocks } from "../api/rest.ts";
import type { BlockSummary } from "../api/types.ts";
import {
  BlockLink,
  Card,
  ChainBadge,
  EmptyState,
  RelativeTime,
  SkeletonRows,
} from "../components/ui.tsx";
import { formatKda, formatNumber, shortHash } from "../lib/format.ts";
import { navigate } from "../router.ts";
import { reconcileSnapshot } from "../state/reconcile.ts";
import { activeChains, mode, refreshSeq, restInfo } from "../state/store.ts";

export function BlocksView(props: {
  readonly chain: string | null;
  readonly height: number | null;
}) {
  const [items, setItems] = createSignal<readonly BlockSummary[]>([]);
  const [total, setTotal] = createSignal(0);
  const [hasNext, setHasNext] = createSignal(false);
  const [cursor, setCursor] = createSignal<string | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [loadingMore, setLoadingMore] = createSignal(false);
  const [err, setErr] = createSignal<string | null>(null);
  const [heightInput, setHeightInput] = createSignal(props.height !== null ? String(props.height) : "");

  createEffect(
    () => props.height,
    (h) => {
      setHeightInput(h !== null ? String(h) : "");
    },
  );

  let reqSeq = 0;
  createEffect(
    () => ({
      chain: props.chain,
      height: props.height,
      m: mode(),
      seq: refreshSeq(),
      rest: restInfo(),
    }),
    (cfg) => {
      const mySeq = ++reqSeq;
      if (items().length === 0) setLoading(true);
      setErr(null);

      if (cfg.m === "rest") {
        if (!cfg.rest) return;
        void fetchRestRecentBlocks(cfg.rest, {
          chainId: cfg.chain,
          height: cfg.height,
          window: cfg.chain ? 20 : 6,
        })
          .then((list) => {
            if (mySeq !== reqSeq) return;
            const rec = reconcileSnapshot(items(), list, (b) => b.hash, { seed: true });
            setItems(rec.items);
            setTotal(rec.items.length);
            setHasNext(false);
            setCursor(null);
          })
          .catch((e) => {
            if (mySeq === reqSeq) setErr(e instanceof Error ? e.message : String(e));
          })
          .finally(() => {
            if (mySeq === reqSeq) setLoading(false);
          });
        return;
      }

      if (cfg.m !== "indexer") return;

      void fetchBlocks({ chainId: cfg.chain, height: cfg.height, first: 25 })
        .then((page) => {
          if (mySeq !== reqSeq) return;
          const rec = reconcileSnapshot(items(), page.items, (b) => b.hash, { seed: true });
          setItems(rec.items);
          setTotal(page.totalCount);
          setHasNext(page.hasNextPage);
          setCursor(page.endCursor);
        })
        .catch((e) => {
          if (mySeq === reqSeq) setErr(e instanceof Error ? e.message : String(e));
        })
        .finally(() => {
          if (mySeq === reqSeq) setLoading(false);
        });
    },
  );

  const loadMore = async () => {
    const nextCursor = cursor();
    if (!nextCursor || loadingMore() || mode() !== "indexer") return;
    setLoadingMore(true);
    try {
      const page = await fetchBlocks({
        chainId: props.chain,
        height: props.height,
        after: nextCursor,
        first: 25,
      });
      setItems((prev) => [...prev, ...page.items]);
      setHasNext(page.hasNextPage);
      setCursor(page.endCursor);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setLoadingMore(false);
    }
  };

  const applyHeight = (e: Event) => {
    e.preventDefault();
    const trimmed = heightInput().trim();
    const parsed = trimmed !== "" && /^\d+$/.test(trimmed) ? Number(trimmed) : null;
    navigate({ kind: "blocks", chain: props.chain, height: parsed });
  };

  return (
    <Card
      title={
        <span class="row-inline">
          <span>Blocks</span>
          <Show when={total() > 0}>
            <span class="badge num">{formatNumber(total())}</span>
          </Show>
        </span>
      }
      flush
    >
      {/* Filters */}
      <div class="filter-bar">
        <div class="pill-bar" role="group" aria-label="Filter by chain">
          <button
            type="button"
            class={props.chain === null ? "pill active" : "pill"}
            onClick={() => navigate({ kind: "blocks", chain: null, height: props.height })}
          >
            All chains
          </button>
          <For each={activeChains()}>
            {(cid) => (
              <button
                type="button"
                class={props.chain === cid ? "pill active" : "pill"}
                onClick={() => navigate({ kind: "blocks", chain: cid, height: props.height })}
              >
                {`C${cid}`}
              </button>
            )}
          </For>
        </div>

        <form class="row-inline" style="margin-left:auto" onSubmit={applyHeight}>
          <input
            class="input num"
            style="width:130px"
            type="text"
            inputMode="numeric"
            placeholder="Jump height…"
            aria-label="Filter by block height"
            value={heightInput()}
            onInput={(e: Event) => setHeightInput((e.currentTarget as HTMLInputElement).value)}
          />
          <button type="submit" class="btn btn-sm btn-primary">
            Go
          </button>
          <Show when={props.height !== null || props.chain !== null}>
            <button
              type="button"
              class="btn btn-sm btn-ghost"
              onClick={() => navigate({ kind: "blocks", chain: null, height: null })}
            >
              Reset
            </button>
          </Show>
        </form>
      </div>

      <Show when={err() !== null}>
        <div style="padding:0.85rem 1rem">
          <div class="exp-banner danger">{err()}</div>
        </div>
      </Show>

      <Show when={!loading() || items().length > 0} fallback={<SkeletonRows count={8} />}>
        <Show
          when={items().length > 0}
          fallback={<EmptyState message="No blocks match the current filters." />}
        >
          <div class="table-wrap">
            <table class="exp-table">
              <thead>
                <tr>
                  <th>Height</th>
                  <th>Chain</th>
                  <th>Block Hash</th>
                  <th>Payload Hash</th>
                  <th class="right">Txs</th>
                  <th class="right">Gas (KDA)</th>
                  <th class="right">Age</th>
                </tr>
              </thead>
              <tbody>
                <For each={items()}>
                  {(b) => (
                    <tr>
                      <td>
                        <BlockLink hash={b.hash} height={b.height} />
                      </td>
                      <td>
                        <ChainBadge chainId={b.chainId} />
                      </td>
                      <td class="mono subtle">{shortHash(b.hash, 12, 8)}</td>
                      <td class="mono subtle">{shortHash(b.payloadHash, 10, 6)}</td>
                      <td class="right num">
                        <span class={b.txCount > 0 ? "badge badge-emerald" : "subtle"}>
                          {b.txCount}
                        </span>
                      </td>
                      <td class="right num subtle">{formatKda(b.totalGasUsedInKda, 6)}</td>
                      <td class="right">
                        <RelativeTime iso={b.creationTime} />
                      </td>
                    </tr>
                  )}
                </For>
              </tbody>
            </table>
          </div>
          <Show when={hasNext()}>
            <div style="padding:0.85rem;text-align:center;border-top:1px solid var(--kda-border)">
              <button
                type="button"
                class="btn"
                disabled={loadingMore()}
                onClick={() => void loadMore()}
              >
                {loadingMore() ? "Loading…" : "Load more blocks"}
              </button>
            </div>
          </Show>
        </Show>
      </Show>
    </Card>
  );
}

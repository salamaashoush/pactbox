import { For, Show, createEffect, createSignal, untrack } from "@barqjs/core";
import { Box } from "@barqjs/lucide/icons/box";

import {
  fetchBlocks,
  formatKda,
  formatNumber,
  relativeTime,
  shortHash,
  type BlockSummary,
} from "../api.ts";
import { BlockLink, ChainBadge, ErrorBanner, Link } from "../components/ui.tsx";
import { navigate } from "../router.ts";

export function BlocksView(props: {
  readonly chain: string | null;
  readonly height: number | null;
  readonly chains: readonly string[];
  readonly tick: number;
}) {
  const [items, setItems] = createSignal<readonly BlockSummary[]>([]);
  const [totalCount, setTotalCount] = createSignal(0);
  const [hasNext, setHasNext] = createSignal(false);
  const [endCursor, setEndCursor] = createSignal<string | null>(null);
  const [cursors, setCursors] = createSignal<(string | null)[]>([null]);
  const [pageIdx, setPageIdx] = createSignal(0);
  const [loading, setLoading] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);
  const [heightInput, setHeightInput] = createSignal(props.height !== null ? String(props.height) : "");

  let reqSeq = 0;

  createEffect(
    () => [props.chain, props.height] as const,
    ([, h]) => {
      setHeightInput(h !== null ? String(h) : "");
      setCursors([null]);
      setPageIdx(0);
    },
  );

  createEffect(
    () => [props.chain, props.height, pageIdx(), props.tick] as const,
    ([ch, h, idx]) => {
      const after = untrack(cursors)[idx] ?? null;
      const seq = ++reqSeq;
      setLoading(true);
      setError(null);
      void fetchBlocks({ chainId: ch, height: h, after, first: 25 })
        .then((res) => {
          if (seq !== reqSeq) return;
          setItems(res.items);
          setTotalCount(res.totalCount);
          setHasNext(res.hasNextPage);
          setEndCursor(res.endCursor);
        })
        .catch((err) => {
          if (seq !== reqSeq) return;
          setError(err instanceof Error ? err.message : String(err));
        })
        .finally(() => {
          if (seq === reqSeq) setLoading(false);
        });
    },
  );

  const applyHeight = (e: Event) => {
    e.preventDefault();
    const trimmed = heightInput().trim();
    const parsed = trimmed && /^\d+$/.test(trimmed) ? Number(trimmed) : null;
    navigate({ kind: "blocks", chain: props.chain, height: parsed });
  };

  return (
    <div class="exp-stack">
      <div class="exp-page-head">
        <div>
          <h1 class="exp-title">
            <Box size={20} />
            Blocks
            <Show when={props.chain !== null}>
              <span class="exp-chain-pill">Chain {props.chain}</span>
            </Show>
            <Show when={props.height !== null}>
              <span class="exp-badge info">Height #{props.height}</span>
            </Show>
          </h1>
          <p class="exp-subtitle">{`${formatNumber(totalCount())} indexed blocks`}</p>
        </div>

        <form class="exp-filters" onSubmit={applyHeight}>
          <select
            class="exp-select"
            aria-label="Filter by chain"
            value={props.chain ?? ""}
            onChange={(e: Event) => {
              const val = (e.currentTarget as HTMLSelectElement).value || null;
              navigate({ kind: "blocks", chain: val, height: props.height });
            }}
          >
            <option value="">All chains</option>
            <For each={props.chains}>{(c) => <option value={c}>Chain {c}</option>}</For>
          </select>

          <input
            class="exp-input"
            type="text"
            inputMode="numeric"
            placeholder="Height…"
            style="width: 110px"
            value={heightInput()}
            onInput={(e: Event) => setHeightInput((e.currentTarget as HTMLInputElement).value)}
          />
          <button type="submit" class="exp-btn">
            Filter
          </button>
          <Show when={props.chain !== null || props.height !== null}>
            <button
              type="button"
              class="exp-btn"
              onClick={() => navigate({ kind: "blocks", chain: null, height: null })}
            >
              Clear
            </button>
          </Show>
        </form>
      </div>

      <Show when={error() !== null}>
        <ErrorBanner title="Failed to load blocks" detail={error() ?? ""} />
      </Show>

      <div class="exp-card">
        <Show
          when={items().length > 0}
          fallback={
            <div class="exp-empty">{loading() ? "Loading blocks…" : "No matching blocks found."}</div>
          }
        >
          <div class="exp-table-wrap">
            <table class="exp-table">
              <thead>
                <tr>
                  <th>Height</th>
                  <th>Chain</th>
                  <th>Block Hash</th>
                  <th>Transactions</th>
                  <th>Gas Used</th>
                  <th>Age</th>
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
                      <td>
                        <Link to={{ kind: "block", hash: b.hash }} class="exp-link exp-mono" title={b.hash}>
                          {shortHash(b.hash, 12, 10)}
                        </Link>
                      </td>
                      <td>
                        <span class={b.txCount > 0 ? "exp-badge info" : "exp-badge neutral"}>
                          {b.txCount} {b.txCount === 1 ? "tx" : "txs"}
                        </span>
                      </td>
                      <td class="exp-mono" style="color: var(--exp-text-muted)">
                        {formatKda(b.totalGasUsedInKda, 6)} KDA
                      </td>
                      <td style="color: var(--exp-text-muted); white-space: nowrap">
                        {relativeTime(b.creationTime)}
                      </td>
                    </tr>
                  )}
                </For>
              </tbody>
            </table>
          </div>
          <div class="exp-pager">
            <span style="font-size: 12.5px; color: var(--exp-text-muted)">Page {pageIdx() + 1}</span>
            <div class="exp-inline">
              <button
                type="button"
                class="exp-btn"
                disabled={pageIdx() === 0}
                onClick={() => setPageIdx(Math.max(0, pageIdx() - 1))}
              >
                Previous
              </button>
              <button
                type="button"
                class="exp-btn"
                disabled={!hasNext() || !endCursor()}
                onClick={() => {
                  const next = endCursor();
                  if (!next) return;
                  const list = cursors().slice(0, pageIdx() + 1);
                  list.push(next);
                  setCursors(list);
                  setPageIdx(pageIdx() + 1);
                }}
              >
                Next
              </button>
            </div>
          </div>
        </Show>
      </div>
    </div>
  );
}

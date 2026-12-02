import { For, Show, createEffect, createSignal, untrack } from "@barqjs/core";
import { Zap } from "@barqjs/lucide/icons/zap";

import { fetchEvents, formatNumber, relativeTime, type EventItem } from "../api.ts";
import { BlockLink, ChainBadge, ErrorBanner, TxLink } from "../components/ui.tsx";
import { navigate } from "../router.ts";

export function EventsView(props: {
  readonly name: string | null;
  readonly chain: string | null;
  readonly chains: readonly string[];
  readonly tick: number;
}) {
  const [items, setItems] = createSignal<readonly EventItem[]>([]);
  const [totalCount, setTotalCount] = createSignal(0);
  const [hasNext, setHasNext] = createSignal(false);
  const [endCursor, setEndCursor] = createSignal<string | null>(null);
  const [cursors, setCursors] = createSignal<(string | null)[]>([null]);
  const [pageIdx, setPageIdx] = createSignal(0);
  const [loading, setLoading] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);
  const [nameInput, setNameInput] = createSignal(props.name ?? "");

  let reqSeq = 0;

  createEffect(
    () => [props.name, props.chain] as const,
    ([n]) => {
      setNameInput(n ?? "");
      setCursors([null]);
      setPageIdx(0);
    },
  );

  createEffect(
    () => [props.name, props.chain, pageIdx(), props.tick] as const,
    ([raw, ch, idx]) => {
      const rawName = raw?.trim() || null;
      const after = untrack(cursors)[idx] ?? null;
      const seq = ++reqSeq;
      setLoading(true);
      setError(null);

      const isQualified = Boolean(rawName && /\.[A-Z_][A-Z0-9_-]*$/.test(rawName));
      void fetchEvents({
        qualifiedEventName: isQualified ? rawName : null,
        moduleName: isQualified ? null : rawName,
        chainId: ch,
        after,
        first: 30,
      })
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

  const applyFilter = (e: Event) => {
    e.preventDefault();
    navigate({ kind: "events", name: nameInput().trim() || null, chain: props.chain });
  };

  return (
    <div class="exp-stack">
      <div class="exp-page-head">
        <div>
          <h1 class="exp-title">
            <Zap size={20} />
            Events
            <Show when={props.name !== null}>
              <span class="exp-badge info exp-mono">{props.name}</span>
            </Show>
            <Show when={props.chain !== null}>
              <span class="exp-chain-pill">Chain {props.chain}</span>
            </Show>
          </h1>
          <p class="exp-subtitle">{`${formatNumber(totalCount())} indexed events`}</p>
        </div>

        <form class="exp-filters" onSubmit={applyFilter}>
          <select
            class="exp-select"
            aria-label="Filter by chain"
            value={props.chain ?? ""}
            onChange={(e: Event) => {
              const val = (e.currentTarget as HTMLSelectElement).value || null;
              navigate({ kind: "events", name: props.name, chain: val });
            }}
          >
            <option value="">All chains</option>
            <For each={props.chains}>{(c) => <option value={c}>Chain {c}</option>}</For>
          </select>

          <input
            class="exp-input"
            type="text"
            placeholder="Event (e.g. coin.TRANSFER or coin)…"
            style="width: 240px"
            value={nameInput()}
            onInput={(e: Event) => setNameInput((e.currentTarget as HTMLInputElement).value)}
          />
          <button type="submit" class="exp-btn">
            Filter
          </button>
          <Show when={props.name !== null || props.chain !== null}>
            <button
              type="button"
              class="exp-btn"
              onClick={() => navigate({ kind: "events", name: null, chain: null })}
            >
              Clear
            </button>
          </Show>
        </form>
      </div>

      <Show when={error() !== null}>
        <ErrorBanner title="Failed to load events" detail={error() ?? ""} />
      </Show>

      <div class="exp-card">
        <Show
          when={items().length > 0}
          fallback={
            <div class="exp-empty">{loading() ? "Loading events…" : "No matching events found."}</div>
          }
        >
          <div class="exp-table-wrap">
            <table class="exp-table">
              <thead>
                <tr>
                  <th>Event</th>
                  <th>Ch</th>
                  <th>Block</th>
                  <th>Parameters</th>
                  <th>Request Key</th>
                  <th>Age</th>
                </tr>
              </thead>
              <tbody>
                <For each={items()}>
                  {(ev) => (
                    <tr>
                      <td class="exp-mono" style="font-weight: 600; white-space: nowrap">
                        {ev.qualifiedName}
                      </td>
                      <td>
                        <ChainBadge chainId={ev.chainId} />
                      </td>
                      <td>
                        {ev.blockHash ? (
                          <BlockLink hash={ev.blockHash} height={ev.height} />
                        ) : (
                          <span class="exp-mono">#{ev.height}</span>
                        )}
                      </td>
                      <td class="exp-mono" style="color: var(--exp-text-muted); max-width: 420px; word-break: break-all">
                        {ev.parameterText}
                      </td>
                      <td>
                        <TxLink requestKey={ev.requestKey} />
                      </td>
                      <td style="color: var(--exp-text-muted); white-space: nowrap">
                        {ev.creationTime ? relativeTime(ev.creationTime) : "—"}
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

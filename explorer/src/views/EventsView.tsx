import { For, Show, createEffect, createSignal } from "@barqjs/core";

import { fetchEvents } from "../api/graphql.ts";
import type { EventItem } from "../api/types.ts";
import {
  AccountLink,
  BlockLink,
  Card,
  ChainBadge,
  EmptyState,
  RelativeTime,
  SkeletonRows,
  TxLink,
} from "../components/ui.tsx";
import { formatNumber, looksLikeAccountParam, parseEventParams } from "../lib/format.ts";
import { navigate } from "../router.ts";
import { activeChains, mode, refreshSeq } from "../state/store.ts";

const QUICK_EVENTS = [
  "coin.TRANSFER",
  "coin.TRANSFER_XCHAIN",
  "coin.TRANSFER_XCHAIN_RECD",
  "coin.ROTATE",
] as const;

export function EventsView(props: {
  readonly name: string | null;
  readonly module: string | null;
  readonly chain: string | null;
  readonly params: string | null;
}) {
  const [items, setItems] = createSignal<readonly EventItem[]>([]);
  const [total, setTotal] = createSignal(0);
  const [hasNext, setHasNext] = createSignal(false);
  const [cursor, setCursor] = createSignal<string | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [loadingMore, setLoadingMore] = createSignal(false);
  const [err, setErr] = createSignal<string | null>(null);

  const [nameInput, setNameInput] = createSignal(props.name ?? "");
  const [moduleInput, setModuleInput] = createSignal(props.module ?? "");
  const [paramsInput, setParamsInput] = createSignal(props.params ?? "");

  createEffect(
    () => ({ n: props.name, m: props.module, p: props.params }),
    (v) => {
      setNameInput(v.n ?? "");
      setModuleInput(v.m ?? "");
      setParamsInput(v.p ?? "");
    },
  );

  let reqSeq = 0;
  createEffect(
    () => ({
      name: props.name,
      module: props.module,
      chain: props.chain,
      params: props.params,
      m: mode(),
      seq: refreshSeq(),
    }),
    (cfg) => {
      if (cfg.m !== "indexer") {
        setLoading(false);
        return;
      }
      const mySeq = ++reqSeq;
      if (items().length === 0) setLoading(true);
      setErr(null);

      void fetchEvents({
        qualifiedEventName: cfg.name,
        moduleName: cfg.name ? null : cfg.module,
        chainId: cfg.chain,
        parametersFilter: cfg.params,
        first: 30,
      })
        .then((page) => {
          if (mySeq !== reqSeq) return;
          setItems(page.items);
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

  const applyFilters = (e: Event) => {
    e.preventDefault();
    navigate({
      kind: "events",
      name: nameInput().trim() || null,
      module: nameInput().trim() ? null : moduleInput().trim() || null,
      chain: props.chain,
      params: paramsInput().trim() || null,
    });
  };

  const loadMore = async () => {
    const nextCursor = cursor();
    if (!nextCursor || loadingMore()) return;
    setLoadingMore(true);
    try {
      const page = await fetchEvents({
        qualifiedEventName: props.name,
        moduleName: props.name ? null : props.module,
        chainId: props.chain,
        parametersFilter: props.params,
        after: nextCursor,
        first: 30,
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

  return (
    <Card
      title={
        <span class="row-inline">
          <span>Events</span>
          <Show when={total() > 0}>
            <span class="badge num">{formatNumber(total())}</span>
          </Show>
        </span>
      }
      flush
    >
      <Show
        when={mode() !== "rest"}
        fallback={
          <EmptyState
            message="Global event filtering requires the GraphQL indexer."
            hint="Inspect individual Blocks to view events emitted in each block's payload outputs."
          />
        }
      >
        <div class="filter-bar">
          <div class="pill-bar">
            <For each={QUICK_EVENTS}>
              {(evName) => (
                <button
                  type="button"
                  class={props.name === evName ? "pill active" : "pill"}
                  onClick={() =>
                    navigate({
                      kind: "events",
                      name: props.name === evName ? null : evName,
                      module: null,
                      chain: props.chain,
                      params: props.params,
                    })
                  }
                >
                  {evName}
                </button>
              )}
            </For>
          </div>
        </div>

        <div class="filter-bar" style="padding-top:0.5rem">
          <form class="row-inline" style="flex:1;flex-wrap:wrap" onSubmit={applyFilters}>
            <input
              class="input mono"
              style="width:185px"
              type="text"
              placeholder="Qualified (coin.TRANSFER)"
              value={nameInput()}
              onInput={(e: Event) => setNameInput((e.currentTarget as HTMLInputElement).value)}
            />
            <input
              class="input mono"
              style="width:140px"
              type="text"
              placeholder="Module (coin)"
              value={moduleInput()}
              onInput={(e: Event) => setModuleInput((e.currentTarget as HTMLInputElement).value)}
            />
            <select
              class="select"
              aria-label="Chain filter"
              value={props.chain ?? ""}
              onChange={(e: Event) => {
                const v = (e.currentTarget as HTMLSelectElement).value || null;
                navigate({
                  kind: "events",
                  name: props.name,
                  module: props.module,
                  chain: v,
                  params: props.params,
                });
              }}
            >
              <option value="">All chains</option>
              <For each={activeChains()}>
                {(cid) => <option value={cid}>{`Chain ${cid}`}</option>}
              </For>
            </select>
            <input
              class="input mono"
              style="flex:1;min-width:190px"
              type="text"
              placeholder='Params filter JSON e.g. {"array_contains":["sender00"]}'
              value={paramsInput()}
              onInput={(e: Event) => setParamsInput((e.currentTarget as HTMLInputElement).value)}
            />
            <button type="submit" class="btn btn-sm btn-primary">
              Apply
            </button>
            <Show when={props.name !== null || props.module !== null || props.chain !== null || props.params !== null}>
              <button
                type="button"
                class="btn btn-sm btn-ghost"
                onClick={() =>
                  navigate({ kind: "events", name: null, module: null, chain: null, params: null })
                }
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
            fallback={<EmptyState message="No events match the current filters." />}
          >
            <div class="table-wrap">
              <table class="exp-table">
                <thead>
                  <tr>
                    <th>Event</th>
                    <th>Chain</th>
                    <th>Block</th>
                    <th>Request Key</th>
                    <th>Decoded Parameters</th>
                    <th class="right">Age</th>
                  </tr>
                </thead>
                <tbody>
                  <For each={items()}>
                    {(ev) => (
                      <tr>
                        <td class="mono" style="font-weight:600;color:var(--kda-emerald);white-space:nowrap">
                          {ev.qualifiedName}
                        </td>
                        <td>
                          <ChainBadge chainId={ev.chainId} />
                        </td>
                        <td>
                          <Show
                            when={ev.blockHash !== undefined}
                            fallback={<span class="num subtle">{`#${ev.height}`}</span>}
                          >
                            <BlockLink hash={ev.blockHash!} height={ev.height} />
                          </Show>
                        </td>
                        <td>
                          <TxLink requestKey={ev.requestKey} />
                        </td>
                        <td>
                          <div class="pill-bar">
                            <For each={parseEventParams(ev.parameterText)}>
                              {(param) => (
                                <Show
                                  when={looksLikeAccountParam(param)}
                                  fallback={<span class="badge mono">{JSON.stringify(param)}</span>}
                                >
                                  <AccountLink account={String(param)} />
                                </Show>
                              )}
                            </For>
                          </div>
                        </td>
                        <td class="right">
                          <Show when={ev.creationTime !== undefined} fallback={<span class="subtle">—</span>}>
                            <RelativeTime iso={ev.creationTime!} />
                          </Show>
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
                  {loadingMore() ? "Loading…" : "Load more events"}
                </button>
              </div>
            </Show>
          </Show>
        </Show>
      </Show>
    </Card>
  );
}

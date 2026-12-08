import { For, Show, createEffect, createSignal } from "@barqjs/core";

import { fetchTransactions } from "../api/graphql.ts";
import type { TxSummary } from "../api/types.ts";
import {
  AccountLink,
  BlockLink,
  Card,
  ChainBadge,
  EmptyState,
  RelativeTime,
  SkeletonRows,
  StatusBadge,
  TxLink,
} from "../components/ui.tsx";
import { formatNumber } from "../lib/format.ts";
import { navigate } from "../router.ts";
import { reconcileSnapshot } from "../state/reconcile.ts";
import { activeChains, mode, refreshSeq } from "../state/store.ts";

export function TransactionsView(props: {
  readonly chain: string | null;
  readonly account: string | null;
  readonly q: string | null;
}) {
  const [items, setItems] = createSignal<readonly TxSummary[]>([]);
  const [total, setTotal] = createSignal(0);
  const [hasNext, setHasNext] = createSignal(false);
  const [cursor, setCursor] = createSignal<string | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [loadingMore, setLoadingMore] = createSignal(false);
  const [err, setErr] = createSignal<string | null>(null);

  const [senderInput, setSenderInput] = createSignal(props.account ?? "");
  const [codeInput, setCodeInput] = createSignal(props.q ?? "");

  createEffect(
    () => ({ acc: props.account, q: props.q }),
    (v) => {
      setSenderInput(v.acc ?? "");
      setCodeInput(v.q ?? "");
    },
  );

  let reqSeq = 0;
  createEffect(
    () => ({
      chain: props.chain,
      account: props.account,
      q: props.q,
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

      void fetchTransactions({
        chainId: cfg.chain,
        accountName: cfg.account,
        codeSearch: cfg.q,
        first: 25,
      })
        .then((page) => {
          if (mySeq !== reqSeq) return;
          const rec = reconcileSnapshot(items(), page.items, (t) => t.hash, { seed: true });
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

  const applyFilters = (e: Event) => {
    e.preventDefault();
    navigate({
      kind: "txs",
      chain: props.chain,
      account: senderInput().trim() || null,
      q: codeInput().trim() || null,
    });
  };

  const loadMore = async () => {
    const nextCursor = cursor();
    if (!nextCursor || loadingMore()) return;
    setLoadingMore(true);
    try {
      const page = await fetchTransactions({
        chainId: props.chain,
        accountName: props.account,
        codeSearch: props.q,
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

  return (
    <Card
      title={
        <span class="row-inline">
          <span>Transactions</span>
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
            message="Global transaction search requires the GraphQL indexer."
            hint="Start your node with --indexer <db> or browse Blocks to inspect individual block payloads."
          />
        }
      >
        <div class="filter-bar">
          <div class="pill-bar">
            <button
              type="button"
              class={props.chain === null ? "pill active" : "pill"}
              onClick={() => navigate({ kind: "txs", chain: null, account: props.account, q: props.q })}
            >
              All
            </button>
            <For each={activeChains()}>
              {(cid) => (
                <button
                  type="button"
                  class={props.chain === cid ? "pill active" : "pill"}
                  onClick={() => navigate({ kind: "txs", chain: cid, account: props.account, q: props.q })}
                >
                  {`C${cid}`}
                </button>
              )}
            </For>
          </div>

          <form class="row-inline" style="margin-left:auto" onSubmit={applyFilters}>
            <input
              class="input"
              style="width:175px"
              type="text"
              placeholder="Sender (k:…)"
              value={senderInput()}
              onInput={(e: Event) => setSenderInput((e.currentTarget as HTMLInputElement).value)}
            />
            <input
              class="input"
              style="width:185px"
              type="text"
              placeholder="Search Pact code…"
              value={codeInput()}
              onInput={(e: Event) => setCodeInput((e.currentTarget as HTMLInputElement).value)}
            />
            <button type="submit" class="btn btn-sm btn-primary">
              Filter
            </button>
            <Show when={props.chain !== null || props.account !== null || props.q !== null}>
              <button
                type="button"
                class="btn btn-sm btn-ghost"
                onClick={() => navigate({ kind: "txs", chain: null, account: null, q: null })}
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
            fallback={<EmptyState message="No transactions match the current filters." />}
          >
            <div class="table-wrap">
              <table class="exp-table">
                <thead>
                  <tr>
                    <th>Request Key</th>
                    <th>Status</th>
                    <th>Kind</th>
                    <th>Chain</th>
                    <th>Block</th>
                    <th>Sender</th>
                    <th>Pact Preview</th>
                    <th class="right">Gas</th>
                    <th class="right">Age</th>
                  </tr>
                </thead>
                <tbody>
                  <For each={items()}>
                    {(tx) => (
                      <tr>
                        <td>
                          <TxLink requestKey={tx.hash} />
                        </td>
                        <td>
                          <StatusBadge status={tx.status} />
                        </td>
                        <td>
                          <span class={tx.kind === "cont" ? "badge badge-cyan" : "badge"}>
                            {tx.kind}
                          </span>
                        </td>
                        <td>
                          <ChainBadge chainId={tx.chainId} />
                        </td>
                        <td>
                          <Show
                            when={tx.blockHash !== null}
                            fallback={
                              <span class="subtle num">
                                {tx.blockHeight !== null ? `#${tx.blockHeight}` : "Mempool"}
                              </span>
                            }
                          >
                            <BlockLink hash={tx.blockHash!} height={tx.blockHeight} />
                          </Show>
                        </td>
                        <td>
                          <AccountLink account={tx.sender} />
                        </td>
                        <td>
                          <div class="tx-code-preview" title={tx.codePreview}>
                            {tx.codePreview || "—"}
                          </div>
                        </td>
                        <td class="right num subtle">{formatNumber(tx.gas)}</td>
                        <td class="right">
                          <RelativeTime iso={tx.creationTime} />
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
                  {loadingMore() ? "Loading…" : "Load more transactions"}
                </button>
              </div>
            </Show>
          </Show>
        </Show>
      </Show>
    </Card>
  );
}

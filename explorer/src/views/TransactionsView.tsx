import { For, Show, createEffect, createSignal, untrack } from "@barqjs/core";
import { Activity } from "@barqjs/lucide/icons/activity";

import {
  fetchTransactions,
  formatNumber,
  relativeTime,
  txFeeKda,
  type TxSummary,
} from "../api.ts";
import {
  AccountLink,
  BlockLink,
  ChainBadge,
  ErrorBanner,
  StatusBadge,
  TxLink,
} from "../components/ui.tsx";
import { navigate } from "../router.ts";

export function TransactionsView(props: {
  readonly chain: string | null;
  readonly account: string | null;
  readonly q: string | null;
  readonly chains: readonly string[];
  readonly tick: number;
}) {
  const [items, setItems] = createSignal<readonly TxSummary[]>([]);
  const [totalCount, setTotalCount] = createSignal(0);
  const [hasNext, setHasNext] = createSignal(false);
  const [endCursor, setEndCursor] = createSignal<string | null>(null);
  const [cursors, setCursors] = createSignal<(string | null)[]>([null]);
  const [pageIdx, setPageIdx] = createSignal(0);
  const [loading, setLoading] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);
  const [codeInput, setCodeInput] = createSignal(props.q ?? "");
  const [accountInput, setAccountInput] = createSignal(props.account ?? "");

  let reqSeq = 0;

  createEffect(
    () => [props.chain, props.account, props.q] as const,
    ([, acc, q]) => {
      setCodeInput(q ?? "");
      setAccountInput(acc ?? "");
      setCursors([null]);
      setPageIdx(0);
    },
  );

  createEffect(
    () => [props.chain, props.account, props.q, pageIdx(), props.tick] as const,
    ([ch, acc, q, idx]) => {
      const after = untrack(cursors)[idx] ?? null;
      const seq = ++reqSeq;
      setLoading(true);
      setError(null);
      void fetchTransactions({ chainId: ch, accountName: acc, codeSearch: q, after, first: 25 })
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
    navigate({
      kind: "txs",
      chain: props.chain,
      account: accountInput().trim() || null,
      q: codeInput().trim() || null,
    });
  };

  return (
    <div class="exp-stack">
      <div class="exp-page-head">
        <div>
          <h1 class="exp-title">
            <Activity size={20} />
            Transactions
            <Show when={props.chain !== null}>
              <span class="exp-chain-pill">Chain {props.chain}</span>
            </Show>
            <Show when={props.q !== null}>
              <span class="exp-badge info">Code: {props.q}</span>
            </Show>
          </h1>
          <p class="exp-subtitle">
            {props.q
              ? `${formatNumber(items().length)} matching transactions`
              : `${formatNumber(totalCount())} indexed transactions`}
          </p>
        </div>

        <form class="exp-filters" onSubmit={applyFilter}>
          <select
            class="exp-select"
            aria-label="Filter by chain"
            value={props.chain ?? ""}
            onChange={(e: Event) => {
              const val = (e.currentTarget as HTMLSelectElement).value || null;
              navigate({ kind: "txs", chain: val, account: props.account, q: props.q });
            }}
          >
            <option value="">All chains</option>
            <For each={props.chains}>{(c) => <option value={c}>Chain {c}</option>}</For>
          </select>

          <input
            class="exp-input"
            type="text"
            placeholder="Sender account…"
            style="width: 170px"
            value={accountInput()}
            onInput={(e: Event) => setAccountInput((e.currentTarget as HTMLInputElement).value)}
          />

          <input
            class="exp-input"
            type="text"
            placeholder="Search Pact code…"
            style="width: 180px"
            value={codeInput()}
            onInput={(e: Event) => setCodeInput((e.currentTarget as HTMLInputElement).value)}
          />

          <button type="submit" class="exp-btn">
            Filter
          </button>
          <Show when={props.chain !== null || props.account !== null || props.q !== null}>
            <button
              type="button"
              class="exp-btn"
              onClick={() => navigate({ kind: "txs", chain: null, account: null, q: null })}
            >
              Clear
            </button>
          </Show>
        </form>
      </div>

      <Show when={error() !== null}>
        <ErrorBanner title="Failed to load transactions" detail={error() ?? ""} />
      </Show>

      <div class="exp-card">
        <Show
          when={items().length > 0}
          fallback={
            <div class="exp-empty">
              {loading() ? "Loading transactions…" : "No matching transactions found."}
            </div>
          }
        >
          <div class="exp-table-wrap">
            <table class="exp-table">
              <thead>
                <tr>
                  <th>Request Key</th>
                  <th>Chain</th>
                  <th>Status</th>
                  <th>Block</th>
                  <th>Sender</th>
                  <th>Pact Code</th>
                  <th>Gas / Fee</th>
                  <th>Age</th>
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
                        <ChainBadge chainId={tx.chainId} />
                      </td>
                      <td>
                        <StatusBadge status={tx.status} />
                      </td>
                      <td>
                        {tx.blockHash ? (
                          <BlockLink hash={tx.blockHash} height={tx.blockHeight} />
                        ) : tx.blockHeight !== null ? (
                          <span class="exp-mono">#{tx.blockHeight}</span>
                        ) : (
                          <span style="color: var(--exp-text-dim)">—</span>
                        )}
                      </td>
                      <td>
                        <AccountLink account={tx.sender} />
                      </td>
                      <td>
                        <span class="exp-code-preview exp-mono" title={tx.codePreview}>
                          {tx.codePreview || "—"}
                        </span>
                      </td>
                      <td class="exp-mono" style="white-space: nowrap">
                        <div>{formatNumber(tx.gas)}</div>
                        <div style="font-size: 11px; color: var(--exp-text-dim)">
                          {txFeeKda(tx.gas, tx.gasPrice)} KDA
                        </div>
                      </td>
                      <td style="color: var(--exp-text-muted); white-space: nowrap">
                        {relativeTime(tx.creationTime)}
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

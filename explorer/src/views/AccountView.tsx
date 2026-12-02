import { For, Show, createEffect, createSignal } from "@barqjs/core";
import { Shield } from "@barqjs/lucide/icons/shield";

import {
  fetchAccountDetail,
  formatKda,
  formatNumber,
  relativeTime,
  shortHash,
  type AccountDetail,
} from "../api.ts";
import {
  AccountLink,
  ChainBadge,
  CopyButton,
  ErrorBanner,
  StatusBadge,
  TxLink,
} from "../components/ui.tsx";

export function AccountView(props: { readonly accountName: string }) {
  const [detail, setDetail] = createSignal<AccountDetail | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);
  const [tab, setTab] = createSignal<"chains" | "transfers" | "txs">("chains");

  let reqSeq = 0;

  createEffect(
    () => props.accountName,
    (acc) => {
      const seq = ++reqSeq;
      setLoading(true);
      setError(null);
      void fetchAccountDetail(acc)
        .then((res) => {
          if (seq !== reqSeq) return;
          setDetail(res);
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

  return (
    <div class="exp-stack">
      <div class="exp-page-head">
        <div>
          <h1 class="exp-title">
            <Shield size={20} />
            <span>Account</span>
          </h1>
          <div class="exp-inline exp-mono" style="margin-top: 6px; color: var(--exp-text-muted); word-break: break-all">
            <span>{props.accountName}</span>
            <CopyButton value={props.accountName} label="Copy account name" />
          </div>
        </div>
      </div>

      <Show when={error() !== null}>
        <ErrorBanner title="Failed to load account" detail={error() ?? ""} />
      </Show>

      <Show
        when={detail()}
        fallback={
          <div class="exp-card exp-empty">
            {loading()
              ? "Loading account balances and history…"
              : `Account "${props.accountName}" has no indexed coin activity yet.`}
          </div>
        }
      >
        {(acc) => (
          <div class="exp-stack">
            <div class="exp-kpi-grid">
              <div class="exp-kpi">
                <div class="exp-kpi-label">Total Balance (coin)</div>
                <div class="exp-kpi-value">{formatKda(acc().totalBalance, 6)} KDA</div>
                <div class="exp-kpi-sub">
                  Across {acc().chainAccounts.length} {acc().chainAccounts.length === 1 ? "chain" : "chains"}
                </div>
              </div>
              <div class="exp-kpi">
                <div class="exp-kpi-label">Transfers</div>
                <div class="exp-kpi-value">{formatNumber(acc().transferTotal)}</div>
                <div class="exp-kpi-sub">Incoming & outgoing coin transfers</div>
              </div>
              <div class="exp-kpi">
                <div class="exp-kpi-label">Sent Transactions</div>
                <div class="exp-kpi-value">{formatNumber(acc().txTotal)}</div>
                <div class="exp-kpi-sub">Submitted as gas sender</div>
              </div>
            </div>

            <div class="exp-card">
              <div class="exp-tabs">
                <button
                  type="button"
                  class={`exp-tab${tab() === "chains" ? " active" : ""}`}
                  onClick={() => setTab("chains")}
                >
                  Chains & Guards <span class="exp-tab-count">{acc().chainAccounts.length}</span>
                </button>
                <button
                  type="button"
                  class={`exp-tab${tab() === "transfers" ? " active" : ""}`}
                  onClick={() => setTab("transfers")}
                >
                  Transfers <span class="exp-tab-count">{acc().transferTotal}</span>
                </button>
                <button
                  type="button"
                  class={`exp-tab${tab() === "txs" ? " active" : ""}`}
                  onClick={() => setTab("txs")}
                >
                  Transactions <span class="exp-tab-count">{acc().txTotal}</span>
                </button>
              </div>

              <Show when={tab() === "chains"}>
                <Show
                  when={acc().chainAccounts.length > 0}
                  fallback={<div class="exp-empty">No chain balances indexed for this account.</div>}
                >
                  <div class="exp-table-wrap">
                    <table class="exp-table">
                      <thead>
                        <tr>
                          <th>Chain</th>
                          <th>Balance</th>
                          <th>Guard</th>
                        </tr>
                      </thead>
                      <tbody>
                        <For each={acc().chainAccounts}>
                          {(c) => (
                            <tr>
                              <td>
                                <ChainBadge chainId={c.chainId} />
                              </td>
                              <td class="exp-mono" style="font-weight: 600">
                                {formatKda(c.balance, 8)} KDA
                              </td>
                              <td class="exp-mono" style="font-size: 12px; color: var(--exp-text-muted)">
                                {c.guard.kind === "keyset" ? (
                                  <div>
                                    <span class="exp-badge neutral" style="margin-right: 6px">
                                      {c.guard.predicate || "keys-all"}
                                    </span>
                                    {(c.guard.keys ?? []).map((k) => shortHash(k, 10, 8)).join(", ")}
                                  </div>
                                ) : c.guard.kind === "user" ? (
                                  <div>
                                    <span class="exp-badge info" style="margin-right: 6px">
                                      user guard
                                    </span>
                                    {c.guard.fun}
                                  </div>
                                ) : (
                                  <span>{c.guard.raw || "—"}</span>
                                )}
                              </td>
                            </tr>
                          )}
                        </For>
                      </tbody>
                    </table>
                  </div>
                </Show>
              </Show>

              <Show when={tab() === "transfers"}>
                <Show
                  when={acc().transfers.length > 0}
                  fallback={<div class="exp-empty">No transfers recorded for this account.</div>}
                >
                  <div class="exp-table-wrap">
                    <table class="exp-table">
                      <thead>
                        <tr>
                          <th>Request Key</th>
                          <th>Ch</th>
                          <th>From</th>
                          <th>To</th>
                          <th>Amount</th>
                          <th>Age</th>
                        </tr>
                      </thead>
                      <tbody>
                        <For each={acc().transfers}>
                          {(t) => (
                            <tr>
                              <td>
                                <TxLink requestKey={t.requestKey} />
                              </td>
                              <td>
                                <ChainBadge chainId={t.chainId} />
                              </td>
                              <td>
                                <AccountLink account={t.senderAccount} />
                              </td>
                              <td>
                                <AccountLink account={t.receiverAccount} />
                              </td>
                              <td class="exp-mono" style="font-weight: 600">
                                {formatKda(t.amount, 8)} KDA
                              </td>
                              <td style="color: var(--exp-text-muted); white-space: nowrap">
                                {relativeTime(t.creationTime)}
                              </td>
                            </tr>
                          )}
                        </For>
                      </tbody>
                    </table>
                  </div>
                </Show>
              </Show>

              <Show when={tab() === "txs"}>
                <Show
                  when={acc().transactions.length > 0}
                  fallback={<div class="exp-empty">No transactions sent by this account.</div>}
                >
                  <div class="exp-table-wrap">
                    <table class="exp-table">
                      <thead>
                        <tr>
                          <th>Request Key</th>
                          <th>Ch</th>
                          <th>Status</th>
                          <th>Code</th>
                          <th>Gas</th>
                          <th>Age</th>
                        </tr>
                      </thead>
                      <tbody>
                        <For each={acc().transactions}>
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
                                <span class="exp-code-preview exp-mono">{tx.codePreview || "—"}</span>
                              </td>
                              <td class="exp-mono">{formatNumber(tx.gas)}</td>
                              <td style="color: var(--exp-text-muted); white-space: nowrap">
                                {relativeTime(tx.creationTime)}
                              </td>
                            </tr>
                          )}
                        </For>
                      </tbody>
                    </table>
                  </div>
                </Show>
              </Show>
            </div>
          </div>
        )}
      </Show>
    </div>
  );
}

import { For, Show, createEffect, createMemo, createSignal } from "@barqjs/core";

import { fetchAccountDetail } from "../api/graphql.ts";
import { fetchRestAccountDetail } from "../api/rest.ts";
import type { AccountDetail } from "../api/types.ts";
import {
  AccountLink,
  Card,
  ChainBadge,
  CopyButton,
  EmptyState,
  GuardView,
  KpiCard,
  Link,
  RelativeTime,
  SkeletonRows,
  StatusBadge,
  TxLink,
} from "../components/ui.tsx";
import { formatKda, formatNumber } from "../lib/format.ts";
import { mode, restInfo } from "../state/store.ts";

type AccountTab = "transfers" | "txs";

export function AccountDetailView(props: { readonly accountName: string }) {
  const [account, setAccount] = createSignal<AccountDetail | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [err, setErr] = createSignal<string | null>(null);
  const [tab, setTab] = createSignal<AccountTab>("transfers");

  let reqSeq = 0;
  createEffect(
    () => ({ name: props.accountName, m: mode(), rest: restInfo() }),
    (cfg) => {
      if (!cfg.name) return;
      const mySeq = ++reqSeq;
      setLoading(true);
      setErr(null);

      if (cfg.m === "rest") {
        if (!cfg.rest) return;
        void fetchRestAccountDetail(cfg.rest, cfg.name)
          .then((res) => {
            if (mySeq === reqSeq) setAccount(res);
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
      void fetchAccountDetail(cfg.name)
        .then((res) => {
          if (mySeq === reqSeq) setAccount(res);
        })
        .catch((e) => {
          if (mySeq === reqSeq) setErr(e instanceof Error ? e.message : String(e));
        })
        .finally(() => {
          if (mySeq === reqSeq) setLoading(false);
        });
    },
  );

  const sortedChains = createMemo(() => {
    const acc = account();
    if (!acc) return [];
    return [...acc.chainAccounts].sort((a, b) => Number(a.chainId) - Number(b.chainId));
  });

  const maxBalance = createMemo(() => {
    const list = sortedChains();
    return Math.max(0.000001, ...list.map((c) => Number(c.balance) || 0));
  });

  return (
    <div class="stack">
      <div class="breadcrumb">
        <Link to={{ kind: "accounts", pubkey: null }}>Accounts</Link>
        <span>/</span>
        <span class="mono">{props.accountName}</span>
      </div>

      <Show when={err() !== null}>
        <div class="exp-banner danger">{err()}</div>
      </Show>

      <Show when={!loading()} fallback={<Card title="Loading account…"><SkeletonRows count={6} /></Card>}>
        <Show
          when={account() !== null}
          fallback={
            <Card title="Account not found">
              <EmptyState message={`No coin account found for "${props.accountName}".`} />
            </Card>
          }
        >
          {() => {
            const acc = account()!;
            return (
              <>
                <Card
                  title={
                    <span class="hash-inline">
                      <span class="mono" style="word-break:break-all">{acc.accountName}</span>
                      <CopyButton value={acc.accountName} label="Copy account name" />
                    </span>
                  }
                  action={<span class="badge badge-emerald">{acc.fungibleName}</span>}
                >
                  <div class="kpi-grid">
                    <KpiCard
                      label="Total Balance"
                      value={`${formatKda(acc.totalBalance, 6)} KDA`}
                      sub={`Across ${acc.chainAccounts.length} chain(s)`}
                    />
                    <KpiCard
                      label="Active Chains"
                      value={formatNumber(acc.chainAccounts.length)}
                      sub="Chains with coin balance"
                    />
                    <KpiCard
                      label="Transfers"
                      value={mode() === "indexer" ? formatNumber(acc.transferTotal) : "—"}
                      sub={mode() === "indexer" ? "Indexed fungible transfers" : "Requires --indexer"}
                    />
                    <KpiCard
                      label="Transactions"
                      value={mode() === "indexer" ? formatNumber(acc.txTotal) : "—"}
                      sub={mode() === "indexer" ? "Sent by this account" : "Requires --indexer"}
                    />
                  </div>
                </Card>

                {/* Per-chain KDA Balance Bars + Visual GuardView */}
                <Card title="Per-Chain Balances & Guards">
                  <Show
                    when={sortedChains().length > 0}
                    fallback={<EmptyState message="No chain accounts found." />}
                  >
                    <div class="stack" style="gap:0.9rem">
                      <For each={sortedChains()}>
                        {(holding) => {
                          const widthPct = () =>
                            Math.max(2, Math.round(((Number(holding.balance) || 0) / maxBalance()) * 100));
                          return (
                            <div class="stack" style="gap:0.45rem;padding-bottom:0.75rem;border-bottom:1px solid var(--kda-border)">
                              <div class="bar-row">
                                <ChainBadge chainId={holding.chainId} />
                                <div class="bar-track">
                                  <div class="bar-fill" style={`width:${widthPct()}%`} />
                                </div>
                                <div class="right mono num" style="font-weight:650">
                                  {`${formatKda(holding.balance, 6)} KDA`}
                                </div>
                              </div>
                              <GuardView guard={holding.guard} />
                            </div>
                          );
                        }}
                      </For>
                    </div>
                  </Show>
                </Card>

                {/* Transfers & Transactions Tabs */}
                <Show when={mode() === "indexer"}>
                  <section class="card">
                    <div class="tabs" role="tablist">
                      <button
                        type="button"
                        role="tab"
                        aria-selected={tab() === "transfers"}
                        class={tab() === "transfers" ? "tab-btn active" : "tab-btn"}
                        onClick={() => setTab("transfers")}
                      >
                        Transfers <span class="badge num">{acc.transferTotal}</span>
                      </button>
                      <button
                        type="button"
                        role="tab"
                        aria-selected={tab() === "txs"}
                        class={tab() === "txs" ? "tab-btn active" : "tab-btn"}
                        onClick={() => setTab("txs")}
                      >
                        Transactions <span class="badge num">{acc.txTotal}</span>
                      </button>
                    </div>

                    <Show when={tab() === "transfers"}>
                      <Show
                        when={acc.transfers.length > 0}
                        fallback={<EmptyState message="No transfers recorded for this account." />}
                      >
                        <div class="table-wrap">
                          <table class="exp-table">
                            <thead>
                              <tr>
                                <th>Direction</th>
                                <th>Chain</th>
                                <th>Counterparty</th>
                                <th class="right">Amount</th>
                                <th>Request Key</th>
                                <th class="right">Age</th>
                              </tr>
                            </thead>
                            <tbody>
                              <For each={acc.transfers}>
                                {(tr) => {
                                  const incoming = tr.receiverAccount === acc.accountName;
                                  return (
                                    <tr>
                                      <td>
                                        <span class={incoming ? "badge badge-emerald" : "badge badge-rose"}>
                                          {incoming ? "IN" : "OUT"}
                                        </span>
                                      </td>
                                      <td>
                                        <ChainBadge chainId={tr.chainId} />
                                      </td>
                                      <td>
                                        <AccountLink
                                          account={incoming ? tr.senderAccount : tr.receiverAccount}
                                        />
                                      </td>
                                      <td class={`right mono num ${incoming ? "transfer-in" : "transfer-out"}`}>
                                        {`${incoming ? "+" : "-"}${formatKda(tr.amount, 6)}`}
                                      </td>
                                      <td>
                                        <TxLink requestKey={tr.requestKey} />
                                      </td>
                                      <td class="right">
                                        <RelativeTime iso={tr.creationTime} />
                                      </td>
                                    </tr>
                                  );
                                }}
                              </For>
                            </tbody>
                          </table>
                        </div>
                      </Show>
                    </Show>

                    <Show when={tab() === "txs"}>
                      <Show
                        when={acc.transactions.length > 0}
                        fallback={<EmptyState message="No transactions sent by this account." />}
                      >
                        <div class="table-wrap">
                          <table class="exp-table">
                            <thead>
                              <tr>
                                <th>Request Key</th>
                                <th>Status</th>
                                <th>Chain</th>
                                <th>Pact Preview</th>
                                <th class="right">Gas</th>
                                <th class="right">Age</th>
                              </tr>
                            </thead>
                            <tbody>
                              <For each={acc.transactions}>
                                {(tx) => (
                                  <tr>
                                    <td>
                                      <TxLink requestKey={tx.hash} />
                                    </td>
                                    <td>
                                      <StatusBadge status={tx.status} />
                                    </td>
                                    <td>
                                      <ChainBadge chainId={tx.chainId} />
                                    </td>
                                    <td>
                                      <div class="tx-code-preview">{tx.codePreview || "—"}</div>
                                    </td>
                                    <td class="right num">{formatNumber(tx.gas)}</td>
                                    <td class="right">
                                      <RelativeTime iso={tx.creationTime} />
                                    </td>
                                  </tr>
                                )}
                              </For>
                            </tbody>
                          </table>
                        </div>
                      </Show>
                    </Show>
                  </section>
                </Show>
              </>
            );
          }}
        </Show>
      </Show>
    </div>
  );
}

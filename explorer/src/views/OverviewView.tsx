import { For, Show, createMemo } from "@barqjs/core";

import type { ChainCounter } from "../api/types.ts";
import { BraidGraph } from "../components/BraidGraph.tsx";
import { IconArrowRight } from "../components/Icons.tsx";
import {
  AccountLink,
  BlockLink,
  Card,
  ChainBadge,
  EmptyState,
  KpiCard,
  RelativeTime,
  SkeletonRows,
  StatusBadge,
  TxLink,
} from "../components/ui.tsx";
import { formatKda, formatNumber } from "../lib/format.ts";
import { routeHref } from "../router.ts";
import {
  activeChains,
  activeNetworkId,
  blocks,
  freshBlocks,
  freshTxs,
  lastBlockHeight,
  loading,
  mode,
  networkInfo,
  restInfo,
  transactions,
} from "../state/store.ts";

export function OverviewView() {
  const chains = createMemo(() => activeChains());
  const latestBlocks = createMemo(() => blocks().slice(0, 12));
  const latestTxs = createMemo(() => transactions().slice(0, 12));

  const totalBlocks = createMemo(() => {
    const net = networkInfo();
    if (net) return net.countersOfEachChain.reduce((acc, c) => acc + c.blocksCount, 0);
    return blocks().length;
  });

  const totalGasKda = createMemo(() => {
    const net = networkInfo();
    if (!net) return "0";
    const sum = net.countersOfEachChain.reduce((acc, c) => acc + Number(c.totalGasUsedInKda || 0), 0);
    return formatKda(sum, 6);
  });

  const chainRows = createMemo<readonly ChainCounter[]>(() => {
    const net = networkInfo();
    const list = chains();
    if (net) {
      const byId = new Map(net.countersOfEachChain.map((c) => [c.chainId, c]));
      return list.map(
        (id) =>
          byId.get(id) ?? {
            chainId: id,
            blocksCount: 0,
            transactionCount: 0,
            totalGasUsedInKda: "0",
          },
      );
    }
    const rest = restInfo();
    return list.map((id) => ({
      chainId: id,
      blocksCount: rest?.chainHeights[id]?.height ?? 0,
      transactionCount: 0,
      totalGasUsedInKda: "0",
    }));
  });

  return (
    <div class="stack" style="gap:1.1rem">
      {/* 4 KPI Cards */}
      <div class="kpi-grid" aria-label="Network KPIs">
        <KpiCard
          label="Cut Height"
          value={formatNumber(lastBlockHeight())}
          sub={
            mode() === "indexer"
              ? `${formatNumber(totalBlocks())} indexed blocks across chains`
              : `Live Chainweb cut (${activeNetworkId()})`
          }
          badge={<span class="badge badge-emerald">Head</span>}
        />
        <KpiCard
          label="Transactions"
          value={mode() === "indexer" ? formatNumber(networkInfo()?.transactionCount ?? 0) : "—"}
          sub={
            mode() === "indexer"
              ? `Network ${activeNetworkId()}`
              : "Enable --indexer for global tx totals"
          }
        />
        <KpiCard
          label="Active Chains"
          value={formatNumber(chains().length)}
          sub="Braided Chainweb topology"
          badge={<span class="badge badge-cyan">{`${chains().length}×`}</span>}
        />
        <KpiCard
          label="Gas / Supply"
          value={mode() === "indexer" ? `${totalGasKda()} KDA` : activeNetworkId()}
          sub={
            mode() === "indexer"
              ? `Supply ${formatKda(networkInfo()?.coinsInCirculation ?? 0, 2)} KDA`
              : "REST-only node inspection"
          }
        />
      </div>

      {/* Interactive SVG BraidGraph */}
      <BraidGraph blocks={blocks()} chains={chains()} />

      {/* 2-Column Live Feeds */}
      <div class="two-col">
        <Card
          title="Latest Blocks"
          flush
          action={
            <a class="btn btn-sm btn-ghost" href={routeHref({ kind: "blocks", chain: null, height: null })}>
              View all
              <IconArrowRight size={13} />
            </a>
          }
        >
          <Show
            when={latestBlocks().length > 0 || !loading()}
            fallback={<SkeletonRows count={6} />}
          >
            <Show
              when={latestBlocks().length > 0}
              fallback={<EmptyState message="No blocks observed yet." />}
            >
              <div class="table-wrap">
                <table class="exp-table">
                  <thead>
                    <tr>
                      <th>Height</th>
                      <th>Chain</th>
                      <th class="right">Txs</th>
                      <th class="right">Gas (KDA)</th>
                      <th class="right">Age</th>
                    </tr>
                  </thead>
                  <tbody>
                    <For each={latestBlocks()}>
                      {(b) => (
                        <tr class={freshBlocks().has(b.hash) ? "kda-row-enter" : undefined}>
                          <td>
                            <BlockLink hash={b.hash} height={b.height} />
                          </td>
                          <td>
                            <ChainBadge chainId={b.chainId} />
                          </td>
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
            </Show>
          </Show>
        </Card>

        <Card
          title="Latest Transactions"
          flush
          action={
            <a
              class="btn btn-sm btn-ghost"
              href={routeHref({ kind: "txs", chain: null, account: null, q: null })}
            >
              View all
              <IconArrowRight size={13} />
            </a>
          }
        >
          <Show
            when={mode() === "indexer"}
            fallback={
              <EmptyState
                message="Global transaction stream requires the GraphQL indexer."
                hint="Click any block in the Braid or Latest Blocks table to inspect its payload transactions directly via REST."
              />
            }
          >
            <Show
              when={latestTxs().length > 0 || !loading()}
              fallback={<SkeletonRows count={6} />}
            >
              <Show
                when={latestTxs().length > 0}
                fallback={
                  <EmptyState
                    message="No user transactions yet."
                    hint="Submit a transaction or mine blocks to watch live updates stream in."
                  />
                }
              >
                <div class="table-wrap">
                  <table class="exp-table">
                    <thead>
                      <tr>
                        <th>Request Key</th>
                        <th>Chain</th>
                        <th>Status</th>
                        <th>Sender</th>
                        <th class="right">Age</th>
                      </tr>
                    </thead>
                    <tbody>
                      <For each={latestTxs()}>
                        {(tx) => (
                          <tr class={freshTxs().has(tx.hash) ? "kda-row-enter" : undefined}>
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
                              <AccountLink account={tx.sender} />
                            </td>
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
          </Show>
        </Card>
      </div>

      {/* Compact Per-Chain Matrix */}
      <Show when={chainRows().length > 0}>
        <Card title={`Chains Matrix (${chainRows().length})`}>
          <div class="chain-matrix">
            <For each={chainRows()}>
              {(c) => (
                <a
                  class="chain-cell"
                  href={routeHref({ kind: "blocks", chain: c.chainId, height: null })}
                >
                  <div class="chain-cell-head">
                    <span class="mono" style="color:var(--kda-cyan)">{`Chain ${c.chainId}`}</span>
                    <span class="num subtle">{`#${formatNumber(c.blocksCount)}`}</span>
                  </div>
                  <div class="chain-cell-stat num">
                    {mode() === "indexer"
                      ? `${formatNumber(c.transactionCount)} txs`
                      : "Click to browse"}
                  </div>
                  <Show when={mode() === "indexer"}>
                    <div class="subtle num">{`${formatKda(c.totalGasUsedInKda, 4)} KDA`}</div>
                  </Show>
                </a>
              )}
            </For>
          </div>
        </Card>
      </Show>
    </div>
  );
}

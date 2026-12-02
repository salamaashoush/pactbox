import { For, Show } from "@barqjs/core";
import { Activity } from "@barqjs/lucide/icons/activity";
import { ArrowRight } from "@barqjs/lucide/icons/arrow-right";
import { Box } from "@barqjs/lucide/icons/box";
import { Layers } from "@barqjs/lucide/icons/layers";
import { Zap } from "@barqjs/lucide/icons/zap";

import {
  formatKda,
  formatNumber,
  relativeTime,
  shortHash,
  type OverviewData,
} from "../api.ts";
import { AccountLink, BlockLink, ChainBadge, Link, StatusBadge, TxLink } from "../components/ui.tsx";
import { navigate } from "../router.ts";

export function OverviewView(props: {
  readonly data: OverviewData | null;
  readonly loading: boolean;
}) {
  const totalGasKda = () => {
    const info = props.data?.networkInfo;
    if (!info) return "0";
    const sum = info.countersOfEachChain.reduce((acc, c) => acc + Number(c.totalGasUsedInKda || 0), 0);
    return formatKda(sum, 6);
  };

  const totalBlocks = () => {
    const info = props.data?.networkInfo;
    if (!info) return 0;
    return info.countersOfEachChain.reduce((acc, c) => acc + c.blocksCount, 0);
  };

  const sortedChains = () => {
    const info = props.data?.networkInfo;
    if (!info) return [];
    const byId = new Map(info.countersOfEachChain.map((c) => [c.chainId, c]));
    return [...info.nodeChains]
      .sort((a, b) => Number(a) - Number(b))
      .map(
        (id) =>
          byId.get(id) ?? {
            chainId: id,
            blocksCount: 0,
            transactionCount: 0,
            totalGasUsedInKda: "0",
          },
      );
  };

  return (
    <div class="exp-stack">
      <Show
        when={props.data !== null}
        fallback={<div class="exp-card exp-empty">{props.loading ? "Loading chain data…" : "No data yet."}</div>}
      >
        <div class="exp-kpi-grid">
          <div class="exp-kpi">
            <div class="exp-kpi-label">
              <span>Latest Block Height</span>
              <Box size={15} />
            </div>
            <div class="exp-kpi-value">{formatNumber(props.data?.lastBlockHeight ?? 0)}</div>
            <div class="exp-kpi-sub">{`${formatNumber(totalBlocks())} indexed blocks across all chains`}</div>
          </div>

          <div class="exp-kpi">
            <div class="exp-kpi-label">
              <span>Total Transactions</span>
              <Activity size={15} />
            </div>
            <div class="exp-kpi-value">
              {formatNumber(props.data?.networkInfo.transactionCount ?? 0)}
            </div>
            <div class="exp-kpi-sub">{`Network: ${props.data?.networkInfo.networkId ?? "—"}`}</div>
          </div>

          <div class="exp-kpi">
            <div class="exp-kpi-label">
              <span>Active Chains</span>
              <Layers size={15} />
            </div>
            <div class="exp-kpi-value">
              {formatNumber(props.data?.networkInfo.numberOfChains ?? 0)}
            </div>
            <div class="exp-kpi-sub">Braided Chainweb topology</div>
          </div>

          <div class="exp-kpi">
            <div class="exp-kpi-label">
              <span>Total Gas Paid</span>
              <Zap size={15} />
            </div>
            <div class="exp-kpi-value">{`${totalGasKda()} KDA`}</div>
            <div class="exp-kpi-sub">
              {`Supply: ${formatKda(props.data?.networkInfo.coinsInCirculation ?? 0, 2)} KDA`}
            </div>
          </div>
        </div>

        <div class="exp-card">
          <div class="exp-card-head">
            <h2 class="exp-card-title">
              <Layers size={15} />
              Chainweb Chains ({sortedChains().length})
            </h2>
            <span style="font-size: 12px; color: var(--exp-text-dim)">Click a chain to filter blocks</span>
          </div>
          <div class="exp-chain-grid">
            <For each={sortedChains()}>
              {(chain) => (
                <button
                  type="button"
                  class="exp-chain-tile"
                  onClick={() => navigate({ kind: "blocks", chain: chain.chainId, height: null })}
                >
                  <div class="exp-chain-tile-top">
                    <span>Chain {chain.chainId}</span>
                    <span style="color: var(--exp-accent-strong); font-family: var(--exp-mono); font-size: 11px">
                      {chain.transactionCount} tx
                    </span>
                  </div>
                  <div class="exp-chain-tile-meta">
                    <span>{formatNumber(chain.blocksCount)} blks</span>
                  </div>
                </button>
              )}
            </For>
          </div>
        </div>

        <div class="exp-split">
          <div class="exp-card">
            <div class="exp-card-head">
              <h2 class="exp-card-title">
                <Box size={15} />
                Latest Blocks
              </h2>
              <Link to={{ kind: "blocks", chain: null, height: null }} class="exp-link exp-inline" title="All blocks">
                <span>View all</span>
                <ArrowRight size={13} />
              </Link>
            </div>
            <Show
              when={(props.data?.blocks.length ?? 0) > 0}
              fallback={<div class="exp-empty">No blocks indexed yet.</div>}
            >
              <div class="exp-table-wrap">
                <table class="exp-table">
                  <thead>
                    <tr>
                      <th>Height</th>
                      <th>Chain</th>
                      <th>Hash</th>
                      <th>Txs</th>
                      <th>Age</th>
                    </tr>
                  </thead>
                  <tbody>
                    <For each={props.data?.blocks ?? []}>
                      {(b) => (
                        <tr>
                          <td>
                            <BlockLink hash={b.hash} height={b.height} />
                          </td>
                          <td>
                            <ChainBadge chainId={b.chainId} />
                          </td>
                          <td class="exp-mono" style="color: var(--exp-text-muted)">
                            <Link to={{ kind: "block", hash: b.hash }} class="exp-link exp-mono">
                              {shortHash(b.hash, 8, 6)}
                            </Link>
                          </td>
                          <td>
                            <span class={b.txCount > 0 ? "exp-badge info" : "exp-badge neutral"}>
                              {b.txCount}
                            </span>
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
            </Show>
          </div>

          <div class="exp-card">
            <div class="exp-card-head">
              <h2 class="exp-card-title">
                <Activity size={15} />
                Latest Transactions
              </h2>
              <Link
                to={{ kind: "txs", chain: null, account: null, q: null }}
                class="exp-link exp-inline"
                title="All transactions"
              >
                <span>View all</span>
                <ArrowRight size={13} />
              </Link>
            </div>
            <Show
              when={(props.data?.transactions.length ?? 0) > 0}
              fallback={<div class="exp-empty">No user transactions yet. Send a transaction to see it here.</div>}
            >
              <div class="exp-table-wrap">
                <table class="exp-table">
                  <thead>
                    <tr>
                      <th>Request Key</th>
                      <th>Ch</th>
                      <th>Status</th>
                      <th>Sender</th>
                      <th>Age</th>
                    </tr>
                  </thead>
                  <tbody>
                    <For each={props.data?.transactions ?? []}>
                      {(tx) => (
                        <tr>
                          <td>
                            <TxLink requestKey={tx.hash} />
                            <Show when={Boolean(tx.codePreview)}>
                              <div class="exp-code-preview exp-mono" style="font-size: 11px; display: block; margin-top: 2px">
                                {tx.codePreview}
                              </div>
                            </Show>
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
          </div>
        </div>
      </Show>
    </div>
  );
}

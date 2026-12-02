import { For, Show, createEffect, createSignal } from "@barqjs/core";
import { Activity } from "@barqjs/lucide/icons/activity";
import { ArrowLeft } from "@barqjs/lucide/icons/arrow-left";
import { Key } from "@barqjs/lucide/icons/key";
import { Shield } from "@barqjs/lucide/icons/shield";

import {
  fetchTxDetail,
  formatKda,
  formatNumber,
  formatTimestamp,
  prettyJson,
  relativeTime,
  shortHash,
  txFeeKda,
  type TxDetail,
} from "../api.ts";
import {
  AccountLink,
  BlockLink,
  ChainBadge,
  CodeBlock,
  CopyButton,
  ErrorBanner,
  Link,
  StatusBadge,
  TxLink,
} from "../components/ui.tsx";

export function TxDetailView(props: { readonly requestKey: string }) {
  const [detail, setDetail] = createSignal<TxDetail | null>(null);
  const [loading, setLoading] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);

  let reqSeq = 0;

  createEffect(
    () => props.requestKey,
    (rk) => {
      const seq = ++reqSeq;
      setLoading(true);
      setError(null);
      void fetchTxDetail(rk)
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
          <Link
            to={{ kind: "txs", chain: null, account: null, q: null }}
            class="exp-link exp-inline"
            title="All transactions"
          >
            <ArrowLeft size={14} />
            <span>All Transactions</span>
          </Link>
          <h1 class="exp-title" style="margin-top: 6px">
            <Activity size={20} />
            <span>Transaction</span>
            <Show when={detail()}>
              {(tx) => (
                <>
                  <StatusBadge status={tx().status} />
                  <ChainBadge chainId={tx().chainId} />
                  <span class="exp-badge neutral">{tx().kind === "cont" ? "Continuation" : "Execution"}</span>
                </>
              )}
            </Show>
          </h1>
        </div>
      </div>

      <Show when={error() !== null}>
        <ErrorBanner title="Failed to load transaction" detail={error() ?? ""} />
      </Show>

      <Show
        when={detail()}
        fallback={
          <div class="exp-card exp-empty">
            {loading()
              ? "Loading transaction details…"
              : `Transaction "${props.requestKey}" was not found in the index.`}
          </div>
        }
      >
        {(tx) => (
          <div class="exp-stack">
            <div class="exp-card">
              <div class="exp-card-head">
                <h2 class="exp-card-title">Overview</h2>
                <span style="font-size: 12.5px; color: var(--exp-text-muted)">
                  {formatTimestamp(tx().block?.creationTime ?? tx().creationTime)} (
                  {relativeTime(tx().block?.creationTime ?? tx().creationTime)})
                </span>
              </div>
              <div class="exp-card-body">
                <div class="exp-kv">
                  <div class="exp-kv-key">Request Key</div>
                  <div class="exp-kv-val exp-mono exp-inline">
                    <span>{tx().hash}</span>
                    <CopyButton value={tx().hash} label="Copy request key" />
                  </div>

                  <div class="exp-kv-key">Status</div>
                  <div class="exp-kv-val">
                    <StatusBadge status={tx().status} />
                  </div>

                  <div class="exp-kv-key">Block</div>
                  <div class="exp-kv-val">
                    <Show when={tx().block} fallback={<span style="color: var(--exp-text-dim)">Pending in mempool</span>}>
                      {(blk) => (
                        <span class="exp-inline">
                          <BlockLink hash={blk().hash} height={blk().height} />
                          <span class="exp-mono" style="color: var(--exp-text-dim)">
                            ({shortHash(blk().hash, 10, 8)})
                          </span>
                        </span>
                      )}
                    </Show>
                  </div>

                  <div class="exp-kv-key">Chain & Network</div>
                  <div class="exp-kv-val exp-inline">
                    <ChainBadge chainId={tx().chainId} />
                    <span class="exp-badge neutral">{tx().networkId || "development"}</span>
                  </div>

                  <div class="exp-kv-key">Sender (Gas Payer)</div>
                  <div class="exp-kv-val">
                    <AccountLink account={tx().sender} full />
                  </div>

                  <div class="exp-kv-key">Gas & Transaction Fee</div>
                  <div class="exp-kv-val exp-mono">
                    {formatNumber(tx().gas)} / {formatNumber(tx().gasLimit)} gas · price {tx().gasPrice} KDA ·{" "}
                    <strong>{txFeeKda(tx().gas, tx().gasPrice)} KDA</strong>
                  </div>

                  <div class="exp-kv-key">Nonce / TTL</div>
                  <div class="exp-kv-val exp-mono">
                    {tx().nonce || "—"} · TTL {formatNumber(tx().ttl)}s
                    {tx().transactionId ? ` · TxId ${tx().transactionId}` : ""}
                  </div>
                </div>
              </div>
            </div>

            <div class="exp-card">
              <div class="exp-card-head">
                <h2 class="exp-card-title">Result</h2>
                <StatusBadge status={tx().status} />
              </div>
              <div class="exp-card-body exp-stack">
                <Show when={tx().goodResult !== null}>
                  <CodeBlock text={prettyJson(tx().goodResult)} />
                </Show>
                <Show when={tx().badResult !== null}>
                  <CodeBlock text={prettyJson(tx().badResult)} error />
                </Show>
                <Show when={tx().goodResult === null && tx().badResult === null}>
                  <div style="color: var(--exp-text-muted)">Transaction is pending execution.</div>
                </Show>
                <Show when={tx().continuation !== null}>
                  <div>
                    <div style="font-size: 12px; font-weight: 600; color: var(--exp-text-muted); margin-bottom: 6px">
                      Continuation State
                    </div>
                    <CodeBlock text={prettyJson(tx().continuation)} />
                  </div>
                </Show>
              </div>
            </div>

            <div class="exp-card">
              <div class="exp-card-head">
                <h2 class="exp-card-title">
                  {tx().kind === "cont" ? "Continuation Payload" : "Pact Code & Data"}
                </h2>
              </div>
              <div class="exp-card-body exp-stack">
                <Show when={tx().kind === "exec"}>
                  <div>
                    <div style="font-size: 12px; font-weight: 600; color: var(--exp-text-muted); margin-bottom: 6px">
                      Code
                    </div>
                    <CodeBlock text={tx().code || "(empty)"} />
                  </div>
                </Show>

                <Show when={tx().kind === "cont"}>
                  <div class="exp-kv">
                    <div class="exp-kv-key">Pact ID</div>
                    <div class="exp-kv-val exp-mono">{tx().pactId ?? "—"}</div>
                    <div class="exp-kv-key">Step</div>
                    <div class="exp-kv-val exp-mono">{tx().step ?? 0}</div>
                    <div class="exp-kv-key">Rollback</div>
                    <div class="exp-kv-val exp-mono">{String(Boolean(tx().rollback))}</div>
                    <Show when={Boolean(tx().proof)}>
                      <div class="exp-kv-key">SPV Proof</div>
                      <div class="exp-kv-val exp-mono">{shortHash(tx().proof ?? "", 24, 16)}</div>
                    </Show>
                  </div>
                </Show>

                <div>
                  <div style="font-size: 12px; font-weight: 600; color: var(--exp-text-muted); margin-bottom: 6px">
                    Env Data
                  </div>
                  <CodeBlock text={prettyJson(tx().data) || "{}"} />
                </div>
              </div>
            </div>

            <Show when={tx().transfers.length > 0}>
              <div class="exp-card">
                <div class="exp-card-head">
                  <h2 class="exp-card-title">Transfers ({tx().transfers.length})</h2>
                </div>
                <div class="exp-table-wrap">
                  <table class="exp-table">
                    <thead>
                      <tr>
                        <th>Module</th>
                        <th>From</th>
                        <th>To</th>
                        <th>Amount</th>
                        <th>Cross-Chain</th>
                      </tr>
                    </thead>
                    <tbody>
                      <For each={tx().transfers}>
                        {(t) => (
                          <tr>
                            <td class="exp-mono">{t.moduleName}</td>
                            <td>
                              <AccountLink account={t.senderAccount} />
                            </td>
                            <td>
                              <AccountLink account={t.receiverAccount} />
                            </td>
                            <td class="exp-mono" style="font-weight: 600">
                              {formatKda(t.amount, 8)} {t.moduleName === "coin" ? "KDA" : ""}
                            </td>
                            <td>
                              <Show when={t.crossChain} fallback={<span style="color: var(--exp-text-dim)">—</span>}>
                                {(cc) => (
                                  <span class="exp-inline">
                                    <ChainBadge chainId={cc().chainId} clickable={false} />
                                    <TxLink requestKey={cc().requestKey} />
                                  </span>
                                )}
                              </Show>
                            </td>
                          </tr>
                        )}
                      </For>
                    </tbody>
                  </table>
                </div>
              </div>
            </Show>

            <div class="exp-card">
              <div class="exp-card-head">
                <h2 class="exp-card-title">Events ({tx().events.length})</h2>
              </div>
              <Show
                when={tx().events.length > 0}
                fallback={<div class="exp-empty">No events emitted by this transaction.</div>}
              >
                <div class="exp-table-wrap">
                  <table class="exp-table">
                    <thead>
                      <tr>
                        <th>#</th>
                        <th>Event</th>
                        <th>Parameters</th>
                      </tr>
                    </thead>
                    <tbody>
                      <For each={tx().events}>
                        {(ev) => (
                          <tr>
                            <td class="exp-mono" style="color: var(--exp-text-dim)">
                              {ev.orderIndex}
                            </td>
                            <td class="exp-mono" style="font-weight: 600; white-space: nowrap">
                              <Link
                                to={{ kind: "events", name: ev.qualifiedName, chain: null }}
                                class="exp-link exp-mono"
                              >
                                {ev.qualifiedName}
                              </Link>
                            </td>
                            <td class="exp-mono" style="color: var(--exp-text-muted); word-break: break-all">
                              {ev.parameterText}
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
                  <Shield size={15} />
                  Signers & Capabilities ({tx().signers.length})
                </h2>
              </div>
              <Show
                when={tx().signers.length > 0}
                fallback={<div class="exp-empty">No signers attached.</div>}
              >
                <div class="exp-card-body exp-stack">
                  <For each={tx().signers}>
                    {(s, idx) => (
                      <div style="padding: 12px 14px; border: 1px solid var(--exp-border); border-radius: 8px; background: var(--exp-surface-2)">
                        <div style="display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap">
                          <span class="exp-inline exp-mono">
                            <Key size={13} />
                            <span>{s.pubkey}</span>
                            <CopyButton value={s.pubkey} label="Copy public key" />
                          </span>
                          <span class="exp-badge neutral">{s.scheme || "ED25519"}</span>
                        </div>
                        <Show
                          when={s.clist.length > 0}
                          fallback={
                            <div style="margin-top: 6px; font-size: 12px; color: var(--exp-text-dim)">
                              Unscoped signer (no capability list)
                            </div>
                          }
                        >
                          <div style="margin-top: 10px; display: flex; flex-direction: column; gap: 6px">
                            <For each={s.clist}>
                              {(c) => (
                                <div class="exp-mono" style="font-size: 12px; color: var(--exp-text-muted)">
                                  <span style="color: var(--exp-accent-strong); font-weight: 600">{c.name}</span>{" "}
                                  <span>{c.args}</span>
                                </div>
                              )}
                            </For>
                          </div>
                        </Show>
                        <Show when={Boolean(tx().sigs[idx()])}>
                          <div style="margin-top: 8px; padding-top: 8px; border-top: 1px solid var(--exp-border); font-size: 11.5px; color: var(--exp-text-dim)">
                            <span style="font-weight: 600; margin-right: 6px">Sig:</span>
                            <span class="exp-mono">{shortHash(tx().sigs[idx()] ?? "", 18, 14)}</span>
                            <CopyButton value={tx().sigs[idx()] ?? ""} label="Copy signature" />
                          </div>
                        </Show>
                      </div>
                    )}
                  </For>
                </div>
              </Show>
            </div>
          </div>
        )}
      </Show>
    </div>
  );
}

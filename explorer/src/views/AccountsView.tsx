import { For, Show, createEffect, createSignal } from "@barqjs/core";

import { fetchAccountsByPublicKey } from "../api/graphql.ts";
import type { AccountSummary } from "../api/types.ts";
import { AccountLink, Card, EmptyState, SkeletonRows } from "../components/ui.tsx";
import { formatKda } from "../lib/format.ts";
import { navigate } from "../router.ts";
import { activeNetworkId, devInfo, mode, runPactRead } from "../state/store.ts";

const DEVNET_SENDERS = [
  "sender00",
  "sender01",
  "sender02",
  "sender03",
  "sender04",
  "sender05",
  "sender06",
  "sender07",
  "sender08",
  "sender09",
] as const;

interface QuickBalance {
  readonly account: string;
  readonly balance: string | null;
}

export function AccountsView(props: { readonly pubkey: string | null }) {
  const [accountInput, setAccountInput] = createSignal("");
  const [pubkeyInput, setPubkeyInput] = createSignal(props.pubkey ?? "");
  const [pubResults, setPubResults] = createSignal<readonly AccountSummary[]>([]);
  const [pubLoading, setPubLoading] = createSignal(false);
  const [pubErr, setPubErr] = createSignal<string | null>(null);

  const [quickBalances, setQuickBalances] = createSignal<readonly QuickBalance[]>([]);
  const [quickLoading, setQuickLoading] = createSignal(false);

  const isDevnet = () =>
    devInfo() !== null || activeNetworkId().toLowerCase().includes("development");

  createEffect(
    () => props.pubkey,
    (pk) => {
      setPubkeyInput(pk ?? "");
      if (!pk || mode() !== "indexer") {
        setPubResults([]);
        return;
      }
      setPubLoading(true);
      setPubErr(null);
      void fetchAccountsByPublicKey(pk)
        .then((res) => setPubResults(res))
        .catch((e) => setPubErr(e instanceof Error ? e.message : String(e)))
        .finally(() => setPubLoading(false));
    },
  );

  // Load live chain-0 balances for devnet quick accounts sender00–09
  createEffect(
    () => ({ dev: isDevnet(), m: mode() }),
    (cfg) => {
      if (!cfg.dev || cfg.m === "connecting") return;
      setQuickLoading(true);
      const code = `[${DEVNET_SENDERS.map((s) => `(try -1.0 (coin.get-balance "${s}"))`).join(" ")}]`;
      void runPactRead("0", code)
        .then((res) => {
          if (res.status === "success" && Array.isArray(res.result)) {
            setQuickBalances(
              DEVNET_SENDERS.map((acct, i) => {
                const raw = (res.result as unknown[])[i];
                const val =
                  typeof raw === "number"
                    ? raw
                    : typeof raw === "object" && raw !== null && "decimal" in raw
                      ? Number((raw as { decimal: string }).decimal)
                      : Number(raw);
                return {
                  account: acct,
                  balance: Number.isFinite(val) && val >= 0 ? formatKda(val, 4) : null,
                };
              }),
            );
          } else {
            setQuickBalances(DEVNET_SENDERS.map((account) => ({ account, balance: null })));
          }
        })
        .catch(() => {
          setQuickBalances(DEVNET_SENDERS.map((account) => ({ account, balance: null })));
        })
        .finally(() => setQuickLoading(false));
    },
  );

  const lookupAccount = (e: Event) => {
    e.preventDefault();
    const trimmed = accountInput().trim();
    if (!trimmed) return;
    navigate({ kind: "account", accountName: trimmed });
  };

  const lookupPubkey = (e: Event) => {
    e.preventDefault();
    const trimmed = pubkeyInput().trim();
    if (!trimmed) return;
    navigate({ kind: "accounts", pubkey: trimmed });
  };

  return (
    <div class="stack" style="gap:1.1rem">
      <div class="two-col">
        <Card title="Inspect Account">
          <form class="stack" onSubmit={lookupAccount}>
            <div class="subtle">
              Enter any principal (`k:…`, `w:…`, `r:…`, `c:…`) or named account (`sender00`) to
              inspect per-chain balances, guards, transfers, and transactions.
            </div>
            <div class="row-inline">
              <input
                class="input mono"
                style="flex:1"
                type="text"
                placeholder="k:5a2afbc4564b76… or sender00"
                value={accountInput()}
                onInput={(e: Event) => setAccountInput((e.currentTarget as HTMLInputElement).value)}
              />
              <button type="submit" class="btn btn-primary">
                Inspect
              </button>
            </div>
          </form>
        </Card>

        <Card title="Lookup by Public Key">
          <form class="stack" onSubmit={lookupPubkey}>
            <div class="subtle">
              Find every fungible account whose keyset guard holds a given 64-hex Ed25519 public key.
            </div>
            <div class="row-inline">
              <input
                class="input mono"
                style="flex:1"
                type="text"
                placeholder="64-character hex public key"
                value={pubkeyInput()}
                onInput={(e: Event) => setPubkeyInput((e.currentTarget as HTMLInputElement).value)}
              />
              <button type="submit" class="btn btn-primary" disabled={mode() === "rest"}>
                Find
              </button>
            </div>
          </form>
        </Card>
      </div>

      {/* Public key lookup results */}
      <Show when={props.pubkey !== null}>
        <Card title={`Accounts holding key ${props.pubkey!.slice(0, 14)}…`} flush>
          <Show when={pubErr() !== null}>
            <div style="padding:0.85rem 1rem">
              <div class="exp-banner danger">{pubErr()}</div>
            </div>
          </Show>
          <Show when={!pubLoading()} fallback={<SkeletonRows count={4} />}>
            <Show
              when={pubResults().length > 0}
              fallback={<EmptyState message="No accounts found for this public key." />}
            >
              <div class="table-wrap">
                <table class="exp-table">
                  <thead>
                    <tr>
                      <th>Account</th>
                      <th class="right">Chains</th>
                      <th class="right">Total Balance</th>
                    </tr>
                  </thead>
                  <tbody>
                    <For each={pubResults()}>
                      {(acc) => (
                        <tr>
                          <td>
                            <AccountLink account={acc.accountName} full />
                          </td>
                          <td class="right num">{acc.chainCount}</td>
                          <td class="right mono num" style="font-weight:600;color:var(--kda-emerald)">
                            {`${formatKda(acc.totalBalance, 6)} KDA`}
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
      </Show>

      {/* Devnet Quick Accounts */}
      <Show when={isDevnet()}>
        <Card
          title="Devnet Quick Accounts (Chain 0)"
          action={<span class="badge badge-emerald">sender00–09</span>}
        >
          <Show when={!quickLoading() || quickBalances().length > 0} fallback={<SkeletonRows count={3} />}>
            <div class="chain-matrix">
              <For each={quickBalances()}>
                {(item) => (
                  <button
                    type="button"
                    class="chain-cell"
                    style="text-align:left;cursor:pointer"
                    onClick={() => navigate({ kind: "account", accountName: item.account })}
                  >
                    <div class="chain-cell-head">
                      <span class="mono" style="color:var(--kda-emerald)">
                        {item.account}
                      </span>
                    </div>
                    <div class="chain-cell-stat mono num">
                      {item.balance !== null ? `${item.balance} KDA` : "Inspect →"}
                    </div>
                  </button>
                )}
              </For>
            </div>
          </Show>
        </Card>
      </Show>
    </div>
  );
}

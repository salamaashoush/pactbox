import {
  Button,
  type ContextGroup,
  type ContextOption,
  ContextPicker,
  HashDisplay,
  Inline,
  Stack,
  Text,
  confirm,
} from "@barqjs/arc";
import { For, Show, createEffect, createSignal, onSettled } from "@barqjs/core";
import { HandCoins } from "@barqjs/lucide/icons/hand-coins";
import { Link2 } from "@barqjs/lucide/icons/link-2";
import { Lock } from "@barqjs/lucide/icons/lock";
import { Settings2 } from "@barqjs/lucide/icons/settings-2";
import { Unlink } from "@barqjs/lucide/icons/unlink";
import { Wallet as WalletIcon } from "@barqjs/lucide/icons/wallet";
import { toast } from "@barqjs/ui/sonner";
import {
  type DevAccount,
  type DevWallet,
  type HeldKey,
  type StoredRecord,
} from "@pact-toolbox/dev-wallet";
import type { DevWalletConnection } from "@pact-toolbox/wallet-dev";
import { FUND_AMOUNT } from "@pact-toolbox/wallet-ui/dev";

import type { ExternalWalletId, ExternalWalletSession } from "../pact/external-wallet.ts";

export interface WalletPickerProps {
  wallet: DevWallet;
  accounts: readonly DevAccount[];
  activeAccount: string | undefined;
  chains: readonly number[];
  chain: number;
  networkId: string;
  networkLabel: string;
  version: number;
  balances: (
    accounts: readonly string[],
  ) => Promise<ReadonlyMap<string, (string | null)[]>>;
  total: (values: readonly string[]) => Promise<string | null>;
  fund?: (account: string, key: string, chain: number) => Promise<void>;
  onSelectAccount: (name: string) => void;
  onOpenWalletPanel: () => void;
  /** External / preview dApps currently connected via the Kadena wallet protocol. */
  connectedApps?: readonly DevWalletConnection[];
  /** Whether external wallets (eckoWALLET / Chainweaver) can be connected on this target. */
  allowExternalWallet?: boolean;
  /** Connected external wallet (eckoWALLET / Chainweaver) for real-network signing. */
  externalSession?: ExternalWalletSession | null;
  onConnectExternal?: (id: ExternalWalletId) => Promise<void>;
  onDisconnectExternal?: () => Promise<void>;
}

interface SwitcherAccount {
  name: string;
  public: string;
  account: string;
  dev: boolean;
  external?: string;
  open: boolean;
}

const short = (account: string): string =>
  account.length > 20 ? `${account.slice(0, 10)}…${account.slice(-6)}` : account;

const COMPACT = new Intl.NumberFormat("en", {
  notation: "compact",
  maximumFractionDigits: 2,
});

const compact = (balance: string | undefined): string => {
  if (balance === undefined || balance === "") return "";
  const numeric = Number(balance);
  return Number.isFinite(numeric) ? COMPACT.format(numeric) : balance;
};

export function WalletPicker(props: WalletPickerProps) {
  const [held, setHeld] = createSignal<readonly HeldKey[]>(props.wallet.held);
  const [records, setRecords] = createSignal<readonly StoredRecord[]>([]);
  const [allowedRevision, setAllowedRevision] = createSignal(0);
  const [connectingExt, setConnectingExt] = createSignal<ExternalWalletId | null>(null);
  const [balances, setBalances] = createSignal<
    ReadonlyMap<string, (string | null)[]>
  >(new Map());
  const [totals, setTotals] = createSignal<ReadonlyMap<string, string>>(
    new Map(),
  );
  const [funding, setFunding] = createSignal(false);

  async function reread(): Promise<void> {
    setHeld(props.wallet.held);
    setAllowedRevision((n) => n + 1);
    setRecords(await props.wallet.records());
  }

  onSettled(() => {
    void reread();
    return props.wallet.onChange(() => void reread());
  });

  function rows(): SwitcherAccount[] {
    const ext = props.externalSession;
    const extRows: SwitcherAccount[] =
      ext !== null && ext !== undefined
        ? ext.accounts.map((a) => ({
            name: a.label ?? short(a.accountName),
            public: a.publicKeys[0] ?? "",
            account: a.accountName,
            dev: false,
            external: ext.name,
            open: true,
          }))
        : [];
    const unlocked = new Map(held().map((k) => [k.public, k]));
    const isMainnet = props.networkId === "mainnet01";
    const own = isMainnet
      ? []
      : records().map((r) => ({
          name: r.name,
          public: r.public,
          account: `k:${r.public}`,
          dev: false,
          open: unlocked.has(r.public),
        }));
    const dev = props.accounts.map((a) => ({
      name: a.name,
      public: a.public,
      account: a.account,
      dev: true,
      open: true,
    }));
    const seen = new Set<string>();
    const combined: SwitcherAccount[] = [];
    for (const r of [...extRows, ...own, ...dev]) {
      if (seen.has(r.account)) continue;
      seen.add(r.account);
      combined.push(r);
    }
    return combined;
  }

  function current(): SwitcherAccount | undefined {
    const all = rows();
    if (all.length === 0) return undefined;
    if (props.activeAccount) {
      const match = all.find(
        (r) => r.name === props.activeAccount || r.account === props.activeAccount,
      );
      if (match) return match;
    }
    return all[0];
  }

  let reqSeq = 0;
  createEffect(
    () => [props.version, rows().map((r) => r.account)] as const,
    ([, list]) => {
      if (list.length === 0) return;
      const reqId = ++reqSeq;
      void props
        .balances(list)
        .then(async (found) => {
          if (reqId !== reqSeq) return;
          setBalances(found);
          const sums = await Promise.all(
            list.map(async (acc) => {
              const vals = (found.get(acc) ?? []).filter(
                (b): b is string => b !== null,
              );
              return [
                acc,
                vals.length === 0 ? "" : ((await props.total(vals)) ?? ""),
              ] as const;
            }),
          );
          if (reqId !== reqSeq) return;
          setTotals(new Map(sums));
        })
        .catch(() => {});
    },
  );

  function chainBal(account: string): string {
    const idx = props.chains.indexOf(props.chain);
    if (idx < 0) return "0";
    const val = balances().get(account)?.[idx];
    return val ? compact(val) : "0";
  }

  function triggerBalance(): string {
    const c = current();
    if (!c) return "";
    const total = totals().get(c.account);
    return total ? `${compact(total)} KDA` : "";
  }

  async function fundCurrent(): Promise<void> {
    const c = current();
    if (!c || !props.fund || funding()) return;
    setFunding(true);
    try {
      await props.fund(c.account, c.public, props.chain);
      toast.success(`${FUND_AMOUNT} KDA to ${c.name} on chain ${String(props.chain)}`);
    } catch (error) {
      toast.error(`Funding ${c.name} failed`, {
        description: String(error).replace(/^Error: /, ""),
      });
    } finally {
      setFunding(false);
    }
  }

  const anyUnlockedKey = () => rows().some((r) => !r.dev && !r.external && r.open);
  const isMainnet = () => props.networkId === "mainnet01";
  const isPublicNetwork = () => !isMainnet() && props.networkId !== props.wallet.localNetwork;
  const networkOn = () => {
    allowedRevision();
    return props.wallet.isNetworkAllowed(props.networkId);
  };

  async function handleConnectExternal(id: ExternalWalletId): Promise<void> {
    if (!props.onConnectExternal || connectingExt() !== null) return;
    setConnectingExt(id);
    try {
      await props.onConnectExternal(id);
    } catch (error) {
      toast.error(`Could not connect ${id === "ecko" ? "eckoWALLET" : "Chainweaver"}`, {
        description: error instanceof Error ? error.message : String(error),
      });
    } finally {
      setConnectingExt(null);
    }
  }

  async function toggleNetworkSigning(): Promise<void> {
    const networkId = props.networkId;
    const next = !networkOn();
    if (next) {
      const ok = await confirm({
        title: `Enable signing for ${networkId}?`,
        description: `Only sealed keys you create or import can sign on ${networkId}. Local development accounts never sign on other networks, and mainnet01 is always blocked.`,
        confirmLabel: `Enable ${networkId} signing`,
        cancelLabel: "Cancel",
        tone: "danger",
      });
      if (!ok) return;
    }
    try {
      await props.wallet.allowNetwork(networkId, next);
      toast.success(
        next ? `Dev Wallet signing enabled for ${networkId}` : `Dev Wallet signing disabled for ${networkId}`,
      );
    } catch (error) {
      toast.error(`Could not update ${networkId} signing`, {
        description: error instanceof Error ? error.message : String(error),
      });
    }
  }

  function accountOptions(): ContextOption[] {
    return rows().map((row) => {
      const bal = totals().get(row.account);
      return {
        id: `account:${row.name}`,
        label: row.name,
        description: short(row.account),
        tone: row.open ? "success" : "warning",
        tags: row.external !== undefined ? [row.external] : row.dev ? ["Dev"] : row.open ? [] : ["Sealed"],
        meta: bal ? `${compact(bal)} KDA` : undefined,
        keywords: [row.account],
      };
    });
  }

  function groups(): ContextGroup[] {
    const out: ContextGroup[] = [];
    if (rows().length > 0) out.push({ id: "accounts", label: "Signer", options: accountOptions() });
    if (isPublicNetwork()) {
      out.push({
        id: "signing",
        label: "Network signing",
        options: [
          {
            id: "signing",
            label: `Dev Wallet on ${props.networkId}`,
            description: networkOn() ? "Signs with your sealed keys" : "Off: choose to let your sealed keys sign",
            tone: networkOn() ? "success" : "warning",
            tags: [networkOn() ? "On" : "Off"],
          },
        ],
      });
    }
    if (props.onConnectExternal !== undefined && props.allowExternalWallet !== false) {
      const ext = props.externalSession;
      out.push({
        id: "external",
        label: "External wallet",
        options:
          ext !== null && ext !== undefined
            ? [
                {
                  id: "disconnect",
                  label: `Disconnect ${ext.name}`,
                  description: `${ext.networkId} · ${String(ext.accounts.length)} ${ext.accounts.length === 1 ? "account" : "accounts"}`,
                  icon: <Unlink />,
                },
              ]
            : [
                {
                  id: "connect:ecko",
                  label: connectingExt() === "ecko" ? "Connecting eckoWALLET…" : "Connect eckoWALLET",
                  description: `Browser extension, for ${props.networkId}`,
                  icon: <Link2 />,
                  disabled: connectingExt() !== null && connectingExt() !== "ecko" ? "Another wallet is connecting." : undefined,
                },
                {
                  id: "connect:chainweaver",
                  label: connectingExt() === "chainweaver" ? "Connecting Chainweaver…" : "Connect Chainweaver",
                  description: "Desktop signer at 127.0.0.1:9467",
                  icon: <Link2 />,
                  disabled:
                    connectingExt() !== null && connectingExt() !== "chainweaver" ? "Another wallet is connecting." : undefined,
                },
              ],
      });
    }
    return out;
  }

  function choose(id: string): void {
    if (id.startsWith("account:")) props.onSelectAccount(id.slice(8));
    else if (id === "signing") void toggleNetworkSigning();
    else if (id === "disconnect") void props.onDisconnectExternal?.();
    else if (id === "connect:ecko") void handleConnectExternal("ecko");
    else if (id === "connect:chainweaver") void handleConnectExternal("chainweaver");
  }

  return (
    <ContextPicker
      label="Wallet"
      value={current() === undefined ? undefined : `account:${current()?.name ?? ""}`}
      groups={groups()}
      trigger={{
        label: current()?.name ?? "Wallet",
        icon: <WalletIcon aria-hidden="true" />,
        meta: triggerBalance() === "" ? undefined : triggerBalance(),
      }}
      onSelect={choose}
      header={
        <Show
          when={current()}
          fallback={
            <Text as="p" size="xs" color="muted">
              {isMainnet()
                ? "Dev Wallet refuses mainnet signing for safety. Connect eckoWALLET or Chainweaver."
                : "No accounts on this network yet. Create or import a key in the Wallet view, or connect an external wallet."}
            </Text>
          }
        >
          {(active) => (
            <Stack gap={1.5}>
              <Inline gap={2} justify="between">
                <Text as="span" size="sm" weight="medium">
                  {active().name}
                </Text>
                <HashDisplay value={active().account} chars={10} />
              </Inline>
              <Inline gap={2} justify="between">
                <Stack gap={0}>
                  <Text as="span" size="lg" weight="strong" numeric>
                    {totals().get(active().account) ? `${compact(totals().get(active().account))} KDA` : "0 KDA"}
                  </Text>
                  <Text as="span" size="xs" color="muted" numeric>
                    {`Chain ${String(props.chain)}: ${chainBal(active().account)} KDA · ${props.networkLabel}`}
                  </Text>
                </Stack>
                <Show when={props.fund !== undefined}>
                  <Button size="xs" variant="secondary" isDisabled={funding()} onPress={() => void fundCurrent()}>
                    <HandCoins aria-hidden="true" />
                    {`+${FUND_AMOUNT} KDA`}
                  </Button>
                </Show>
              </Inline>
              <Show when={(props.connectedApps?.length ?? 0) > 0}>
                <Text as="p" size="xs" color="muted">
                  {`Connected: ${(props.connectedApps ?? []).map((conn) => `${conn.appName ?? conn.origin} (${conn.networkId})`).join(", ")}`}
                </Text>
              </Show>
            </Stack>
          )}
        </Show>
      }
      footer={
        <>
          <Button size="xs" variant="ghost" onPress={props.onOpenWalletPanel}>
            <Settings2 aria-hidden="true" />
            Manage
          </Button>
          <Show when={anyUnlockedKey()}>
            <Button size="xs" variant="ghost" onPress={() => void props.wallet.lock()}>
              <Lock aria-hidden="true" />
              Lock
            </Button>
          </Show>
        </>
      }
    />
  );
}

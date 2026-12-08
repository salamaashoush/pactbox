import {
  AccountAvatar,
  Button,
  type ContextGroup,
  type ContextOption,
  ContextPicker,
  FormattedNumber,
  Text,
  confirm,
} from "@barqjs/arc";
import { Show, createEffect, createSignal, onSettled } from "@barqjs/core";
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

import type { ExternalWalletId, ExternalWalletSession } from "../pact/external-wallet.ts";

export interface WalletPickerProps {
  wallet: DevWallet;
  accounts: readonly DevAccount[];
  activeAccount: string | undefined;
  chains: readonly number[];
  chain: number;
  networkId: string;
  version: number;
  balances: (
    accounts: readonly string[],
  ) => Promise<ReadonlyMap<string, (string | null)[]>>;
  total: (values: readonly string[]) => Promise<string | null>;
  /** Whether the network has a faucet the Fund dialog reaches. */
  canFund: boolean;
  /** Opens the wallet's Fund dialog, on `account` or else the active one. */
  onFund: (account: string | undefined) => void;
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

const short = (account: string | undefined): string =>
  !account ? "" : account.length > 20 ? `${account.slice(0, 10)}…${account.slice(-6)}` : account;

function Kda(props: { readonly value: string }) {
  return (
    <>
      <FormattedNumber value={props.value} options={{ notation: "compact", maximumFractionDigits: 2 }} />
      {" KDA"}
    </>
  );
}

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
          account: r.account ?? (r.public ? `k:${r.public}` : r.name),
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

  function triggerBalance(): string | undefined {
    const c = current();
    if (!c) return undefined;
    return totals().get(c.account) || undefined;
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

  /**
   * Whether the account exists on a chain of the network: unknown until its
   * balances are read, and false once every chain answered without one.
   */
  function onChain(row: SwitcherAccount): boolean {
    return row.external !== undefined || totals().get(row.account) !== "";
  }

  function absentOptions(): ContextOption[] {
    return rows()
      .filter((row) => !onChain(row))
      .map((row) => ({
        id: `fund:${row.account}`,
        label: row.name,
        description: props.canFund ? "Fund creates it" : "No account on this network",
        icon: <AccountAvatar seed={row.account} size="sm" />,
        disabled: props.canFund ? undefined : "This network has no faucet.",
        keywords: [row.account],
      }));
  }

  function accountOptions(): ContextOption[] {
    return rows().filter(onChain).map((row) => {
      const bal = totals().get(row.account);
      return {
        id: `account:${row.name}`,
        label: row.name,
        description:
          [row.external, row.account === row.name ? undefined : short(row.account)]
            .filter((part) => part !== undefined)
            .join(" · ") || undefined,
        icon: <AccountAvatar seed={row.account} size="sm" />,
        tags: row.external === undefined && !row.dev && !row.open ? ["Sealed"] : [],
        meta: bal === undefined ? undefined : <Kda value={bal} />,
        keywords: [row.account],
      };
    });
  }

  function groups(): ContextGroup[] {
    const out: ContextGroup[] = [];
    const signers = accountOptions();
    if (signers.length > 0) out.push({ id: "accounts", label: "Signer", options: signers });
    const absent = absentOptions();
    if (absent.length > 0) out.push({ id: "absent", label: "Not on chain", options: absent });
    const apps = props.connectedApps ?? [];
    if (apps.length > 0) {
      out.push({
        id: "apps",
        label: "Connected apps",
        options: apps.map((conn) => ({
          id: `app:${conn.origin}`,
          label: conn.appName ?? conn.origin,
          description: conn.appName === undefined ? conn.networkId : `${conn.origin} · ${conn.networkId}`,
          icon: <Link2 />,
        })),
      });
    }
    if (isPublicNetwork()) {
      out.push({
        id: "signing",
        label: "Network signing",
        options: [
          {
            id: "signing",
            label: `Dev Wallet on ${props.networkId}`,
            description: networkOn() ? "Signs with your sealed keys" : "Off: choose to let your sealed keys sign",
            tone: networkOn() ? "neutral" : "warning",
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
    else if (id.startsWith("fund:")) props.onFund(id.slice(5));
    else if (id === "signing") void toggleNetworkSigning();
    else if (id === "disconnect") void props.onDisconnectExternal?.();
    else if (id === "connect:ecko") void handleConnectExternal("ecko");
    else if (id === "connect:chainweaver") void handleConnectExternal("chainweaver");
    else if (id.startsWith("app:")) props.onOpenWalletPanel();
  }

  return (
    <ContextPicker
      label="Wallet"
      value={current() === undefined ? undefined : `account:${current()?.name ?? ""}`}
      groups={groups()}
      trigger={{
        label: current()?.name ?? "Wallet",
        icon: current() === undefined ? <WalletIcon aria-hidden="true" /> : <AccountAvatar seed={current()?.account ?? ""} size="sm" />,
        meta: triggerBalance() === undefined ? undefined : <Kda value={triggerBalance() ?? "0"} />,
      }}
      onSelect={choose}
      header={
        current() !== undefined ? undefined : (
          <Text as="p" size="xs" color="muted">
            {isMainnet()
              ? "Dev Wallet refuses mainnet signing for safety. Connect eckoWALLET or Chainweaver."
              : "No accounts on this network yet. Create or import a key in the Wallet view, or connect an external wallet."}
          </Text>
        )
      }
      footer={
        <>
          <Show when={props.canFund && current() !== undefined}>
            <Button size="xs" variant="ghost" onPress={() => props.onFund(undefined)}>
              <HandCoins aria-hidden="true" />
              Fund
            </Button>
          </Show>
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

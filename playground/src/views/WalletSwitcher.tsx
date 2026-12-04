import { Button, IconButton, confirm } from "@barqjs/arc";
import { For, Show, createEffect, createSignal, onSettled } from "@barqjs/core";
import { Check } from "@barqjs/lucide/icons/check";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { Copy } from "@barqjs/lucide/icons/copy";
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
import { shell } from "../shell.ts";

export interface WalletSwitcherProps {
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

/**
 * Top-bar wallet and active signer switcher: shows active account + live KDA
 * balance, and opens a compact popover to copy address, fund on the active
 * chain, switch accounts, lock keys, or jump into the full Wallet panel.
 */
export function WalletSwitcher(props: WalletSwitcherProps) {
  const [open, setOpen] = createSignal(false);
  const [pos, setPos] = createSignal<{ top: number; right: number }>({ top: 44, right: 12 });
  let triggerEl: HTMLButtonElement | undefined;
  let panelEl: HTMLDivElement | undefined;

  function updatePos(): void {
    if (!triggerEl || typeof window === "undefined") return;
    const rect = triggerEl.getBoundingClientRect();
    setPos({
      top: Math.round(rect.bottom + 6),
      right: Math.max(12, Math.round(window.innerWidth - rect.right)),
    });
  }

  createEffect(
    () => open(),
    (isOpen) => {
      if (!isOpen || typeof window === "undefined") return;
      updatePos();
      const onPointerDown = (event: PointerEvent): void => {
        const target = event.target as Node | null;
        if (target && (triggerEl?.contains(target) || panelEl?.contains(target))) return;
        setOpen(false);
      };
      const onKeyDown = (event: KeyboardEvent): void => {
        if (event.key === "Escape") {
          event.preventDefault();
          setOpen(false);
          triggerEl?.focus();
        }
      };
      const onBlur = (): void => {
        setOpen(false);
      };
      const onResize = (): void => updatePos();
      document.addEventListener("pointerdown", onPointerDown, true);
      window.addEventListener("keydown", onKeyDown);
      window.addEventListener("blur", onBlur);
      window.addEventListener("resize", onResize);
      return () => {
        document.removeEventListener("pointerdown", onPointerDown, true);
        window.removeEventListener("keydown", onKeyDown);
        window.removeEventListener("blur", onBlur);
        window.removeEventListener("resize", onResize);
      };
    },
  );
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
  const [copied, setCopied] = createSignal(false);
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
    () => [props.version, open(), rows().map((r) => r.account)] as const,
    ([, , list]) => {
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

  function copyAddr(account: string): void {
    void navigator.clipboard?.writeText(account).catch(() => {});
    setCopied(true);
    setTimeout(() => setCopied(false), 1500);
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

  return (
    <>
      <button
        ref={(el: HTMLButtonElement) => {
          triggerEl = el;
        }}
        type="button"
        class={shell.pillButton}
        aria-label="Wallet and active signer"
        aria-expanded={open()}
        aria-haspopup="dialog"
        onClick={() => setOpen((v) => !v)}
      >
        <WalletIcon class={shell.glyph} aria-hidden="true" />
        <Show when={(props.connectedApps?.length ?? 0) > 0}>
          <span class={`${shell.dot} ${shell.dotLocal}`} title="dApp connected" aria-hidden="true" />
        </Show>
        <span>{current()?.name ?? "Wallet"}</span>
        <Show when={triggerBalance() !== ""}>
          <span class={shell.pillMeta}>{triggerBalance()}</span>
        </Show>
        <ChevronDown class={shell.pillChevron} aria-hidden="true" />
      </button>

      <Show when={open()}>
        <div
          ref={(el: HTMLDivElement) => {
            panelEl = el;
          }}
          role="dialog"
          aria-label="Wallet and active account"
          class={shell.switcherPopover}
          style={{
            top: `${String(pos().top)}px`,
            right: `${String(pos().right)}px`,
          }}
        >
        <div class={shell.popoverHeader}>
          <span class={shell.popoverHeading}>Wallet</span>
          <span class={shell.popoverSubbadge}>
            {`${props.networkLabel} · Chain ${String(props.chain)}`}
          </span>
        </div>

        <div class={shell.popoverBody}>
          <Show when={current()}>
            {(active) => {
              const total = () => totals().get(active().account);
              return (
                <div class={shell.walletCard}>
                  <div class={shell.walletCardTop}>
                    <span class={shell.optionMain}>
                      <span
                        class={
                          active().open
                            ? `${shell.dot} ${shell.dotLocal}`
                            : `${shell.dot} ${shell.dotTestnet}`
                        }
                        aria-hidden="true"
                      />
                      <span class={shell.optionTitle}>{active().name}</span>
                    </span>
                    <span class={shell.optionTag}>
                      {active().external
                        ? active().external
                        : active().dev
                          ? "Dev"
                          : active().open
                            ? "Unlocked"
                            : "Sealed"}
                    </span>
                  </div>
                  <div class={shell.walletCardTop}>
                    <span class={shell.optionDesc} title={active().account}>
                      {short(active().account)}
                    </span>
                    <IconButton
                      label="Copy address"
                      size="xs"
                      variant="ghost"
                      onPress={() => copyAddr(active().account)}
                    >
                      {copied() ? <Check /> : <Copy />}
                    </IconButton>
                  </div>
                  <div class={shell.walletCardTop}>
                    <div class={shell.optionText}>
                      <span class={shell.walletCardBal} title={total() ?? ""}>
                        {total() ? `${compact(total())} KDA` : "0 KDA"}
                      </span>
                      <span class={shell.walletCardMeta}>
                        {`Chain ${String(props.chain)}: ${chainBal(active().account)} KDA`}
                      </span>
                    </div>
                    <Show when={props.fund !== undefined}>
                      <Button
                        size="xs"
                        variant="secondary"
                        isDisabled={funding()}
                        onPress={() => void fundCurrent()}
                      >
                        <HandCoins aria-hidden="true" />
                        +20 KDA
                      </Button>
                    </Show>
                  </div>
                </div>
              );
            }}
          </Show>

          <Show
            when={rows().length > 0}
            fallback={
              <div class={shell.popoverSection}>
                <span class={shell.optionDesc}>
                  {isMainnet()
                    ? "Dev Wallet refuses mainnet signing for safety. Connect eckoWALLET or Chainweaver below."
                    : "No accounts on this network yet. Create or import a key in the Wallet panel, or connect an external wallet below."}
                </span>
              </div>
            }
          >
            <div class={shell.popoverSection}>
              <span class={shell.popoverLabel}>Switch signer</span>
              <For each={rows()}>
                {(row) => {
                  const selected = () => current()?.account === row.account;
                  const bal = () => totals().get(row.account);
                  return (
                    <button
                      type="button"
                      class={
                        selected()
                          ? `${shell.optionRow} ${shell.optionRowActive}`
                          : shell.optionRow
                      }
                      onClick={() => {
                        props.onSelectAccount(row.name);
                        setOpen(false);
                      }}
                    >
                      <span class={shell.optionMain}>
                        <span
                          class={
                            row.open
                              ? `${shell.dot} ${shell.dotLocal}`
                              : `${shell.dot} ${shell.dotTestnet}`
                          }
                          aria-hidden="true"
                        />
                        <span class={shell.optionText}>
                          <span class={shell.optionTitle}>{row.name}</span>
                          <span class={shell.optionDesc}>{short(row.account)}</span>
                        </span>
                      </span>
                      <span class={shell.optionRight}>
                        <Show when={!row.dev && !row.open}>
                          <Lock class={shell.glyph} aria-label="sealed" />
                        </Show>
                        <Show when={Boolean(bal())}>
                          <span class={shell.optionBalance}>{`${compact(bal())} KDA`}</span>
                        </Show>
                        <Show when={selected()}>
                          <Check class={shell.optionCheck} aria-hidden="true" />
                        </Show>
                      </span>
                    </button>
                  );
                }}
              </For>
            </div>
          </Show>

          <Show when={isPublicNetwork()}>
            <div class={shell.popoverSection}>
              <span class={shell.popoverLabel}>Network signing</span>
              <button
                type="button"
                class={networkOn() ? `${shell.optionRow} ${shell.optionRowActive}` : shell.optionRow}
                onClick={() => void toggleNetworkSigning()}
              >
                <span class={shell.optionMain}>
                  <span
                    class={networkOn() ? `${shell.dot} ${shell.dotLocal}` : `${shell.dot} ${shell.dotTestnet}`}
                    aria-hidden="true"
                  />
                  <span class={shell.optionText}>
                    <span class={shell.optionTitle}>Dev Wallet on {props.networkId}</span>
                    <span class={shell.optionDesc}>
                      {networkOn() ? "Enabled for your sealed keys" : "Off — click to enable signing"}
                    </span>
                  </span>
                </span>
                <span class={shell.optionTag}>{networkOn() ? "On" : "Off"}</span>
              </button>
            </div>
          </Show>

          <Show when={props.onConnectExternal !== undefined && props.allowExternalWallet !== false}>
            <div class={shell.popoverSection}>
              <span class={shell.popoverLabel}>External wallet</span>
              <Show
                when={props.externalSession}
                fallback={
                  <>
                    <button
                      type="button"
                      class={shell.optionRow}
                      disabled={connectingExt() !== null}
                      onClick={() => void handleConnectExternal("ecko")}
                    >
                      <span class={shell.optionMain}>
                        <Link2 class={shell.glyph} aria-hidden="true" />
                        <span class={shell.optionText}>
                          <span class={shell.optionTitle}>
                            {connectingExt() === "ecko" ? "Connecting eckoWALLET…" : "Connect eckoWALLET"}
                          </span>
                          <span class={shell.optionDesc}>Browser extension for {props.networkId}</span>
                        </span>
                      </span>
                    </button>
                    <button
                      type="button"
                      class={shell.optionRow}
                      disabled={connectingExt() !== null}
                      onClick={() => void handleConnectExternal("chainweaver")}
                    >
                      <span class={shell.optionMain}>
                        <Link2 class={shell.glyph} aria-hidden="true" />
                        <span class={shell.optionText}>
                          <span class={shell.optionTitle}>
                            {connectingExt() === "chainweaver" ? "Connecting Chainweaver…" : "Connect Chainweaver"}
                          </span>
                          <span class={shell.optionDesc}>Desktop signer at 127.0.0.1:9467</span>
                        </span>
                      </span>
                    </button>
                  </>
                }
              >
                {(ext) => (
                  <div class={shell.optionRowStatic}>
                    <span class={shell.optionMain}>
                      <span class={`${shell.dot} ${shell.dotLocal}`} aria-hidden="true" />
                      <span class={shell.optionText}>
                        <span class={shell.optionTitle}>{ext().name}</span>
                        <span class={shell.optionDesc}>
                          {`${ext().networkId} · ${String(ext().accounts.length)} ${ext().accounts.length === 1 ? "account" : "accounts"}`}
                        </span>
                      </span>
                    </span>
                    <Show when={props.onDisconnectExternal !== undefined}>
                      <Button
                        size="xs"
                        variant="ghost"
                        onPress={() => void props.onDisconnectExternal?.()}
                      >
                        <Unlink aria-hidden="true" />
                        Disconnect
                      </Button>
                    </Show>
                  </div>
                )}
              </Show>
            </div>
          </Show>

          <Show when={(props.connectedApps?.length ?? 0) > 0}>
            <div class={shell.popoverSection}>
              <span class={shell.popoverLabel}>Connected dApps</span>
              <For each={props.connectedApps ?? []}>
                {(conn) => (
                  <div class={shell.optionRowStatic}>
                    <span class={shell.optionMain}>
                      <span class={`${shell.dot} ${shell.dotLocal}`} aria-hidden="true" />
                      <span class={shell.optionText}>
                        <span class={shell.optionTitle}>{conn.appName ?? conn.origin}</span>
                        <span class={shell.optionDesc}>
                          {`${conn.networkId} · ${String(conn.accounts.length)} ${conn.accounts.length === 1 ? "account" : "accounts"}`}
                        </span>
                      </span>
                    </span>
                    <span class={shell.optionTag}>Connected</span>
                  </div>
                )}
              </For>
            </div>
          </Show>
        </div>

        <div class={shell.popoverFooter}>
          <Button
            size="xs"
            variant="ghost"
            onPress={() => {
              setOpen(false);
              props.onOpenWalletPanel();
            }}
          >
            <Settings2 aria-hidden="true" />
            Manage
          </Button>
          <Show when={anyUnlockedKey()}>
            <Button
              size="xs"
              variant="ghost"
              onPress={() => {
                setOpen(false);
                void props.wallet.lock();
              }}
            >
              <Lock aria-hidden="true" />
              Lock
            </Button>
          </Show>
        </div>
      </div>
      </Show>
    </>
  );
}

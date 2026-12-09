import { Button, Checkbox, IconButton, Label, mountIsland } from "@barqjs/arc";
import { For, Show, createSignal, onSettled } from "@barqjs/core";
import { ExternalLink } from "@barqjs/lucide/icons/external-link";
import { LogOut } from "@barqjs/lucide/icons/log-out";
import { X } from "@barqjs/lucide/icons/x";
import type { DevAccount, DevWallet, Review } from "@pactbox/dev-wallet";
import type { Account } from "@pactbox/wallet";

import {
  approveExternalSigning,
  approveSigning,
  requestConnection,
  requestUnlock,
} from "./approval.tsx";
import { walletIsland } from "./island.ts";
import type { WalletThemePresetName, WalletUiTheme } from "./theme.ts";
import { WalletBrandIcon } from "./wallet-icons.tsx";
import {
  FUND_AMOUNT,
  type WalletFundRequest,
  type WalletTransferRequest,
  WalletView,
} from "./wallet-view.tsx";

export interface DevWalletOverlayConnection {
  readonly origin: string;
  readonly appName?: string;
  readonly networkId: string;
  readonly accounts: readonly Account[];
}

export interface DevWalletOverlayConnectRequest {
  readonly origin: string;
  readonly appName?: string;
  readonly networkId: string;
  readonly accounts: readonly Account[];
}

export interface DevWalletOverlaySignRequest {
  readonly origin: string;
  readonly appName?: string;
  readonly reviews: readonly Review[];
}

export interface DevWalletOverlayProviderLike {
  setActiveAccount?(account: string | undefined): void;
  request<T = unknown>(args: {
    readonly method: string;
    readonly networkId?: string;
    readonly data?: unknown;
  }): Promise<T>;
}

/** Options ready to spread into `createDevWalletProvider` or `injectDevWalletProvider`. */
export interface DevWalletOverlayProviderOptions {
  readonly origin: string;
  readonly appName: string;
  readonly persistKey: string;
  readonly activeAccount?: string;
  readonly onConnectRequest?: (req: DevWalletOverlayConnectRequest) => Promise<readonly Account[] | null>;
  readonly onSignRequest?: (req: DevWalletOverlaySignRequest) => Promise<boolean>;
  readonly onConnectionChange: (connection: DevWalletOverlayConnection | undefined) => void;
}

export interface DevWalletOverlayOptions {
  readonly wallet: DevWallet;
  readonly accounts: readonly DevAccount[];
  readonly endpoint: string;
  readonly networkId: string;
  readonly chains: readonly number[];
  readonly explorer?: string | null;
  /** App name shown in connect and signing prompts; defaults to `document.title || location.host`. */
  readonly appName?: string;
  /** Origin shown in connect and signing prompts; defaults to `location.origin`. */
  readonly origin?: string;
  /** Show interactive connect and signing approval modals (defaults to `true`). */
  readonly interactive?: boolean;
  /** Show the floating bottom-right Dev Wallet pill and drawer (defaults to `true`). */
  readonly overlay?: boolean;
  /** Optional Shadow DOM theme preset or token overrides. */
  readonly theme?: WalletUiTheme | WalletThemePresetName;
  /** Reads a single account's balance on `chain` for the signing dialog's gas check. */
  readonly readBalance?: (account: string, chain: number) => Promise<string | null>;
  /** Reads balances for `accounts` across `chains` for the wallet drawer. */
  readonly balances?: (accounts: readonly string[]) => Promise<ReadonlyMap<string, (string | null)[]>>;
  /** Exact decimal sum for account totals; defaults to an exact BigInt decimal adder. */
  readonly total?: (values: readonly string[]) => Promise<string | null>;
  /** Funds an account on the local network. */
  readonly fund?: (request: WalletFundRequest) => Promise<void>;
  /** Sends KDA from an account held by the wallet. */
  readonly transfer?: (request: WalletTransferRequest) => Promise<void>;
}

export interface DevWalletOverlayHandle {
  /** Spread into `createDevWalletProvider(wallet, { urls: [endpoint], ...overlay.providerOptions })`. */
  readonly providerOptions: DevWalletOverlayProviderOptions;
  /** Binds the created provider so drawer account switching and Disconnect drive the page's session. */
  bindProvider(provider: DevWalletOverlayProviderLike): void;
  /** Triggers a balance/state refresh inside the drawer (e.g. after hot contract redeploy). */
  bumpVersion(): void;
  /** Opens the floating Dev Wallet drawer. */
  open(): void;
  /** Closes the floating Dev Wallet drawer. */
  close(): void;
  /** Unmounts the Shadow DOM island and cleans up listeners. */
  dispose(): void;
}

/** Exact decimal sum without IEEE-754 float rounding. */
function sumDecimals(values: readonly string[]): string | null {
  if (values.length === 0) return null;
  let scale = 0;
  const parsed: { neg: boolean; whole: string; frac: string }[] = [];
  for (const raw of values) {
    const trimmed = raw.trim();
    const match = /^(-?)(\d+)(?:\.(\d+))?$/.exec(trimmed);
    if (!match) return null;
    const frac = match[3] ?? "";
    if (frac.length > scale) scale = frac.length;
    parsed.push({ neg: match[1] === "-", whole: match[2]!, frac });
  }
  let acc = 0n;
  for (const { neg, whole, frac } of parsed) {
    const digits = BigInt(whole + frac.padEnd(scale, "0"));
    acc += neg ? -digits : digits;
  }
  const neg = acc < 0n;
  const abs = (neg ? -acc : acc).toString().padStart(scale + 1, "0");
  if (scale === 0) return `${neg ? "-" : ""}${abs}`;
  const intPart = abs.slice(0, abs.length - scale);
  const fracPart = abs.slice(abs.length - scale).replace(/0+$/, "");
  return `${neg ? "-" : ""}${intPart}${fracPart.length > 0 ? `.${fracPart}` : ""}`;
}

function readAutoApprove(key: string): boolean {
  try {
    return typeof sessionStorage !== "undefined" && sessionStorage.getItem(key) === "true";
  } catch {
    return false;
  }
}

function writeAutoApprove(key: string, value: boolean): void {
  try {
    if (typeof sessionStorage === "undefined") return;
    if (value) sessionStorage.setItem(key, "true");
    else sessionStorage.removeItem(key);
  } catch {
    // Ignore storage errors in sandboxed/private frames.
  }
}

function isSilentOverride(): boolean {
  return (globalThis as { __PACTBOX_DEV_WALLET_SILENT__?: boolean }).__PACTBOX_DEV_WALLET_SILENT__ === true;
}

function defaultAccountName(accounts: readonly DevAccount[]): string | undefined {
  return accounts.find((a) => a.name === "alice")?.name ?? accounts[0]?.name;
}

function hostAppName(explicit?: string): string {
  if (explicit && explicit.trim().length > 0) return explicit;
  if (typeof document !== "undefined" && document.title.trim().length > 0) return document.title.trim();
  if (typeof location !== "undefined" && location.host.length > 0) return location.host;
  return "Local dApp";
}

function hostOrigin(explicit?: string): string {
  if (explicit && explicit.trim().length > 0) return explicit;
  if (typeof location !== "undefined" && location.origin && location.origin !== "null") return location.origin;
  return "http://localhost";
}

interface OverlayViewProps {
  readonly theme?: WalletUiTheme | WalletThemePresetName;
  readonly showOverlay: boolean;
  readonly open: () => boolean;
  readonly setOpen: (next: boolean) => void;
  readonly pendingCount: () => number;
  readonly connection: () => DevWalletOverlayConnection | undefined;
  readonly autoApprove: () => boolean;
  readonly setAutoApprove: (next: boolean) => void;
  readonly interactive: boolean;
  readonly chain: () => number;
  readonly setChain: (next: number) => void;
  readonly chains: readonly number[];
  readonly activeAccount: () => string | undefined;
  readonly selectAccount: (name: string) => void;
  readonly disconnect: () => void;
  readonly wallet: DevWallet;
  readonly accounts: readonly DevAccount[];
  readonly networkId: string;
  readonly explorer?: string | null;
  readonly balances: (accounts: readonly string[]) => Promise<ReadonlyMap<string, (string | null)[]>>;
  readonly total: (values: readonly string[]) => Promise<string | null>;
  readonly fund?: (request: WalletFundRequest) => Promise<void>;
  readonly transfer?: (request: WalletTransferRequest) => Promise<void>;
  readonly version: () => number;
}

function DevWalletFloatingOverlay(props: OverlayViewProps) {
  const pillLabel = (): string => {
    const conn = props.connection();
    if (props.pendingCount() > 0) return "Approve request";
    if (conn && conn.accounts.length > 0) {
      const first = conn.accounts[0]!;
      return first.label ?? first.accountName.slice(0, 10);
    }
    return props.activeAccount() ?? "Dev Wallet";
  };

  const statusColor = (): string => {
    if (props.pendingCount() > 0) return "#f59e0b";
    if (props.connection() !== undefined) return "#10b981";
    return "var(--muted-foreground)";
  };

  onSettled(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && props.open()) {
        props.setOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  return (
    <Show when={props.showOverlay}>
      <div
        data-pactbox-dev-wallet="root"
        style={{
          position: "fixed",
          right: "16px",
          bottom: "16px",
          "z-index": "30",
          display: "flex",
          "flex-direction": "column",
          "align-items": "flex-end",
          gap: "10px",
          "font-family": "var(--font-sans)",
        }}
      >
        <Show when={props.open()}>
          <section
            aria-label="Development wallet"
            style={{
              width: "min(410px, calc(100vw - 32px))",
              height: "min(640px, calc(100vh - 88px))",
              display: "flex",
              "flex-direction": "column",
              overflow: "hidden",
              "border-radius": "14px",
              border: "1px solid var(--border)",
              background: "var(--background)",
              color: "var(--foreground)",
              "box-shadow": "0 20px 50px -12px rgba(0, 0, 0, 0.35), 0 0 0 1px rgba(0, 0, 0, 0.04)",
            }}
          >
            <header
              style={{
                display: "flex",
                "align-items": "center",
                "justify-content": "space-between",
                gap: "8px",
                padding: "10px 12px",
                "border-bottom": "1px solid var(--border)",
                background: "var(--card)",
                "flex-shrink": "0",
              }}
            >
              <div style={{ display: "flex", "align-items": "center", gap: "8px", "min-width": "0" }}>
                <WalletBrandIcon id="dev" size={22} />
                <div style={{ display: "flex", "flex-direction": "column", "min-width": "0" }}>
                  <span style={{ "font-size": "13px", "font-weight": "600", "line-height": "1.2" }}>
                    Dev Wallet
                  </span>
                  <span
                    style={{
                      "font-size": "11px",
                      color: "var(--muted-foreground)",
                      "line-height": "1.2",
                      overflow: "hidden",
                      "text-overflow": "ellipsis",
                      "white-space": "nowrap",
                    }}
                  >
                    {props.networkId}
                  </span>
                </div>
              </div>
              <div style={{ display: "flex", "align-items": "center", gap: "4px", "flex-shrink": "0" }}>
                <Show when={props.chains.length > 1}>
                  <select
                    aria-label="Active chain"
                    value={String(props.chain())}
                    onChange={(e) => {
                      const next = Number.parseInt((e.currentTarget as HTMLSelectElement).value, 10);
                      if (Number.isFinite(next)) props.setChain(next);
                    }}
                    style={{
                      height: "26px",
                      padding: "0 6px",
                      "border-radius": "6px",
                      border: "1px solid var(--border)",
                      background: "var(--background)",
                      color: "var(--foreground)",
                      "font-size": "11px",
                      "font-family": "var(--font-mono, ui-monospace, monospace)",
                    }}
                  >
                    <For each={props.chains}>
                      {(c) => <option value={String(c)}>{`Chain ${String(c)}`}</option>}
                    </For>
                  </select>
                </Show>
                <Show when={props.explorer}>
                  {(url) => (
                    <IconButton
                      label="Open block explorer"
                      size="xs"
                      onPress={() => window.open(url(), "_blank", "noopener,noreferrer")}
                    >
                      <ExternalLink />
                    </IconButton>
                  )}
                </Show>
                <IconButton label="Close development wallet" size="xs" onPress={() => props.setOpen(false)}>
                  <X />
                </IconButton>
              </div>
            </header>

            <Show when={props.interactive || props.connection() !== undefined}>
              <div
                style={{
                  display: "flex",
                  "flex-direction": "column",
                  gap: "8px",
                  padding: "8px 12px",
                  "border-bottom": "1px solid var(--border)",
                  background: "var(--muted)",
                  "font-size": "12px",
                  "flex-shrink": "0",
                }}
              >
                <Show when={props.connection()}>
                  {(conn) => (
                    <div
                      style={{
                        display: "flex",
                        "align-items": "center",
                        "justify-content": "space-between",
                        gap: "8px",
                      }}
                    >
                      <div style={{ display: "flex", "align-items": "center", gap: "6px", "min-width": "0" }}>
                        <span
                          aria-hidden="true"
                          style={{
                            width: "7px",
                            height: "7px",
                            "border-radius": "9999px",
                            background: "#10b981",
                            "flex-shrink": "0",
                          }}
                        />
                        <span
                          style={{
                            overflow: "hidden",
                            "text-overflow": "ellipsis",
                            "white-space": "nowrap",
                            color: "var(--foreground)",
                          }}
                        >
                          {`Connected · ${String(conn().accounts.length)} ${conn().accounts.length === 1 ? "account" : "accounts"}`}
                        </span>
                      </div>
                      <Button size="xs" variant="ghost" onPress={props.disconnect}>
                        <LogOut aria-hidden="true" />
                        Disconnect
                      </Button>
                    </div>
                  )}
                </Show>
                <Show when={props.interactive}>
                  <Label>
                    <Checkbox isSelected={props.autoApprove()} onChange={props.setAutoApprove} />
                    Auto-approve local transactions this session
                  </Label>
                </Show>
              </div>
            </Show>

            <div style={{ flex: "1 1 auto", "min-height": "0", overflow: "auto" }}>
              <WalletView
                wallet={props.wallet}
                accounts={props.accounts}
                chains={props.chains}
                chain={props.chain()}
                activeAccount={props.activeAccount()}
                onSelectAccount={props.selectAccount}
                networkLabel={props.networkId}
                balances={props.balances}
                total={props.total}
                fund={props.fund}
                explorer={props.explorer ?? undefined}
                transfer={props.transfer}
                version={props.version()}
              />
            </div>
          </section>
        </Show>

        <button
          type="button"
          data-pactbox-dev-wallet="trigger"
          aria-expanded={props.open()}
          aria-label={props.open() ? "Close development wallet" : "Open development wallet"}
          onClick={() => props.setOpen(!props.open())}
          style={{
            display: "inline-flex",
            "align-items": "center",
            gap: "8px",
            height: "38px",
            padding: "0 12px 0 8px",
            "border-radius": "9999px",
            border: "1px solid var(--border)",
            background: "var(--card)",
            color: "var(--foreground)",
            "font-size": "12px",
            "font-weight": "600",
            cursor: "pointer",
            "box-shadow": "0 8px 24px -4px rgba(0, 0, 0, 0.25), 0 0 0 1px rgba(0, 0, 0, 0.04)",
          }}
        >
          <WalletBrandIcon id="dev" size={22} />
          <span>{pillLabel()}</span>
          <span
            style={{
              padding: "1px 6px",
              "border-radius": "9999px",
              background: "var(--muted)",
              color: "var(--muted-foreground)",
              "font-size": "10px",
              "font-family": "var(--font-mono, ui-monospace, monospace)",
            }}
          >
            {`c${String(props.chain())}`}
          </span>
          <span
            aria-hidden="true"
            style={{
              width: "7px",
              height: "7px",
              "border-radius": "9999px",
              background: statusColor(),
            }}
          />
        </button>
      </div>
    </Show>
  );
}

/**
 * Mounts an isolated Shadow DOM host for the development wallet's interactive
 * connect, transaction-signing, and key-unlock dialogs plus an optional
 * floating bottom-right Dev Wallet drawer.
 *
 * Spread the returned `providerOptions` into `createDevWalletProvider` (or
 * `injectDevWalletProvider`) and call `bindProvider(provider)` so account
 * switching and Disconnect in the drawer stay synchronized with the page.
 */
export function mountDevWalletOverlay(options: DevWalletOverlayOptions): DevWalletOverlayHandle {
  const interactive = options.interactive !== false;
  const showOverlay = options.overlay !== false;
  const chains = options.chains.length > 0 ? options.chains : [0];
  const origin = hostOrigin(options.origin);
  const appName = hostAppName(options.appName);
  const autoApproveKey = `pactbox-dev-wallet:auto-approve:${origin}`;
  const persistKey = `pactbox-dev-wallet:session:${origin}:${options.networkId}`;

  const [open, setOpen] = createSignal(false);
  const [chain, setChain] = createSignal(chains[0] ?? 0);
  const [activeAccount, setActiveAccount] = createSignal<string | undefined>(
    defaultAccountName(options.accounts),
  );
  const [connection, setConnection] = createSignal<DevWalletOverlayConnection | undefined>(undefined);
  const [autoApprove, setAutoApproveState] = createSignal(readAutoApprove(autoApproveKey));
  const [pendingCount, setPendingCount] = createSignal(0);
  const [version, setVersion] = createSignal(0);

  let boundProvider: DevWalletOverlayProviderLike | undefined;

  const setAutoApprove = (next: boolean): void => {
    setAutoApproveState(next);
    writeAutoApprove(autoApproveKey, next);
  };

  const bumpVersion = (): void => {
    setVersion((v) => v + 1);
  };

  const selectAccount = (name: string): void => {
    setActiveAccount(name);
    boundProvider?.setActiveAccount?.(name);
  };

  const disconnect = (): void => {
    if (boundProvider !== undefined) {
      void boundProvider.request({ method: "kda_disconnect" }).catch(() => {});
    }
  };

  // Wire wallet-level sealed-key unlock and approval prompts into this Shadow DOM island.
  options.wallet.onApproval(approveSigning);
  options.wallet.onUnlockRequest((names) => requestUnlock(options.wallet, names));

  const stopWalletWatch = options.wallet.onChange(() => {
    bumpVersion();
  });

  const balances =
    options.balances ??
    (async () => new Map<string, (string | null)[]>());
  const total =
    options.total ??
    (async (values: readonly string[]) => sumDecimals(values));

  const fund =
    options.fund === undefined
      ? undefined
      : async (request: WalletFundRequest): Promise<void> => {
          await options.fund!(request);
          bumpVersion();
        };

  const transfer =
    options.transfer === undefined
      ? undefined
      : async (request: WalletTransferRequest): Promise<void> => {
          await options.transfer!(request);
          bumpVersion();
        };

  const host = document.createElement("div");
  host.setAttribute("data-pactbox-dev-wallet-host", "");
  host.style.cssText = "position:fixed;top:0;left:0;width:0;height:0;z-index:2147483640;";
  const appendHost = () => {
    if (!host.parentNode && document.body) {
      document.body.append(host);
    }
  };
  let waitingForBody = false;
  if (document.body) {
    appendHost();
  } else {
    waitingForBody = true;
    document.addEventListener("DOMContentLoaded", appendHost, { once: true });
  }

  const island = mountIsland(
    host,
    { theme: options.theme },
    () => (
      <DevWalletFloatingOverlay
        theme={options.theme}
        showOverlay={showOverlay}
        open={open}
        setOpen={setOpen}
        pendingCount={pendingCount}
        connection={connection}
        autoApprove={autoApprove}
        setAutoApprove={setAutoApprove}
        interactive={interactive}
        chain={chain}
        setChain={setChain}
        chains={chains}
        activeAccount={activeAccount}
        selectAccount={selectAccount}
        disconnect={disconnect}
        wallet={options.wallet}
        accounts={options.accounts}
        networkId={options.networkId}
        explorer={options.explorer}
        balances={balances}
        total={total}
        fund={fund}
        transfer={transfer}
        version={version}
      />
    ),
    walletIsland<{ readonly theme?: WalletUiTheme | WalletThemePresetName }>(),
  );

  const onConnectRequest = !interactive
    ? undefined
    : async (req: DevWalletOverlayConnectRequest): Promise<readonly Account[] | null> => {
        if (isSilentOverride()) return req.accounts;
        setPendingCount((n) => n + 1);
        try {
          return await requestConnection({
            ...req,
            appName: req.appName ?? appName,
            preferredAccount: activeAccount(),
          });
        } finally {
          setPendingCount((n) => Math.max(0, n - 1));
        }
      };

  const onSignRequest = !interactive
    ? undefined
    : async (req: DevWalletOverlaySignRequest): Promise<boolean> => {
        if (isSilentOverride()) return true;
        if (autoApprove() && req.reviews.every((r) => r.verdict === "silent")) {
          return true;
        }
        const first = req.reviews[0];
        let senderLabel: string | undefined;
        let senderBalance: string | null | undefined;
        let onFundSender: (() => Promise<string | null>) | undefined;
        if (first !== undefined) {
          const matched = options.accounts.find(
            (a) => a.account === first.sender || a.name === first.sender,
          );
          senderLabel =
            matched?.name ??
            first.signers.find((s) => s.held !== null)?.held ??
            undefined;
          const chainNum = Number.parseInt(first.chain, 10);
          if (Number.isFinite(chainNum)) {
            if (options.readBalance !== undefined) {
              try {
                senderBalance = await options.readBalance(first.sender, chainNum);
              } catch {
                senderBalance = undefined;
              }
            }
            const fundKey =
              matched?.keysetKey ??
              matched?.public ??
              (/^[kq]:/.test(first.sender) ? "" : undefined);
            if (fund !== undefined && fundKey !== undefined) {
              onFundSender = async () => {
                await fund({
                  account: first.sender,
                  keys: fundKey === "" ? [] : [fundKey],
                  chain: chainNum,
                  amount: FUND_AMOUNT,
                });
                if (options.readBalance !== undefined) {
                  try {
                    const updated = await options.readBalance(first.sender, chainNum);
                    return updated ?? FUND_AMOUNT;
                  } catch {
                    return FUND_AMOUNT;
                  }
                }
                return FUND_AMOUNT;
              };
            }
          }
        }
        setPendingCount((n) => n + 1);
        try {
          const res = await approveExternalSigning({
            origin: req.origin,
            appName: req.appName ?? appName,
            reviews: req.reviews,
            senderLabel,
            senderBalance,
            onFundSender,
          });
          if (res.autoApprove) setAutoApprove(true);
          return res.approved;
        } finally {
          setPendingCount((n) => Math.max(0, n - 1));
          bumpVersion();
        }
      };

  const providerOptions: DevWalletOverlayProviderOptions = {
    origin,
    appName,
    persistKey,
    ...(activeAccount() !== undefined ? { activeAccount: activeAccount() } : {}),
    ...(onConnectRequest !== undefined ? { onConnectRequest } : {}),
    ...(onSignRequest !== undefined ? { onSignRequest } : {}),
    onConnectionChange: (next) => {
      setConnection(next);
      if (next && next.accounts[0]) {
        setActiveAccount(next.accounts[0].label ?? next.accounts[0].accountName);
      }
    },
  };

  return {
    providerOptions,
    bindProvider(provider: DevWalletOverlayProviderLike): void {
      boundProvider = provider;
    },
    bumpVersion,
    open: () => setOpen(true),
    close: () => setOpen(false),
    dispose(): void {
      if (waitingForBody) {
        document.removeEventListener("DOMContentLoaded", appendHost);
      }
      stopWalletWatch();
      island();
      host.remove();
      boundProvider = undefined;
    },
  };
}

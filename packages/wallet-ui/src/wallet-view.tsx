import {
  ActionMenu,
  Button,
  FileDropZone,
  FormDialog,
  IconButton,
  InlineAlert,
  confirm,
  setServerErrors,
  useArcForm,
} from "@barqjs/arc";
import {
  type Child,
  For,
  Show,
  createEffect,
  createSignal,
  onSettled,
} from "@barqjs/core";
import { Check } from "@barqjs/lucide/icons/check";
import { ChevronRight } from "@barqjs/lucide/icons/chevron-right";
import { Copy } from "@barqjs/lucide/icons/copy";
import { Download } from "@barqjs/lucide/icons/download";
import { HandCoins } from "@barqjs/lucide/icons/hand-coins";
import { KeyRound } from "@barqjs/lucide/icons/key-round";
import { Lock } from "@barqjs/lucide/icons/lock";
import { LockOpen } from "@barqjs/lucide/icons/lock-open";
import { Plus } from "@barqjs/lucide/icons/plus";
import { Send } from "@barqjs/lucide/icons/send";
import { Trash2 } from "@barqjs/lucide/icons/trash-2";
import { toast } from "@barqjs/ui/sonner";
import { Switch } from "@barqjs/ui/switch";
import {
  type DevAccount,
  type DevWallet,
  type HeldKey,
  type StoredRecord,
  TESTNET,
  type WalletLogEntry,
} from "@pact-toolbox/dev-wallet";

import { walletStyles } from "./styles.ts";

/** What the faucet gives a request, as Kadena's own wallet asks for. */
export const FUND_AMOUNT = "20.0";

export interface WalletTransferRequest {
  readonly from: string;
  readonly fromKey: string;
  readonly to: string;
  readonly amount: string;
  readonly chain: number;
}

export interface WalletViewProps {
  wallet: DevWallet;
  /** The local network's development accounts. */
  accounts: readonly DevAccount[];
  chains: readonly number[];
  /** The chain the host calls on, which Fund funds. */
  chain: number;
  /** Currently active signer account name (highlighted and selectable when `onSelectAccount` is provided). */
  activeAccount?: string;
  /** Called when the user selects an account row as the active signer. */
  onSelectAccount?: (name: string) => void;
  /** Optional short network badge label shown in the active account summary card. */
  networkLabel?: string;
  /** Each account's balance on each of `chains`, `null` where it has none. */
  balances: (
    accounts: readonly string[],
  ) => Promise<ReadonlyMap<string, (string | null)[]>>;
  /** The sum of balances as Pact adds decimals. */
  total: (values: readonly string[]) => Promise<string | null>;
  /**
   * Funds `account` from the faucet on `chain`, a new account guarded by
   * `key`; absent where the network has no faucet the host reaches.
   */
  fund?: (account: string, key: string, chain: number) => Promise<void>;
  /**
   * Optional KDA transfer handler; when provided, enables the Send KDA dialog.
   */
  transfer?: (request: WalletTransferRequest) => Promise<void>;
  /** Moves whenever the chains' state may have changed. */
  version: number;
}

/** One row of the wallet: a key it can sign with, open or still sealed. */
interface Row {
  name: string;
  public: string;
  account: string;
  dev: boolean;
  open: boolean;
}

function outcomeDotClass(outcome: WalletLogEntry["outcome"]): string {
  switch (outcome) {
    case "signed":
      return walletStyles.statusDot;
    case "refused":
      return `${walletStyles.statusDot} ${walletStyles.statusDotDanger}`;
    case "no key":
      return `${walletStyles.statusDot} ${walletStyles.statusDotSealed}`;
    case "declined":
    default:
      return `${walletStyles.statusDot} ${walletStyles.statusDotMuted}`;
  }
}

function CollapsibleSection(props: {
  title: string;
  count?: number;
  defaultOpen?: boolean;
  first?: boolean;
  bodyClass?: string;
  action?: Child;
  children: Child;
}) {
  const [open, setOpen] = createSignal(props.defaultOpen ?? true);
  return (
    <section
      class={
        props.first === true
          ? `${walletStyles.section} ${walletStyles.sectionFirst}`
          : walletStyles.section
      }
      aria-label={props.title}
    >
      <div class={walletStyles.sectionHeader}>
        <button
          type="button"
          class={walletStyles.sectionTrigger}
          aria-expanded={open()}
          onClick={() => setOpen((v) => !v)}
        >
          <ChevronRight
            class={
              open()
                ? `${walletStyles.sectionChevron} ${walletStyles.sectionChevronOpen}`
                : walletStyles.sectionChevron
            }
            aria-hidden="true"
          />
          <span class={walletStyles.sectionTitle}>{props.title}</span>
          <Show when={props.count !== undefined}>
            <span class={walletStyles.sectionCount}>{props.count}</span>
          </Show>
        </button>
        <Show when={props.action !== undefined}>
          <div class={walletStyles.sectionActions}>{props.action}</div>
        </Show>
      </div>
      <Show when={open()}>
        <div
          class={
            props.bodyClass
              ? `${walletStyles.sectionBody} ${props.bodyClass}`
              : walletStyles.sectionBody
          }
        >
          {props.children}
        </div>
      </Show>
    </section>
  );
}

function downloadJson(filename: string, contents: string): void {
  const blob = new Blob([contents], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function shortTime(ms: number): string {
  try {
    return new Date(ms).toLocaleTimeString([], {
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    });
  } catch {
    return "";
  }
}

const short = (account: string): string =>
  account.length > 20
    ? `${account.slice(0, 10)}…${account.slice(-6)}`
    : account;

const COMPACT = new Intl.NumberFormat("en", {
  notation: "compact",
  maximumFractionDigits: 2,
});

/** A balance in a few characters; the exact one is in the breakdown and the title. */
const compact = (balance: string | undefined): string => {
  if (balance === undefined || balance === "") return "";
  const numeric = Number(balance);
  return Number.isFinite(numeric) ? COMPACT.format(numeric) : balance;
};

/**
 * The development wallet panel: active account summary, sealed keystore keys,
 * local development accounts with per-chain balances, signing log, and settings.
 */
export function WalletView(props: WalletViewProps) {
  const [held, setHeld] = createSignal<readonly HeldKey[]>(props.wallet.held);
  const [records, setRecords] = createSignal<readonly StoredRecord[]>([]);
  const [log, setLog] = createSignal<readonly WalletLogEntry[]>([]);
  const [testnet, setTestnet] = createSignal(props.wallet.testnet);
  const [balances, setBalances] = createSignal<
    ReadonlyMap<string, (string | null)[]>
  >(new Map());
  const [totals, setTotals] = createSignal<ReadonlyMap<string, string>>(
    new Map(),
  );
  const [expanded, setExpanded] = createSignal<ReadonlySet<string>>(new Set());
  const [funding, setFunding] = createSignal<string | undefined>();
  const [copiedAddr, setCopiedAddr] = createSignal<string | undefined>();
  const [showAllHistory, setShowAllHistory] = createSignal(false);
  const [unlocking, setUnlocking] = createSignal(false);
  const [creating, setCreating] = createSignal(false);
  const [importing, setImporting] = createSignal(false);
  const [importingSecret, setImportingSecret] = createSignal(false);
  const [sendingFrom, setSendingFrom] = createSignal<Row | undefined>();
  const [problem, setProblem] = createSignal<string | undefined>();

  async function reread(): Promise<void> {
    setHeld(props.wallet.held);
    setLog([...props.wallet.log].reverse());
    setTestnet(props.wallet.testnet);
    setRecords(await props.wallet.records());
  }
  onSettled(() => {
    void reread();
    return props.wallet.onChange(() => void reread());
  });

  function rows(): Row[] {
    const open = new Map(held().map((k) => [k.public, k]));
    const own = records().map((r) => ({
      name: r.name,
      public: r.public,
      account: `k:${r.public}`,
      dev: false,
      open: open.has(r.public),
    }));
    const dev = props.accounts.map((a) => ({
      name: a.name,
      public: a.public,
      account: a.account,
      dev: true,
      open: true,
    }));
    return [...own, ...dev];
  }

  function activeRow(): Row | undefined {
    const all = rows();
    if (all.length === 0) return undefined;
    if (props.activeAccount) {
      const found = all.find(
        (r) => r.name === props.activeAccount || r.account === props.activeAccount,
      );
      if (found) return found;
    }
    return all[0];
  }

  function chainBalanceOf(account: string): string | null | undefined {
    const idx = props.chains.indexOf(props.chain);
    if (idx < 0) return undefined;
    return balances().get(account)?.[idx];
  }

  let balanceReqId = 0;
  createEffect(
    () => [props.version, rows().map((r) => r.account)] as const,
    ([, accounts]) => {
      const reqId = ++balanceReqId;
      void props
        .balances(accounts)
        .then(async (found) => {
          if (reqId !== balanceReqId) return;
          setBalances(found);
          const sums = await Promise.all(
            accounts.map(async (a) => {
              const each = (found.get(a) ?? []).filter(
                (b): b is string => b !== null,
              );
              return [
                a,
                each.length === 0 ? "" : ((await props.total(each)) ?? ""),
              ] as const;
            }),
          );
          if (reqId !== balanceReqId) return;
          setTotals(new Map(sums));
        })
        .catch(() => {
          // Ignore transient balance fetch errors; next version tick retries.
        });
    },
  );

  const sealed = (): string[] =>
    rows().flatMap((r) => (!r.dev && !r.open ? [r.name] : []));
  const anyOpen = (): boolean => rows().some((r) => !r.dev && r.open);

  const unlockForm = useArcForm(() => ({
    defaultValues: { key: "", passphrase: "" },
    onSubmit: async ({ value, formApi }) => {
      try {
        await props.wallet.unlock(value.key, value.passphrase);
        setUnlocking(false);
        formApi.reset();
      } catch (error) {
        setServerErrors(formApi, {
          fields: { passphrase: String(error).replace(/^Error: /, "") },
        });
      }
    },
  }));

  function openUnlock(keyName?: string): void {
    unlockForm.setFieldValue("key", keyName ?? sealed()[0] ?? "");
    unlockForm.setFieldValue("passphrase", "");
    setUnlocking(true);
  }

  const importForm = useArcForm(() => ({
    defaultValues: {},
    onSubmit: async () => {
      setProblem(undefined);
      setImporting(false);
    },
  }));

  const createForm = useArcForm(() => ({
    defaultValues: { name: "", passphrase: "" },
    onSubmit: async ({ value, formApi }) => {
      try {
        await props.wallet.create(value.name, value.passphrase);
        toast.success(`Created key ${value.name}`);
        setCreating(false);
        formApi.reset();
      } catch (error) {
        setServerErrors(formApi, {
          form: String(error).replace(/^Error: /, ""),
        });
      }
    },
  }));

  const secretForm = useArcForm(() => ({
    defaultValues: { name: "", secret: "", passphrase: "" },
    onSubmit: async ({ value, formApi }) => {
      const secret = value.secret.trim();
      if (!/^[0-9a-fA-F]{64}$/.test(secret)) {
        setServerErrors(formApi, {
          fields: { secret: "Enter a 64-character hex Ed25519 secret key." },
        });
        return;
      }
      try {
        await props.wallet.create(value.name, value.passphrase, secret);
        toast.success(`Imported key ${value.name}`);
        setImportingSecret(false);
        formApi.reset();
      } catch (error) {
        setServerErrors(formApi, {
          form: String(error).replace(/^Error: /, ""),
        });
      }
    },
  }));

  const sendForm = useArcForm(() => ({
    defaultValues: { to: "", amount: "1.0", chain: String(props.chain) },
    onSubmit: async ({ value, formApi }) => {
      const from = sendingFrom();
      if (!from || props.transfer === undefined) return;
      const recipient = value.to.trim();
      const amount = value.amount.trim();
      const chainNum = Number(value.chain);
      if (!recipient) {
        setServerErrors(formApi, {
          fields: { to: "Enter a recipient account (e.g. k:... or bob)." },
        });
        return;
      }
      if (!/^\d+(\.\d+)?$/.test(amount) || Number(amount) <= 0) {
        setServerErrors(formApi, {
          fields: { amount: "Enter a positive KDA amount (e.g. 1.0)." },
        });
        return;
      }
      try {
        await props.transfer({
          from: from.account,
          fromKey: from.public,
          to: recipient,
          amount,
          chain: Number.isFinite(chainNum) ? chainNum : props.chain,
        });
        toast.success(`Sent ${amount} KDA to ${short(recipient)} on chain ${String(chainNum)}`);
        setSendingFrom(undefined);
        formApi.reset();
      } catch (error) {
        setServerErrors(formApi, {
          form: String(error).replace(/^Error: /, ""),
        });
      }
    },
  }));

  function openSend(row: Row): void {
    const fallbackRecipient =
      rows().find((r) => r.account !== row.account)?.account ?? "";
    sendForm.setFieldValue("to", fallbackRecipient);
    sendForm.setFieldValue("amount", "1.0");
    sendForm.setFieldValue("chain", String(props.chain));
    setSendingFrom(row);
  }

  async function exportSingleKey(name: string): Promise<void> {
    try {
      const json = await props.wallet.exportRecord(name);
      downloadJson(`${name}.pact-key.json`, json);
      toast.success(`Exported ${name}.pact-key.json`);
    } catch (error) {
      toast.error(`Exporting ${name} failed`, {
        description: String(error).replace(/^Error: /, ""),
      });
    }
  }

  async function exportAllKeys(): Promise<void> {
    try {
      const all = await props.wallet.records();
      if (all.length === 0) {
        toast("No wallet keys to export yet");
        return;
      }
      const bundle = JSON.stringify(
        {
          format: "pact-toolbox-wallet-bundle",
          version: 1,
          exportedAt: new Date().toISOString(),
          keys: all.map((r) => JSON.parse(r.record) as unknown),
        },
        null,
        2,
      );
      downloadJson("pact-wallet-keys.json", bundle);
      toast.success(`Exported ${String(all.length)} sealed key${all.length === 1 ? "" : "s"}`);
    } catch (error) {
      toast.error("Export failed", {
        description: String(error).replace(/^Error: /, ""),
      });
    }
  }

  async function importFiles(files: File[]): Promise<void> {
    setProblem(undefined);
    let importedCount = 0;
    for (const file of files) {
      try {
        const text = await file.text();
        let parsed: unknown;
        try {
          parsed = JSON.parse(text);
        } catch {
          parsed = null;
        }
        if (
          parsed !== null &&
          typeof parsed === "object" &&
          "keys" in parsed &&
          Array.isArray((parsed as { keys?: unknown }).keys)
        ) {
          for (const entry of (parsed as { keys: unknown[] }).keys) {
            await props.wallet.import(JSON.stringify(entry));
            importedCount++;
          }
        } else {
          await props.wallet.import(text);
          importedCount++;
        }
      } catch (error) {
        setProblem(`${file.name}: ${String(error).replace(/^Error: /, "")}`);
        return;
      }
    }
    if (importedCount > 0) {
      toast.success(`Imported ${String(importedCount)} key${importedCount === 1 ? "" : "s"}`);
    }
    setImporting(false);
  }

  async function toggleTestnet(on: boolean): Promise<void> {
    if (on) {
      const sure = await confirm({
        title: `Sign for ${TESTNET}?`,
        description: `${TESTNET} is a public network: what this wallet signs there is sent for real, and its keys live in this browser. Development accounts still sign on the local network only.`,
        confirmLabel: `Turn on ${TESTNET}`,
        tone: "danger",
      });
      if (!sure) {
        setTestnet(props.wallet.testnet);
        return;
      }
    }
    await props.wallet.setTestnet(on);
  }

  async function fund(row: Row, chain: number): Promise<void> {
    if (props.fund === undefined) return;
    setFunding(`${row.account}@${String(chain)}`);
    try {
      await props.fund(row.account, row.public, chain);
      toast.success(
        `${FUND_AMOUNT} KDA to ${row.name} on chain ${String(chain)}`,
      );
    } catch (error) {
      toast.error(`Funding ${row.name} failed`, {
        description: String(error).replace(/^Error: /, ""),
      });
    } finally {
      setFunding(undefined);
    }
  }

  function copyAddress(account: string): void {
    void navigator.clipboard?.writeText(account).catch(() => {});
    setCopiedAddr(account);
    setTimeout(() => {
      if (copiedAddr() === account) setCopiedAddr(undefined);
    }, 1500);
  }

  function toggle(account: string): void {
    const next = new Set(expanded());
    if (!next.delete(account)) next.add(account);
    setExpanded(next);
  }

  function isRowActive(row: Row): boolean {
    if (!props.activeAccount) return false;
    return row.name === props.activeAccount || row.account === props.activeAccount;
  }

  function fundButton(row: Row, chain: number) {
    return (
      <IconButton
        label={`Fund ${row.name} with ${FUND_AMOUNT} KDA on chain ${String(chain)}`}
        size="xs"
        variant="ghost"
        isDisabled={props.fund === undefined || funding() !== undefined}
        onPress={() => void fund(row, chain)}
      >
        <HandCoins />
      </IconButton>
    );
  }

  function breakdown(row: Row) {
    return (
      <div
        class={walletStyles.breakdown}
        role="group"
        aria-label={`${row.name} by chain`}
      >
        <For each={props.chains}>
          {(chain, i) => {
            const raw = () => balances().get(row.account)?.[i()];
            return (
              <div class={walletStyles.breakdownRow}>
                <span class={walletStyles.breakdownChain}>{`Ch ${String(chain)}`}</span>
                <span class={walletStyles.breakdownVal} title={raw() ?? ""}>
                  {raw() ? `${compact(raw() ?? undefined)} KDA` : "—"}
                </span>
                <Show when={props.fund !== undefined}>
                  <button
                    type="button"
                    class={walletStyles.breakdownFund}
                    aria-label={`Fund ${row.name} with ${FUND_AMOUNT} KDA on chain ${String(chain)}`}
                    title={`+${FUND_AMOUNT} KDA on chain ${String(chain)}`}
                    disabled={funding() !== undefined}
                    onClick={() => void fund(row, chain)}
                  >
                    <HandCoins aria-hidden="true" />
                  </button>
                </Show>
              </div>
            );
          }}
        </For>
      </div>
    );
  }

  const ownRows = () => rows().filter((r) => !r.dev);
  const devRows = () => rows().filter((r) => r.dev);
  const visibleLog = () => (showAllHistory() ? log() : log().slice(0, 25));

  function renderAccountRow(r: Row) {
    const active = () => isRowActive(r);
    const bal = () => totals().get(r.account);
    const isOpen = () => expanded().has(r.account);
    const showHint = r.account !== r.name;

    const mainContent = () => (
      <>
        <span class={walletStyles.rowName} title={r.name}>
          {r.name}
        </span>
        <Show when={active()}>
          <Check aria-label="active signer" class={walletStyles.activeGlyph} />
        </Show>
        <Show when={!r.dev && !r.open}>
          <Lock aria-label="sealed" class={walletStyles.glyph} />
        </Show>
        <Show when={showHint}>
          <span class={walletStyles.rowAddrHint} title={r.account}>
            {short(r.account)}
          </span>
        </Show>
      </>
    );

    return (
      <div class={walletStyles.accountGroup}>
        <div
          class={walletStyles.accountRow}
          data-slot="wallet-row"
          data-active={active() ? "" : undefined}
        >
          <button
            type="button"
            class={walletStyles.chevronBtn}
            aria-expanded={isOpen()}
            aria-label={`${r.name} balances by chain`}
            onClick={(e: MouseEvent) => {
              e.stopPropagation();
              toggle(r.account);
            }}
          >
            <ChevronRight
              class={
                isOpen()
                  ? `${walletStyles.sectionChevron} ${walletStyles.sectionChevronOpen}`
                  : walletStyles.sectionChevron
              }
              aria-hidden="true"
            />
          </button>
          <Show
            when={props.onSelectAccount !== undefined}
            fallback={
              <div class={walletStyles.rowMainStatic}>{mainContent()}</div>
            }
          >
            <button
              type="button"
              class={walletStyles.rowMainBtn}
              aria-pressed={active()}
              onClick={() => props.onSelectAccount?.(r.name)}
            >
              {mainContent()}
            </button>
          </Show>
          <span
            class={
              active()
                ? `${walletStyles.rowMeta} ${walletStyles.rowMetaActive}`
                : walletStyles.rowMeta
            }
            title={bal() ?? ""}
          >
            {bal() ? `${compact(bal())} KDA` : "—"}
          </span>
          <div class={walletStyles.rowActions}>
            <Show when={props.fund !== undefined}>{fundButton(r, props.chain)}</Show>
            <ActionMenu
              label={`${r.name} actions`}
              size="xs"
              actions={[
                ...(props.onSelectAccount && !active()
                  ? [
                      {
                        id: "use",
                        label: "Set as active signer",
                        icon: <Check />,
                        onAction: () => props.onSelectAccount?.(r.name),
                      },
                    ]
                  : []),
                ...(!r.dev && !r.open
                  ? [
                      {
                        id: "unlock",
                        label: "Unlock key",
                        icon: <LockOpen />,
                        onAction: () => openUnlock(r.name),
                      },
                    ]
                  : []),
                ...(props.transfer !== undefined
                  ? [
                      {
                        id: "send",
                        label: "Send KDA",
                        icon: <Send />,
                        onAction: () => openSend(r),
                      },
                    ]
                  : []),
                {
                  id: "copy",
                  label: "Copy account",
                  icon: <Copy />,
                  onAction: () => copyAddress(r.account),
                },
                {
                  id: "copy-pub",
                  label: "Copy public key",
                  icon: <KeyRound />,
                  onAction: () => {
                    void navigator.clipboard?.writeText(r.public).catch(() => {});
                    toast("Copied public key");
                  },
                },
                ...(r.dev
                  ? []
                  : [
                      {
                        id: "export",
                        label: "Export key file",
                        icon: <Download />,
                        onAction: () => void exportSingleKey(r.name),
                      },
                      {
                        id: "forget",
                        label: "Forget",
                        icon: <Trash2 />,
                        tone: "danger",
                        confirm: {
                          title: `Forget ${r.name}?`,
                          description:
                            "Its sealed record leaves this browser. Export a copy of the key file first if you need it again.",
                        },
                        onAction: () => props.wallet.forget(r.name),
                      } as const,
                    ]),
              ]}
            />
          </div>
        </div>
        <Show when={isOpen()}>{breakdown(r)}</Show>
      </div>
    );
  }

  return (
    <>
      <div class={walletStyles.header}>
        <span class={walletStyles.headerTitle}>Wallet</span>
        <div class={walletStyles.headerActions}>
          <Show when={sealed().length > 0}>
            <IconButton
              label="Unlock key"
              size="xs"
              variant="ghost"
              onPress={() => openUnlock()}
            >
              <LockOpen />
            </IconButton>
          </Show>
          <Show when={anyOpen()}>
            <IconButton
              label="Lock wallet"
              size="xs"
              variant="ghost"
              onPress={() => void props.wallet.lock()}
            >
              <Lock />
            </IconButton>
          </Show>
          <button
            type="button"
            class={walletStyles.headerBtn}
            onClick={() => setCreating(true)}
            title="Create a new sealed wallet key"
          >
            <Plus aria-hidden="true" />
            <span>Key</span>
          </button>
          <ActionMenu
            label="Key management actions"
            size="xs"
            actions={[
              {
                id: "new",
                label: "New key…",
                icon: <KeyRound />,
                onAction: () => setCreating(true),
              },
              {
                id: "import",
                label: "Import key file (.json)",
                onAction: () => setImporting(true),
              },
              {
                id: "import-secret",
                label: "Import secret key (hex)",
                onAction: () => setImportingSecret(true),
              },
              ...(records().length > 0
                ? [
                    {
                      id: "export-all",
                      label: "Export all keys (.json)",
                      icon: <Download />,
                      onAction: () => void exportAllKeys(),
                    },
                  ]
                : []),
            ]}
          />
        </div>
      </div>

      <div class={walletStyles.scroll}>
        <Show when={activeRow()}>
          {(current) => {
            const total = () => totals().get(current().account);
            const onChain = () => chainBalanceOf(current().account);
            const hasBothActions = () =>
              props.transfer !== undefined && props.fund !== undefined;
            return (
              <div class={walletStyles.summaryStrip}>
                <div class={walletStyles.summaryTop}>
                  <div class={walletStyles.summaryIdentity}>
                    <span
                      class={
                        current().open
                          ? walletStyles.statusDot
                          : `${walletStyles.statusDot} ${walletStyles.statusDotSealed}`
                      }
                      aria-hidden="true"
                    />
                    <span class={walletStyles.summaryName}>{current().name}</span>
                  </div>
                  <span class={walletStyles.summaryTag}>
                    {props.networkLabel ??
                      (current().dev ? "Local dev" : current().open ? "Unlocked" : "Sealed")}
                  </span>
                </div>

                <div>
                  <button
                    type="button"
                    class={walletStyles.summaryAddrBtn}
                    title={`Copy ${current().account}`}
                    onClick={() => copyAddress(current().account)}
                  >
                    <span class={walletStyles.summaryAddrText}>
                      {short(current().account)}
                    </span>
                    {copiedAddr() === current().account ? (
                      <Check aria-hidden="true" />
                    ) : (
                      <Copy aria-hidden="true" />
                    )}
                  </button>
                </div>

                <div class={walletStyles.summaryBalance}>
                  <span class={walletStyles.summaryBalanceValue} title={total() ?? ""}>
                    {total() ? `${compact(total())} KDA` : "0 KDA"}
                  </span>
                  <span class={walletStyles.summaryBalanceSub}>
                    {`Chain ${String(props.chain)} · ${onChain() ? compact(onChain() ?? undefined) : "0"} KDA`}
                  </span>
                </div>

                <Show when={props.transfer !== undefined || props.fund !== undefined}>
                  <div
                    class={
                      hasBothActions()
                        ? walletStyles.summaryActionsGrid
                        : walletStyles.summaryActionsSingle
                    }
                  >
                    <Show when={props.transfer !== undefined}>
                      <Button
                        size="xs"
                        variant="outline"
                        onPress={() => openSend(current())}
                      >
                        <Send aria-hidden="true" />
                        Send
                      </Button>
                    </Show>
                    <Show when={props.fund !== undefined}>
                      <Button
                        size="xs"
                        variant="secondary"
                        isDisabled={funding() !== undefined}
                        onPress={() => void fund(current(), props.chain)}
                      >
                        <HandCoins aria-hidden="true" />
                        +20 KDA
                      </Button>
                    </Show>
                  </div>
                </Show>
              </div>
            );
          }}
        </Show>

        <Show when={ownRows().length > 0}>
          <CollapsibleSection
            title="Wallet keys"
            count={ownRows().length}
            first
            bodyClass={walletStyles.sectionBodyScroll}
          >
            <For each={ownRows()}>{(r) => renderAccountRow(r)}</For>
          </CollapsibleSection>
        </Show>

        <Show when={devRows().length > 0}>
          <CollapsibleSection
            title="Dev accounts"
            count={devRows().length}
            first={ownRows().length === 0}
            bodyClass={walletStyles.sectionBodyScroll}
          >
            <For each={devRows()}>{(r) => renderAccountRow(r)}</For>
          </CollapsibleSection>
        </Show>

        <CollapsibleSection
          title="Signing history"
          count={log().length}
          bodyClass={walletStyles.sectionBodyHistory}
          action={
            <Show when={log().length > 0}>
              <Button
                size="xs"
                variant="ghost"
                onPress={() => {
                  setShowAllHistory(false);
                  props.wallet.clearLog();
                }}
              >
                Clear
              </Button>
            </Show>
          }
        >
          <Show
            when={log().length > 0}
            fallback={<p class={walletStyles.sectionEmpty}>Nothing signed yet.</p>}
          >
            <For each={visibleLog()}>
              {(e) => {
                const headline = e.code
                  ? e.code.replace(/\s+/g, " ").trim()
                  : short(e.hash);
                const detailTooltip = [
                  e.sender ? `Sender: ${e.sender}` : null,
                  e.code ? `Code: ${e.code}` : null,
                  e.reason ? `Reason: ${e.reason}` : null,
                ]
                  .filter(Boolean)
                  .join("\n");
                const copyValue = e.code || e.hash;
                return (
                  <div class={walletStyles.historyRow} data-slot="wallet-row">
                    <span class={walletStyles.historyDotWrap} title={e.outcome}>
                      <span
                        class={outcomeDotClass(e.outcome)}
                        role="img"
                        aria-label={e.outcome}
                      />
                    </span>
                    <div class={walletStyles.historyMain}>
                      <div class={walletStyles.historyTop}>
                        <span
                          class={walletStyles.historyCode}
                          title={detailTooltip || e.hash}
                        >
                          {headline}
                        </span>
                        <span
                          class={walletStyles.historyTime}
                          title={new Date(e.time).toLocaleString()}
                        >
                          {shortTime(e.time)}
                        </span>
                      </div>
                      <span
                        class={walletStyles.historySub}
                        title={detailTooltip || undefined}
                      >
                        {`${e.outcome}${e.silent ? " · silent" : ""} · ${e.network ?? "local"} ch ${e.chain}`}
                      </span>
                    </div>
                    <div class={walletStyles.rowActions}>
                      <IconButton
                        label="Copy signed expression"
                        size="xs"
                        variant="ghost"
                        onPress={() => {
                          void navigator.clipboard?.writeText(copyValue).catch(() => {});
                          toast("Copied signed expression");
                        }}
                      >
                        <Copy />
                      </IconButton>
                    </div>
                  </div>
                );
              }}
            </For>
            <Show when={!showAllHistory() && log().length > 25}>
              <button
                type="button"
                class={walletStyles.showMoreBtn}
                onClick={() => setShowAllHistory(true)}
              >
                {`Show all ${String(log().length)} entries`}
              </button>
            </Show>
          </Show>
        </CollapsibleSection>

        <CollapsibleSection title="Settings" defaultOpen={false}>
          <div class={walletStyles.settingRowCompact}>
            <div class={walletStyles.settingText}>
              <span class={walletStyles.settingLabel}>{`Sign for ${TESTNET}`}</span>
              <span class={walletStyles.settingHint}>
                Local network is always enabled; mainnet is never signed.
              </span>
            </div>
            <Switch
              size="sm"
              aria-label={`Sign for ${TESTNET}`}
              checked={testnet()}
              onCheckedChange={toggleTestnet}
            />
          </div>
        </CollapsibleSection>
      </div>
      <FormDialog
        form={unlockForm}
        heading="Unlock a key"
        description="It opens in the wallet's worker until the wallet locks."
        submitLabel="Unlock"
        open={unlocking()}
        onOpenChange={setUnlocking}
      >
        <Show when={sealed().length > 1}>
          <unlockForm.AppField name="key">
            {(field) => (
              <field.SelectField
                label="Key"
                options={sealed().map((name) => ({ value: name, label: name }))}
              />
            )}
          </unlockForm.AppField>
        </Show>
        <unlockForm.AppField name="passphrase">
          {(field) => (
            <field.PasswordField
              label={
                sealed().length > 1
                  ? "Passphrase"
                  : `Passphrase for ${unlockForm.state.values.key}`
              }
            />
          )}
        </unlockForm.AppField>
      </FormDialog>
      <FormDialog
        form={createForm}
        heading="New key"
        description="Sealed in this browser with a passphrase, in pact's keystore format."
        submitLabel="Create"
        open={creating()}
        onOpenChange={setCreating}
      >
        <createForm.AppField name="name">
          {(field) => <field.IdentifierField label="Name" convention="kebab" />}
        </createForm.AppField>
        <createForm.AppField name="passphrase">
          {(field) => (
            <field.PasswordField
              label="Passphrase"
              autoComplete="new-password"
            />
          )}
        </createForm.AppField>
      </FormDialog>
      <FormDialog
        form={importForm}
        heading="Import a key file"
        description="A pact keystore (.json) or exported wallet bundle; keys stay sealed with their passphrases."
        submitLabel="Done"
        open={importing()}
        onOpenChange={setImporting}
      >
        <FileDropZone
          title="Drop a key file"
          browseLabel="Choose a key file"
          accept={[".json", "application/json"]}
          onFiles={(files) => void importFiles(files)}
        />
        <Show when={problem()}>
          {(message) => <InlineAlert tone="danger">{message()}</InlineAlert>}
        </Show>
      </FormDialog>
      <FormDialog
        form={secretForm}
        heading="Import secret key"
        description="Seals an existing 64-character hex Ed25519 secret key under a passphrase in this browser."
        submitLabel="Import"
        open={importingSecret()}
        onOpenChange={setImportingSecret}
      >
        <secretForm.AppField name="name">
          {(field) => <field.IdentifierField label="Name" convention="kebab" />}
        </secretForm.AppField>
        <secretForm.AppField name="secret">
          {(field) => (
            <field.PasswordField
              label="Secret key (64 hex chars)"
              autoComplete="new-password"
            />
          )}
        </secretForm.AppField>
        <secretForm.AppField name="passphrase">
          {(field) => (
            <field.PasswordField
              label="Passphrase"
              autoComplete="new-password"
            />
          )}
        </secretForm.AppField>
      </FormDialog>
      <FormDialog
        form={sendForm}
        heading={sendingFrom() ? `Send KDA from ${sendingFrom()!.name}` : "Send KDA"}
        description="Calls coin.transfer on the active network and signs with the selected account."
        submitLabel="Send"
        open={sendingFrom() !== undefined}
        onOpenChange={(open) => {
          if (!open) setSendingFrom(undefined);
        }}
      >
        <sendForm.AppField name="to">
          {(field) => (
            <field.TextField
              label="Recipient account"
              placeholder="k:... or account name"
            />
          )}
        </sendForm.AppField>
        <sendForm.AppField name="amount">
          {(field) => <field.TextField label="Amount (KDA)" placeholder="1.0" />}
        </sendForm.AppField>
        <Show when={props.chains.length > 1}>
          <sendForm.AppField name="chain">
            {(field) => (
              <field.SelectField
                label="Chain"
                options={props.chains.map((c) => ({
                  value: String(c),
                  label: `Chain ${String(c)}`,
                }))}
              />
            )}
          </sendForm.AppField>
        </Show>
      </FormDialog>
    </>
  );
}

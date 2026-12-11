import {
  ActionMenu,
  AccountCard,
  Button,
  EmptyState,
  FileDropZone,
  FormDialog,
  FormattedNumber,
  IconButton,
  InlineAlert,
  SettingRow,
  StatusIcon,
  type StatusIconKind,
  confirm,
  setServerErrors,
  useArcForm,
} from "@barqjs/arc";
import { Pane, PaneRow, PaneSection } from "@barqjs/arc-workbench";
import { For, Show, createEffect, createSignal, onSettled, untrack } from "@barqjs/core";
import { Check } from "@barqjs/lucide/icons/check";
import { Copy } from "@barqjs/lucide/icons/copy";
import { Download } from "@barqjs/lucide/icons/download";
import { ExternalLink } from "@barqjs/lucide/icons/external-link";
import { HandCoins } from "@barqjs/lucide/icons/hand-coins";
import { KeyRound } from "@barqjs/lucide/icons/key-round";
import { Lock } from "@barqjs/lucide/icons/lock";
import { LockOpen } from "@barqjs/lucide/icons/lock-open";
import { Plus } from "@barqjs/lucide/icons/plus";
import { Send } from "@barqjs/lucide/icons/send";
import { Trash2 } from "@barqjs/lucide/icons/trash-2";
import { toast } from "@barqjs/ui/sonner";
import {
  type DevAccount,
  type DevWallet,
  type HeldKey,
  type SigningScheme,
  type StoredRecord,
  TESTNET,
  type WalletLogEntry,
} from "@pactbox/dev-wallet";


/** What the faucet gives a request, as Kadena's own wallet asks for. */
export const FUND_AMOUNT = "20.0";

/** What the Fund dialog asks the faucet for. */
export interface WalletFundRequest {
  readonly account: string;
  /** The keys that guard a new account; empty for a `k:` account or one that exists. */
  readonly keys: readonly string[];
  readonly chain: number;
  readonly amount: string;
}

export interface WalletTransferRequest {
  readonly from: string;
  /** The sender's key as a keyset holds it (`q` and hex for SLH-DSA), which signs the transfer. */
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
   * Funds an account from the faucet, through the Fund dialog; absent where
   * the network has no faucet the host reaches.
   */
  fund?: (request: WalletFundRequest) => Promise<void>;
  /** Whether the Fund dialog is open, for a host that opens it from elsewhere. */
  fundOpen?: boolean;
  /** The account the Fund dialog opens on when the host opens it, in place of the active one. */
  fundAccount?: string;
  onFundOpenChange?: (open: boolean) => void;
  /** The network's block explorer, opened from the action row. */
  explorer?: string;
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
  /** The key as a keyset holds it: `q` and hex for SLH-DSA. */
  keysetKey: string;
  scheme: SigningScheme;
  account: string;
  dev: boolean;
  open: boolean;
}

const SCHEMES: readonly { readonly value: SigningScheme; readonly label: string; readonly hint?: string }[] = [
  { value: "ED25519", label: "Ed25519" },
  { value: "ED448", label: "Ed448" },
  { value: "SLH-DSA-SHA2-128s", label: "SLH-DSA-128s", hint: "post-quantum" },
  { value: "SLH-DSA-SHA2-192s", label: "SLH-DSA-192s", hint: "post-quantum" },
  { value: "SLH-DSA-SHA2-256s", label: "SLH-DSA-256s", hint: "post-quantum" },
];

/** A secret key in hex: 32 bytes Ed25519 (64 with its public key), 57 bytes Ed448, or 64, 96 or 128 bytes SLH-DSA. */
const SECRET_HEX = /^(?:[0-9a-fA-F]{64}){1,2}$|^[0-9a-fA-F]{114}$|^[0-9a-fA-F]{192}$|^[0-9a-fA-F]{256}$/;
/** A public key as a keyset or signer holds it: 64 hex digits for Ed25519 / Ed448 digest, 114 for Ed448 pubkey, or `q` and 64, 96 or 128 for SLH-DSA. */
const KEYSET_KEY = /^[0-9a-fA-F]{64}$|^[0-9a-f]{114}$|^q(?:[0-9a-f]{64}|[0-9a-f]{96}|[0-9a-f]{128})$/;

const OUTCOME_ICONS: Readonly<Record<WalletLogEntry["outcome"], StatusIconKind>> = {
  signed: "success",
  refused: "failure",
  "no key": "warning",
  declined: "skipped",
};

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

const short = (account: string | undefined): string =>
  !account
    ? ""
    : account.length > 20
      ? `${account.slice(0, 10)}…${account.slice(-6)}`
      : account;

/** A balance in a few characters, the exact one on hover. */
function Kda(props: { readonly value: string | null | undefined }) {
  return (
    <Show when={props.value} fallback="—">
      {(value: () => string) => (
        <span title={`${value()} KDA`}>
          <FormattedNumber value={value()} options={{ notation: "compact", maximumFractionDigits: 2 }} />
          {" KDA"}
        </span>
      )}
    </Show>
  );
}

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
  const [fundingOpen, setFundingOpen] = createSignal(false);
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
      keysetKey: r.keysetKey ?? r.public,
      scheme: r.scheme ?? "ED25519",
      account: r.account ?? (r.public ? `k:${r.public}` : r.name),
      dev: false,
      open: open.has(r.public),
    }));
    const dev = props.accounts.map((a) => ({
      name: a.name,
      public: a.public,
      keysetKey: open.get(a.public)?.keysetKey ?? a.public,
      scheme: open.get(a.public)?.scheme ?? a.scheme ?? "ED25519",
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
    defaultValues: { name: "", passphrase: "", scheme: "ED25519" as SigningScheme },
    onSubmit: async ({ value, formApi }) => {
      try {
        await props.wallet.create(value.name, value.passphrase, "", value.scheme);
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
      if (!SECRET_HEX.test(secret)) {
        setServerErrors(formApi, {
          fields: {
            secret: "Enter a hex secret key: 64 characters for Ed25519 (128 with its public key), 114 for Ed448, 128, 192 or 256 for SLH-DSA.",
          },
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
          fromKey: from.keysetKey,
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
    sendForm.reset({ to: fallbackRecipient, amount: "1.0", chain: String(props.chain) });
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
          format: "pactbox-wallet-bundle",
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

  const fundOpen = (): boolean => props.fundOpen ?? fundingOpen();
  function setFundOpen(open: boolean): void {
    setFundingOpen(open);
    props.onFundOpenChange?.(open);
  }

  const fundForm = useArcForm(() => ({
    defaultValues: { account: "", key: "", chain: String(props.chain), amount: FUND_AMOUNT },
    onSubmit: async ({ value, formApi }) => {
      if (props.fund === undefined) return;
      const account = value.account.trim();
      const key = value.key.trim();
      const amount = value.amount.trim();
      const chain = Number(value.chain);
      if (account === "") {
        setServerErrors(formApi, { fields: { account: "Enter the account to fund." } });
        return;
      }
      if (key !== "" && !KEYSET_KEY.test(key)) {
        setServerErrors(formApi, {
          fields: { key: "Enter a public key: 64 hex characters, or q and hex for SLH-DSA." },
        });
        return;
      }
      if (!/^\d+(\.\d+)?$/.test(amount) || Number(amount) <= 0) {
        setServerErrors(formApi, { fields: { amount: "Enter a positive KDA amount, such as 20.0." } });
        return;
      }
      const known = rows().find((row) => row.account === account || row.name === account);
      try {
        await props.fund({
          account: known?.account ?? account,
          keys: key !== "" ? [key] : known === undefined ? [] : [known.keysetKey],
          chain: Number.isFinite(chain) ? chain : props.chain,
          amount,
        });
        toast.success(`${amount} KDA to ${known?.name ?? short(account)} on chain ${value.chain}`);
        setFundOpen(false);
      } catch (error) {
        setServerErrors(formApi, { form: String(error).replace(/^Error: /, "") });
      }
    },
  }));

  function fillFund(account: string | undefined, chain: number): void {
    // The wallet's own account comes with the key that guards it.
    const key = rows().find((row) => row.account === account)?.keysetKey ?? "";
    fundForm.reset({ account: account ?? "", key, chain: String(chain), amount: FUND_AMOUNT });
  }

  function openFund(row: Row | undefined, chain: number): void {
    fillFund(row?.account, chain);
    setFundOpen(true);
  }

  createEffect(
    () => props.fundOpen === true,
    (open, before) => {
      // `before` is undefined when the view mounts with the dialog already open.
      if (!open || before === true) return;
      fillFund(untrack(() => props.fundAccount) ?? untrack(activeRow)?.account, untrack(() => props.chain));
    },
  );

  function copyAddress(account: string): void {
    void navigator.clipboard?.writeText(account).catch(() => {});
    toast("Copied account");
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
        label={`Fund ${row.name} on chain ${String(chain)}`}
        size="xs"
        variant="ghost"
        isDisabled={props.fund === undefined}
        onPress={() => openFund(row, chain)}
      >
        <HandCoins />
      </IconButton>
    );
  }

  function breakdown(row: Row) {
    return (
      <For each={props.chains}>
        {(chain, i) => {
          const raw = () => balances().get(row.account)?.[i()];
          return (
            <PaneRow
              title={`Chain ${String(chain)}`}
              meta={<Kda value={raw()} />}
              actions={props.fund !== undefined ? fundButton(row, chain) : undefined}
            />
          );
        }}
      </For>
    );
  }

  const ownRows = () => rows().filter((r) => !r.dev);
  const devRows = () => rows().filter((r) => r.dev);
  const visibleLog = () => (showAllHistory() ? log() : log().slice(0, 25));

  function rowActions(r: Row) {
    const active = isRowActive(r);
    return [
      ...(props.onSelectAccount && !active
        ? [{ id: "use", label: "Set as active signer", icon: <Check />, onAction: () => props.onSelectAccount?.(r.name) }]
        : []),
      ...(!r.dev && !r.open
        ? [{ id: "unlock", label: "Unlock key", icon: <LockOpen />, onAction: () => openUnlock(r.name) }]
        : []),
      ...(props.transfer !== undefined
        ? [{ id: "send", label: "Send KDA", icon: <Send />, onAction: () => openSend(r) }]
        : []),
      { id: "copy", label: "Copy account", icon: <Copy />, onAction: () => copyAddress(r.account) },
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
    ];
  }

  function renderAccountRow(r: Row) {
    const bal = () => totals().get(r.account);
    return (
      <PaneRow
        title={r.name}
        titleText={r.scheme === "ED25519" ? r.account : `${r.account} · ${r.scheme}`}
        secondary={r.account !== r.name ? short(r.account) : undefined}
        icon={!r.dev && !r.open ? <Lock aria-label="sealed" /> : undefined}
        active={isRowActive(r)}
        onPress={props.onSelectAccount === undefined ? undefined : () => props.onSelectAccount?.(r.name)}
        meta={<Kda value={bal()} />}
        expanded={expanded().has(r.account)}
        onToggleExpand={() => toggle(r.account)}
        expandLabel={`${r.name} balances by chain`}
        detail={breakdown(r)}
        actions={
          <>
            <Show when={props.fund !== undefined}>{fundButton(r, props.chain)}</Show>
            <ActionMenu label={`${r.name} actions`} size="xs" actions={rowActions(r)} />
          </>
        }
      />
    );
  }

  return (
    <>
      <Pane
        title="Wallet"
        actions={
          <>
            <Show when={sealed().length > 0}>
              <IconButton label="Unlock key" size="xs" onPress={() => openUnlock()}>
                <LockOpen />
              </IconButton>
            </Show>
            <Show when={anyOpen()}>
              <IconButton label="Lock wallet" size="xs" onPress={() => void props.wallet.lock()}>
                <Lock />
              </IconButton>
            </Show>
            <IconButton label="New key" size="xs" onPress={() => setCreating(true)}>
              <Plus />
            </IconButton>
            <ActionMenu
              label="Key management actions"
              size="xs"
              actions={[
                { id: "new", label: "New key…", icon: <KeyRound />, onAction: () => setCreating(true) },
                { id: "import", label: "Import key file (.json)", onAction: () => setImporting(true) },
                { id: "import-secret", label: "Import secret key (hex)", onAction: () => setImportingSecret(true) },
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
          </>
        }
        sticky={
          <Show when={activeRow()}>
            {(current) => (
              <AccountCard
                variant="strip"
                name={current().name}
                address={current().account}
                copyLabel="Copy account"
                balance={chainBalanceOf(current().account) ?? "0"}
                unit="KDA"
                detail={`${props.networkLabel === undefined ? "" : `${props.networkLabel} · `}chain ${String(props.chain)}`}
                actions={
                  <>
                    <Show when={props.transfer !== undefined}>
                      <Button size="xs" variant="ghost" onPress={() => openSend(current())}>
                        <Send aria-hidden="true" />
                        Send
                      </Button>
                    </Show>
                    <Show when={props.fund !== undefined}>
                      <Button size="xs" variant="ghost" onPress={() => openFund(current(), props.chain)}>
                        <HandCoins aria-hidden="true" />
                        Fund
                      </Button>
                    </Show>
                    <Show when={props.explorer}>
                      {(explorer: () => string) => (
                        <Button size="xs" variant="ghost" href={explorer()} target="_blank" rel="noreferrer">
                          <ExternalLink aria-hidden="true" />
                          Explorer
                        </Button>
                      )}
                    </Show>
                  </>
                }
              />
            )}
          </Show>
        }
      >
        <Show when={ownRows().length === 0 && devRows().length === 0}>
          <PaneSection title="Wallet keys" count={0} hideZeroCount={false}>
            <EmptyState
              placement="section"
              heading="No keys yet"
              description="Create or import a key to sign transactions."
              actions={
                <Button size="xs" variant="outline" onPress={() => setCreating(true)}>
                  <Plus aria-hidden="true" />
                  New key
                </Button>
              }
            />
          </PaneSection>
        </Show>

        <Show when={ownRows().length > 0}>
          <PaneSection title="Wallet keys" count={ownRows().length} bodyPadding="flush">
            <For each={ownRows()}>{(r) => renderAccountRow(r)}</For>
          </PaneSection>
        </Show>

        <Show when={devRows().length > 0}>
          <PaneSection title="Dev accounts" count={devRows().length} bodyPadding="flush">
            <For each={devRows()}>{(r) => renderAccountRow(r)}</For>
          </PaneSection>
        </Show>

        <PaneSection
          title="Signing history"
          count={log().length}
          hideZeroCount={false}
          bodyPadding="flush"
          actions={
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
            fallback={<EmptyState placement="section" heading="Nothing signed yet" />}
          >
            <For each={visibleLog()}>
              {(e) => {
                const headline = e.code ? e.code.replace(/\s+/g, " ").trim() : short(e.hash);
                const detail = [
                  e.sender ? `Sender: ${e.sender}` : null,
                  e.code ? `Code: ${e.code}` : null,
                  e.reason ? `Reason: ${e.reason}` : null,
                ]
                  .filter(Boolean)
                  .join("\n");
                return (
                  <PaneRow
                    icon={
                      e.outcome === "signed" ? undefined : <StatusIcon kind={OUTCOME_ICONS[e.outcome]} label={e.outcome} />
                    }
                    title={headline}
                    titleText={[
                      `${e.outcome}${e.silent ? ", silent" : ""}, ${e.network ?? "local"} chain ${e.chain}`,
                      detail || e.hash,
                    ].join("\n")}
                    meta={<span title={new Date(e.time).toLocaleString()}>{shortTime(e.time)}</span>}
                    actions={
                      <IconButton
                        label="Copy signed expression"
                        size="xs"
                        onPress={() => {
                          void navigator.clipboard?.writeText(e.code || e.hash).catch(() => {});
                          toast("Copied signed expression");
                        }}
                      >
                        <Copy />
                      </IconButton>
                    }
                  />
                );
              }}
            </For>
            <Show when={!showAllHistory() && log().length > 25}>
              <Button size="xs" variant="ghost" onPress={() => setShowAllHistory(true)}>
                {`Show all ${String(log().length)} entries`}
              </Button>
            </Show>
          </Show>
        </PaneSection>

        <PaneSection title="Settings" defaultOpen={false} bodyPadding="padded">
          <SettingRow
            label={`Sign for ${TESTNET}`}
            description="The local network is always on; mainnet is never signed."
            checked={testnet()}
            onCheckedChange={toggleTestnet}
          />
        </PaneSection>
      </Pane>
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
        <createForm.FormError />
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
        <createForm.AppField name="scheme">
          {(field) => (
            <field.SelectField
              label="Scheme"
              description="SLH-DSA keys are post-quantum (q: accounts) and sign only on a network with the post-quantum fork."
              options={SCHEMES}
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
        description="Seals an existing hex secret key, Ed25519 or SLH-DSA by its length, under a passphrase in this browser."
        submitLabel="Import"
        open={importingSecret()}
        onOpenChange={setImportingSecret}
      >
        <secretForm.FormError />
        <secretForm.AppField name="name">
          {(field) => <field.IdentifierField label="Name" convention="kebab" />}
        </secretForm.AppField>
        <secretForm.AppField name="secret">
          {(field) => (
            <field.PasswordField
              label="Secret key (hex)"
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
        form={fundForm}
        heading="Fund an account"
        description="The network's faucet sends KDA to any account on any chain; a new account is created guarded by its key."
        submitLabel="Fund"
        open={fundOpen()}
        onOpenChange={setFundOpen}
      >
        <fundForm.FormError />
        <fundForm.AppField name="account">
          {(field) => (
            <field.SuggestionField
              label="Account"
              placeholder="k:… or an account name"
              suggestions={rows().map((row) => row.account)}
            />
          )}
        </fundForm.AppField>
        <fundForm.AppField name="key">
          {(field) => (
            <field.TextField
              label="Public key"
              description="Guards a new account. Left empty, a k: or q: account's own key or the wallet's key for it."
              placeholder="64 hex characters, or q and hex for SLH-DSA"
            />
          )}
        </fundForm.AppField>
        <Show when={props.chains.length > 1}>
          <fundForm.AppField name="chain">
            {(field) => (
              <field.SelectField
                label="Chain"
                options={props.chains.map((c) => ({ value: String(c), label: `Chain ${String(c)}` }))}
              />
            )}
          </fundForm.AppField>
        </Show>
        <fundForm.AppField name="amount">
          {(field) => <field.TextField label="Amount (KDA)" placeholder={FUND_AMOUNT} />}
        </fundForm.AppField>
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
        <sendForm.FormError />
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

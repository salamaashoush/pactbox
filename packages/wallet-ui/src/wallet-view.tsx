import {
  ActionMenu,
  Button,
  FileDropZone,
  FormDialog,
  IconButton,
  Inline,
  InlineAlert,
  List,
  ListItem,
  SettingRow,
  SplitButton,
  Stack,
  StatusIcon,
  type StatusIconKind,
  Text,
  confirm,
  setServerErrors,
  useArcForm,
} from "@barqjs/arc";
import { interaction, place } from "@barqjs/arc/style";
import {
  type Child,
  For,
  Show,
  createEffect,
  createSignal,
  onSettled,
} from "@barqjs/core";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { ChevronRight } from "@barqjs/lucide/icons/chevron-right";
import { Copy } from "@barqjs/lucide/icons/copy";
import { HandCoins } from "@barqjs/lucide/icons/hand-coins";
import { KeyRound } from "@barqjs/lucide/icons/key-round";
import { Lock } from "@barqjs/lucide/icons/lock";
import { LockOpen } from "@barqjs/lucide/icons/lock-open";
import { Trash2 } from "@barqjs/lucide/icons/trash-2";
import { toast } from "@barqjs/ui/sonner";
import {
  type DevAccount,
  type DevWallet,
  type HeldKey,
  type StoredRecord,
  TESTNET,
  type WalletLogEntry,
} from "@pact-toolbox/dev-wallet";

import { walletHeader, walletStyles } from "./styles.ts";

/** What the faucet gives a request, as Kadena's own wallet asks for. */
export const FUND_AMOUNT = "20.0";

export interface WalletViewProps {
  wallet: DevWallet;
  /** The local network's development accounts. */
  accounts: readonly DevAccount[];
  chains: readonly number[];
  /** The chain the host calls on, which Fund funds. */
  chain: number;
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

const LOOKS: Record<WalletLogEntry["outcome"], StatusIconKind> = {
  signed: "success",
  declined: "skipped",
  refused: "failure",
  "no key": "warning",
};

function Pane(props: { title: string; children: Child }) {
  return (
    <Stack gap={0}>
      <div class={walletHeader.header}>
        <span class={walletHeader.title}>{props.title}</span>
      </div>
      {props.children}
    </Stack>
  );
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
 * The development wallet panel: sealed keystore keys and local development
 * accounts with per-chain balances, signing log, and network settings.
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
  const [unlocking, setUnlocking] = createSignal(false);
  const [creating, setCreating] = createSignal(false);
  const [importing, setImporting] = createSignal(false);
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

  function openUnlock(): void {
    unlockForm.setFieldValue("key", sealed()[0] ?? "");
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
        setCreating(false);
        formApi.reset();
      } catch (error) {
        setServerErrors(formApi, {
          form: String(error).replace(/^Error: /, ""),
        });
      }
    },
  }));

  async function importFiles(files: File[]): Promise<void> {
    setProblem(undefined);
    for (const file of files) {
      try {
        await props.wallet.import(await file.text());
      } catch (error) {
        setProblem(`${file.name}: ${String(error).replace(/^Error: /, "")}`);
        return;
      }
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

  function toggle(account: string): void {
    const next = new Set(expanded());
    if (!next.delete(account)) next.add(account);
    setExpanded(next);
  }

  function fundButton(row: Row, chain: number) {
    return (
      <IconButton
        label={`Fund ${row.name} with ${FUND_AMOUNT} KDA on chain ${String(chain)}`}
        size="sm"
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
          {(chain, i) => (
            <>
              <Text
                as="span"
                size="xs"
                color="muted"
              >{`Chain ${String(chain)}`}</Text>
              <Text as="span" size="xs" numeric>
                {balances().get(row.account)?.[i()] ?? "no account"}
              </Text>
              {fundButton(row, chain)}
            </>
          )}
        </For>
      </div>
    );
  }

  return (
    <>
      <div class={walletHeader.header}>
        <span class={walletHeader.title}>Wallet</span>
        <Show
          when={anyOpen()}
          fallback={
            <Button
              size="xs"
              variant="ghost"
              isDisabled={sealed().length === 0}
              onPress={openUnlock}
            >
              <LockOpen aria-hidden="true" />
              Unlock
            </Button>
          }
        >
          <Button
            size="xs"
            variant="ghost"
            onPress={() => void props.wallet.lock()}
          >
            <Lock aria-hidden="true" />
            Lock
          </Button>
        </Show>
        <SplitButton
          size="sm"
          variant="ghost"
          icon={<KeyRound />}
          onPress={() => setCreating(true)}
          menuLabel="Other ways to add a key"
          actions={[
            {
              id: "import",
              label: "Import a key file",
              onAction: () => setImporting(true),
            },
          ]}
        >
          New key
        </SplitButton>
      </div>
      <div class={walletStyles.scroll}>
        <List
          aria-label="Wallet accounts"
          items={rows()}
          getKey={(r: Row) => `${r.dev ? "dev" : "own"}:${r.name}:${r.public}`}
          getTextValue={(r: Row) => r.name}
          selectionMode="none"
          section={(r: Row) =>
            r.dev
              ? { id: "dev", label: "Development accounts, local only" }
              : { id: "own", label: "Wallet keys" }
          }
          divided
        >
          {(r: Row) => (
            <ListItem
              size="sm"
              classes={{ actions: interaction.reveal }}
              media={
                <IconButton
                  label={`${r.name} by chain`}
                  size="xs"
                  variant="ghost"
                  isPressed={expanded().has(r.account)}
                  onPress={() => toggle(r.account)}
                >
                  {expanded().has(r.account) ? (
                    <ChevronDown />
                  ) : (
                    <ChevronRight />
                  )}
                </IconButton>
              }
              title={
                <Inline gap={1} wrap={false}>
                  <Text as="span" size="sm" lines={1}>
                    {r.name}
                  </Text>
                  <Show when={!r.dev && !r.open}>
                    <Lock aria-label="sealed" class={walletStyles.glyph} />
                  </Show>
                </Inline>
              }
              description={
                <Show when={r.account !== r.name}>
                  <Text
                    as="span"
                    size="xs"
                    color="muted"
                    lines={1}
                    title={r.account}
                  >
                    {short(r.account)}
                  </Text>
                </Show>
              }
              footer={
                <Show when={expanded().has(r.account)}>{breakdown(r)}</Show>
              }
              meta={
                <span title={totals().get(r.account) ?? ""}>
                  {totals().get(r.account) === ""
                    ? "no account"
                    : compact(totals().get(r.account))}
                </span>
              }
              actions={
                <Inline gap={0.5}>
                  {fundButton(r, props.chain)}
                  <ActionMenu
                    label={`${r.name} actions`}
                    size="sm"
                    actions={[
                      {
                        id: "copy",
                        label: "Copy account",
                        icon: <Copy />,
                        onAction: () => {
                          void navigator.clipboard?.writeText(r.account).catch(() => {});
                        },
                      },
                      ...(r.dev
                        ? []
                        : [
                            {
                              id: "forget",
                              label: "Forget",
                              icon: <Trash2 />,
                              tone: "danger",
                              confirm: {
                                title: `Forget ${r.name}?`,
                                description:
                                  "Its sealed record leaves this browser. Keep a copy of the key file if you need the key again.",
                              },
                              onAction: () => props.wallet.forget(r.name),
                            } as const,
                          ]),
                    ]}
                  />
                </Inline>
              }
            />
          )}
        </List>
        <Pane title="Signed">
          <Show
            when={log().length > 0}
            fallback={
              <Text as="p" size="xs" color="muted" class={place.padded}>
                Nothing signed yet.
              </Text>
            }
          >
            <List
              aria-label="Signing log"
              items={log().map((entry, idx) => ({ entry, idx }))}
              getKey={(item: { entry: WalletLogEntry; idx: number }) =>
                `${String(item.entry.time)}-${item.entry.hash}-${String(item.idx)}`
              }
              getTextValue={(item: { entry: WalletLogEntry; idx: number }) => item.entry.hash}
              selectionMode="none"
              divided
            >
              {({ entry: e }: { entry: WalletLogEntry; idx: number }) => (
                <ListItem
                  size="sm"
                  media={
                    <StatusIcon kind={LOOKS[e.outcome]} label={e.outcome} />
                  }
                  title={
                    <Text as="span" size="xs" mono title={e.hash}>
                      {short(e.hash)}
                    </Text>
                  }
                  description={
                    <Text
                      as="span"
                      size="xs"
                      color="muted"
                      lines={1}
                      title={e.reason ?? undefined}
                    >
                      {`${e.outcome}${e.silent ? " without a prompt" : ""}, ${e.network ?? ""} chain ${e.chain}`}
                    </Text>
                  }
                />
              )}
            </List>
          </Show>
        </Pane>
        <Pane title="Settings">
          <div class={place.padded}>
            <SettingRow
              label={`Sign for ${TESTNET}`}
              description="The local network is always on; mainnet is never signed for."
              checked={testnet()}
              onCheckedChange={toggleTestnet}
            />
          </div>
        </Pane>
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
        description="A pact keystore file; it stays sealed with its passphrase."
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
    </>
  );
}

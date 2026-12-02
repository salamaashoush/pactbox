import {
  Button,
  CopyButton,
  EmptyState,
  IconButton,
  Inline,
  InlineAlert,
  MaskedValue,
  Stack,
  StatusIcon,
  Text,
} from "@barqjs/arc";
import { For, Show, createEffect, createSignal, untrack } from "@barqjs/core";
import { layer } from "@barqjs/css";
import { ExternalLink } from "@barqjs/lucide/icons/external-link";
import { HandCoins } from "@barqjs/lucide/icons/hand-coins";
import { KeyRound } from "@barqjs/lucide/icons/key-round";
import { Plus } from "@barqjs/lucide/icons/plus";
import { RefreshCw } from "@barqjs/lucide/icons/refresh-cw";
import { Trash2 } from "@barqjs/lucide/icons/trash-2";
import { Input } from "@barqjs/ui/input";
import { Label } from "@barqjs/ui/label";
import { NativeSelect, NativeSelectOption } from "@barqjs/ui/native-select";
import { toast } from "@barqjs/ui/sonner";

import type { DevAccount } from "../pact/protocol.ts";
import { explorerTxUrl, type FundOutcome } from "../pact/remote.ts";
import { shell, viewHeader } from "../shell.ts";

export interface FaucetRequest {
  readonly account: string;
  readonly keys: readonly string[];
  readonly pred: "keys-all" | "keys-any" | "keys-2";
  readonly chain: number;
  readonly amount: string;
}

export interface FaucetViewProps {
  /** Human-readable active network description (e.g. `development · 127.0.0.1:1848`). */
  networkLabel: string;
  /** Network ID (e.g. `development`, `testnet06`, `mainnet01`). */
  networkId: string;
  /** Whether the active network supports a faucet (devnet or `testnet06`). */
  available: boolean;
  /** Available chain IDs on the active network. */
  chains: readonly number[];
  /** Currently active chain in Playground. */
  chain: number;
  /** Known accounts (connected external wallet + DevWallet) for 1-click quick-fill. */
  quickAccounts: readonly DevAccount[];
  /** Bumps whenever network or ledger changes so balance previews refresh. */
  version: number;
  /** Reads an account's current KDA balance on `chain` (`null` if absent). */
  readBalance: (account: string, chain: number) => Promise<string | null>;
  /** Executes the faucet funding transaction on the active network. */
  onFund: (req: FaucetRequest) => Promise<FundOutcome>;
  /** Optional block explorer base URL for transaction links. */
  explorerUrl?: string;
  /** Generates a fresh Ed25519 keypair in Rust WASM. */
  onKeygen: () => Promise<{ public: string; secret: string }>;
}

interface FaucetHistoryRow {
  readonly id: string;
  readonly networkId: string;
  readonly time: number;
  readonly account: string;
  readonly chain: number;
  readonly amount: string;
  readonly ok: boolean;
  readonly reqKey: string | null;
  readonly error: string | null;
}

const ui = layer("playground-faucet");
const s = {
  body: ui({
    display: "flex",
    flexDirection: "column",
    gap: "calc(var(--spacing) * 3)",
    padding: "calc(var(--spacing) * 3)",
  }),
  card: ui({
    display: "flex",
    flexDirection: "column",
    gap: "calc(var(--spacing) * 2)",
    padding: "calc(var(--spacing) * 2.5)",
    borderRadius: "var(--radius-md)",
    border: "1px solid var(--border)",
    backgroundColor: "var(--sunken)",
  }),
  chips: ui({
    display: "flex",
    flexWrap: "wrap",
    gap: "calc(var(--spacing) * 1.5)",
  }),
  chip: ui({
    display: "inline-flex",
    alignItems: "center",
    gap: "0.25rem",
    padding: "0.1875rem 0.5rem",
    borderRadius: "9999px",
    border: "1px solid var(--border)",
    backgroundColor: "var(--background)",
    color: "var(--foreground)",
    fontSize: "0.7rem",
    fontFamily: "var(--font-mono)",
    cursor: "pointer",
    "&:hover": {
      backgroundColor: "var(--accent)",
    },
  }),
  chipActive: ui({
    borderColor: "var(--foreground)",
    backgroundColor: "var(--accent)",
    fontWeight: 600,
  }),
  field: ui({
    display: "flex",
    flexDirection: "column",
    gap: "calc(var(--spacing) * 1)",
  }),
  rowBetween: ui({
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "calc(var(--spacing) * 2)",
  }),
  balanceBadge: ui({
    fontSize: "0.75rem",
    fontFamily: "var(--font-mono)",
    color: "var(--muted-foreground)",
  }),
  historyRow: ui({
    display: "flex",
    flexDirection: "column",
    gap: "0.2rem",
    padding: "calc(var(--spacing) * 2)",
    borderRadius: "var(--radius-sm)",
    border: "1px solid var(--border)",
    backgroundColor: "var(--background)",
  }),
  keyRow: ui({
    display: "flex",
    alignItems: "center",
    gap: "calc(var(--spacing) * 1)",
  }),
};

const HEX64 = /^[0-9a-fA-F]{64}$/;

const shortAccount = (acct: string): string =>
  acct.length > 22 ? `${acct.slice(0, 10)}…${acct.slice(-6)}` : acct;

const TIME = new Intl.DateTimeFormat(undefined, {
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
});

/**
 * Dedicated Faucet sidebar view inspired by kadena.js dev tools: funds any
 * existing or newly created account (`k:`, `w:`, or custom keyset guard) on
 * the currently connected development network or `testnet06`.
 */
export function FaucetView(props: FaucetViewProps) {
  const [account, setAccount] = createSignal("");
  const [chainTarget, setChainTarget] = createSignal<string>(String(props.chain));
  const [amount, setAmount] = createSignal("20");
  const [customGuard, setCustomGuard] = createSignal(false);
  const [extraKeys, setExtraKeys] = createSignal<string[]>([]);
  const [keyInput, setKeyInput] = createSignal("");
  const [pred, setPred] = createSignal<"keys-all" | "keys-any" | "keys-2">("keys-all");
  const [generated, setGenerated] = createSignal<{ account: string; public: string; secret: string } | null>(null);
  const [balance, setBalance] = createSignal<string | null | undefined>(undefined);
  const [checkingBal, setCheckingBal] = createSignal(false);
  const [submitting, setSubmitting] = createSignal(false);
  const [progressText, setProgressText] = createSignal<string | null>(null);
  const [history, setHistory] = createSignal<readonly FaucetHistoryRow[]>([]);

  const isTestnet = () => props.networkId === "testnet06";
  const presets = () => (isTestnet() ? ["20", "100"] : ["20", "100", "1000"]);
  const visibleHistory = () => history().filter((row) => row.networkId === props.networkId);

  // Keep selected chain synced when switching networks or changing active chain.
  createEffect(
    () => [props.chain, props.chains] as const,
    ([activeChain, availableChains]) => {
      const cur = untrack(chainTarget);
      if (cur === "all") return;
      const num = Number(cur);
      if (!Number.isFinite(num) || !availableChains.includes(num)) {
        setChainTarget(String(activeChain));
      }
    },
  );

  // Cap amount at 100 KDA when switching to testnet06 (matching testnet06 coin-faucet max).
  createEffect(
    () => props.networkId,
    (id) => {
      if (id === "testnet06" && Number(untrack(amount)) > 100) {
        setAmount("100");
      }
    },
  );

  const trimmedAccount = () => account().trim();
  const isKAccount = () => {
    const a = trimmedAccount();
    return a.startsWith("k:") && HEX64.test(a.slice(2));
  };
  const derivedKey = () => (isKAccount() ? trimmedAccount().slice(2) : undefined);

  const effectiveKeys = (): string[] => {
    if (customGuard()) {
      const cleaned = extraKeys().filter((k) => HEX64.test(k));
      if (cleaned.length > 0) return cleaned;
    }
    const dk = derivedKey();
    if (dk) return [dk];
    const matched = props.quickAccounts.find((a) => a.account === trimmedAccount() || a.name === trimmedAccount());
    if (matched?.public && HEX64.test(matched.public)) return [matched.public];
    return [];
  };

  let balSeq = 0;
  async function refreshBalance(): Promise<void> {
    const acct = untrack(trimmedAccount);
    if (!acct) {
      setBalance(undefined);
      return;
    }
    const targetCh = untrack(chainTarget) === "all" ? props.chain : Number(untrack(chainTarget));
    if (!Number.isFinite(targetCh)) return;
    const seq = ++balSeq;
    setCheckingBal(true);
    try {
      const b = await props.readBalance(acct, targetCh);
      if (seq === balSeq) setBalance(b);
    } catch {
      if (seq === balSeq) setBalance(undefined);
    } finally {
      if (seq === balSeq) setCheckingBal(false);
    }
  }

  let balTimer: ReturnType<typeof setTimeout> | undefined;
  createEffect(
    () => [trimmedAccount(), chainTarget(), props.version, props.networkLabel] as const,
    ([acct]) => {
      clearTimeout(balTimer);
      if (!acct) {
        setBalance(undefined);
        return;
      }
      balTimer = setTimeout(() => void refreshBalance(), 250);
      return () => clearTimeout(balTimer);
    },
  );

  function addKey(): void {
    const k = keyInput().trim();
    if (!HEX64.test(k)) {
      toast.error("Public key must be 64 hex characters");
      return;
    }
    if (!extraKeys().includes(k)) {
      setExtraKeys([...extraKeys(), k]);
    }
    setKeyInput("");
  }

  async function handleGenerateKeypair(): Promise<void> {
    try {
      const pair = await props.onKeygen();
      const kAccount = `k:${pair.public}`;
      setGenerated({ account: kAccount, public: pair.public, secret: pair.secret });
      setAccount(kAccount);
      setCustomGuard(false);
      toast.success("Generated fresh Ed25519 keypair");
    } catch (error) {
      toast.error("Could not generate keypair", {
        description: error instanceof Error ? error.message : String(error),
      });
    }
  }

  async function handleFund(event: Event): Promise<void> {
    event.preventDefault();
    const acct = trimmedAccount();
    if (!acct) {
      toast.error("Enter a recipient account name (e.g. k:...)");
      return;
    }
    const amt = amount().trim();
    const numAmt = Number(amt);
    if (!amt || !Number.isFinite(numAmt) || numAmt <= 0) {
      toast.error("Amount must be a positive number");
      return;
    }
    if (isTestnet() && numAmt > 100) {
      toast.error("Testnet faucet allows at most 100 KDA per request");
      return;
    }
    const keys = effectiveKeys();
    const targetChains =
      chainTarget() === "all" ? [...props.chains] : [Number(chainTarget())];
    if (targetChains.length === 0 || targetChains.some((c) => !Number.isFinite(c))) {
      toast.error("Select a valid chain");
      return;
    }

    setSubmitting(true);
    let succeeded = 0;
    try {
      for (let i = 0; i < targetChains.length; i++) {
        const ch = targetChains[i]!;
        if (targetChains.length > 1) {
          setProgressText(`Funding chain ${String(ch)} (${String(i + 1)}/${String(targetChains.length)})…`);
        } else {
          setProgressText(`Funding chain ${String(ch)}…`);
        }
        try {
          const out = await props.onFund({
            account: acct,
            keys,
            pred: pred(),
            chain: ch,
            amount: amt,
          });
          succeeded += 1;
          setHistory((prev) => [
            {
              id: `${String(Date.now())}-${String(ch)}-${String(i)}`,
              networkId: props.networkId,
              time: Date.now(),
              account: acct,
              chain: ch,
              amount: amt,
              ok: true,
              reqKey: out.reqKey,
              error: null,
            },
            ...prev.slice(0, 29),
          ]);
        } catch (error) {
          const msg = error instanceof Error ? error.message : String(error);
          setHistory((prev) => [
            {
              id: `${String(Date.now())}-${String(ch)}-${String(i)}`,
              networkId: props.networkId,
              time: Date.now(),
              account: acct,
              chain: ch,
              amount: amt,
              ok: false,
              reqKey: null,
              error: msg,
            },
            ...prev.slice(0, 29),
          ]);
          if (targetChains.length === 1) {
            toast.error("Faucet funding failed", { description: msg });
          }
        }
      }
      if (succeeded > 0) {
        toast.success(
          targetChains.length === 1
            ? `Funded ${amt} KDA to ${shortAccount(acct)} on chain ${String(targetChains[0])}`
            : `Funded ${amt} KDA on ${String(succeeded)}/${String(targetChains.length)} chains`,
        );
        void refreshBalance();
      }
    } finally {
      setSubmitting(false);
      setProgressText(null);
    }
  }

  const prioritizedQuickAccounts = (): DevAccount[] => {
    const rank = (a: DevAccount): number => {
      if (a.secret === "") return 0; // External wallet / user key
      if (!a.name.startsWith("sender")) return 1; // Project dev accounts (alice, bob)
      return 2; // Genesis sender00..09
    };
    return [...props.quickAccounts]
      .sort((a, b) => rank(a) - rank(b))
      .filter((a) => !a.name.startsWith("sender") || props.quickAccounts.length <= 4)
      .slice(0, 6);
  };

  return (
    <>
      <div class={viewHeader.header}>
        <span class={viewHeader.title}>Faucet</span>
      </div>
      <div class={shell.scroll}>
        <div class={s.body}>
          <div class={s.rowBetween}>
            <Text as="span" size="xs" color="muted">
              Network
            </Text>
            <Text as="span" size="xs" mono lines={1} title={props.networkLabel}>
              {props.networkLabel}
            </Text>
          </div>
          <Show
            when={props.available}
            fallback={
              <InlineAlert tone="warning" title={`No faucet on ${props.networkId}`}>
                Faucet funding is available on local development networks (in-browser or custom devnet) and
                testnet06. Switch networks in the top bar to fund test accounts.
              </InlineAlert>
            }
          >
            <div class={s.card}>
              <div class={s.rowBetween}>
                <Text as="span" size="xs" weight="medium">
                  Quick fill
                </Text>
                <Button size="xs" variant="secondary" onPress={() => void handleGenerateKeypair()}>
                  <KeyRound size={12} aria-hidden="true" />
                  New keypair
                </Button>
              </div>
              <Show when={prioritizedQuickAccounts().length > 0}>
                <div class={s.chips}>
                  <For each={prioritizedQuickAccounts()}>
                    {(acc) => (
                      <button
                        type="button"
                        class={
                          trimmedAccount() === acc.account
                            ? `${s.chip} ${s.chipActive}`
                            : s.chip
                        }
                        title={acc.account}
                        onClick={() => {
                          setAccount(acc.account);
                          setCustomGuard(false);
                        }}
                      >
                        {acc.name !== acc.account ? acc.name : shortAccount(acc.account)}
                      </button>
                    )}
                  </For>
                </div>
              </Show>
              <Show when={generated()}>
                {(gen) => (
                  <Stack gap={1}>
                    <div class={s.rowBetween}>
                      <Text as="span" size="xs" color="muted">
                        Generated account
                      </Text>
                      <CopyButton value={gen().account} label="Copy generated account" size="xs" />
                    </div>
                    <Text as="span" size="xs" mono lines={1} title={gen().account}>
                      {gen().account}
                    </Text>
                    <MaskedValue label="Generated secret key" value={gen().secret} />
                  </Stack>
                )}
              </Show>
            </div>

            <form onSubmit={(e: Event) => void handleFund(e)}>
              <Stack gap={3}>
                <div class={s.field}>
                  <div class={s.rowBetween}>
                    <Label for="faucet-account">
                      <Text as="span" size="xs" weight="medium">
                        Recipient account
                      </Text>
                    </Label>
                    <Show when={trimmedAccount() !== ""}>
                      <Inline gap={1}>
                        <span class={s.balanceBadge}>
                          {checkingBal()
                            ? "Checking…"
                            : balance() === undefined
                              ? ""
                              : balance() === null
                                ? `Not on ch ${chainTarget() === "all" ? String(props.chain) : chainTarget()}`
                                : `${balance()!} KDA`}
                        </span>
                        <IconButton
                          label="Refresh balance"
                          size="xs"
                          variant="ghost"
                          onPress={() => void refreshBalance()}
                        >
                          <RefreshCw />
                        </IconButton>
                      </Inline>
                    </Show>
                  </div>
                  <Input
                    id="faucet-account"
                    size="sm"
                    placeholder="k:<64-hex public key> or account name"
                    value={account()}
                    onInput={(e: Event) => setAccount((e.currentTarget as HTMLInputElement).value)}
                  />
                  <Text as="span" size="xs" color="muted">
                    Paste any eckoWALLET, Chainweaver, or custom account. Missing accounts are created automatically.
                  </Text>
                </div>

                <div class={s.field}>
                  <div class={s.rowBetween}>
                    <Text as="span" size="xs" color="muted">
                      {isKAccount() && !customGuard()
                        ? "Guard: derived from k: key (keys-all)"
                        : "Keyset guard"}
                    </Text>
                    <Button
                      size="xs"
                      variant="ghost"
                      onPress={() => {
                        const next = !customGuard();
                        setCustomGuard(next);
                        if (next && extraKeys().length === 0 && derivedKey()) {
                          setExtraKeys([derivedKey()!]);
                        }
                      }}
                    >
                      {customGuard() ? "Use k: key" : "Custom guard"}
                    </Button>
                  </div>

                  <Show when={customGuard()}>
                    <div class={s.card}>
                      <div class={s.keyRow}>
                        <Input
                          size="sm"
                          placeholder="64-hex public key"
                          value={keyInput()}
                          onInput={(e: Event) => setKeyInput((e.currentTarget as HTMLInputElement).value)}
                        />
                        <IconButton label="Add public key" size="sm" variant="secondary" onPress={addKey}>
                          <Plus />
                        </IconButton>
                      </div>
                      <Show when={extraKeys().length > 0}>
                        <Stack gap={1}>
                          <For each={extraKeys()}>
                            {(k) => (
                              <div class={s.rowBetween}>
                                <Text as="span" size="xs" mono lines={1} title={k}>
                                  {shortAccount(k)}
                                </Text>
                                <IconButton
                                  label="Remove key"
                                  size="xs"
                                  variant="ghost"
                                  onPress={() => setExtraKeys(extraKeys().filter((x) => x !== k))}
                                >
                                  <Trash2 />
                                </IconButton>
                              </div>
                            )}
                          </For>
                        </Stack>
                      </Show>
                      <div class={s.field}>
                        <Label for="faucet-pred">
                          <Text as="span" size="xs" color="muted">
                            Predicate
                          </Text>
                        </Label>
                        <NativeSelect
                          id="faucet-pred"
                          size="sm"
                          value={pred()}
                          onChange={(e: Event) =>
                            setPred((e.currentTarget as HTMLSelectElement).value as "keys-all" | "keys-any" | "keys-2")
                          }
                        >
                          <NativeSelectOption value="keys-all">keys-all</NativeSelectOption>
                          <NativeSelectOption value="keys-any">keys-any</NativeSelectOption>
                          <NativeSelectOption value="keys-2">keys-2</NativeSelectOption>
                        </NativeSelect>
                      </div>
                    </div>
                  </Show>
                </div>

                <div class={s.field}>
                  <Label for="faucet-chain">
                    <Text as="span" size="xs" weight="medium">
                      Chain
                    </Text>
                  </Label>
                  <NativeSelect
                    id="faucet-chain"
                    size="sm"
                    value={chainTarget()}
                    onChange={(e: Event) => setChainTarget((e.currentTarget as HTMLSelectElement).value)}
                  >
                    <For each={props.chains}>
                      {(ch) => (
                        <NativeSelectOption value={String(ch)}>
                          {`Chain ${String(ch)}${ch === props.chain ? " (active)" : ""}`}
                        </NativeSelectOption>
                      )}
                    </For>
                    <Show when={!isTestnet() && props.chains.length > 1}>
                      <NativeSelectOption value="all">
                        {`All ${String(props.chains.length)} chains`}
                      </NativeSelectOption>
                    </Show>
                  </NativeSelect>
                </div>

                <div class={s.field}>
                  <div class={s.rowBetween}>
                    <Label for="faucet-amount">
                      <Text as="span" size="xs" weight="medium">
                        Amount (KDA)
                      </Text>
                    </Label>
                    <div class={s.chips}>
                      <For each={presets()}>
                        {(val) => (
                          <button
                            type="button"
                            class={amount() === val ? `${s.chip} ${s.chipActive}` : s.chip}
                            onClick={() => setAmount(val)}
                          >
                            {`${val} KDA`}
                          </button>
                        )}
                      </For>
                    </div>
                  </div>
                  <Input
                    id="faucet-amount"
                    size="sm"
                    value={amount()}
                    placeholder="20"
                    onInput={(e: Event) => setAmount((e.currentTarget as HTMLInputElement).value)}
                  />
                </div>

                <Button
                  type="submit"
                  size="sm"
                  isPending={submitting()}
                  isDisabled={submitting() || trimmedAccount() === ""}
                >
                  <HandCoins aria-hidden="true" />
                  {progressText() ??
                    (chainTarget() === "all"
                      ? `Fund ${amount()} KDA on all ${String(props.chains.length)} chains`
                      : `Fund ${amount()} KDA on Chain ${chainTarget()}`)}
                </Button>
              </Stack>
            </form>

            <Show
              when={visibleHistory().length > 0}
              fallback={
                <EmptyState
                  placement="section"
                  icon={<HandCoins />}
                  heading="Ready to fund"
                  description="Paste any k: account (like from eckoWALLET) or pick a quick-fill account above."
                />
              }
            >
              <Stack gap={1.5}>
                <Text as="span" size="xs" weight="medium" color="muted">
                  Recent faucet transfers
                </Text>
                <For each={visibleHistory()}>
                  {(row) => (
                    <div class={s.historyRow}>
                      <div class={s.rowBetween}>
                        <Inline gap={1}>
                          <StatusIcon
                            kind={row.ok ? "success" : "failure"}
                            label={row.ok ? "Funded" : "Failed"}
                          />
                          <Text as="span" size="xs" weight="medium">
                            {`${row.amount} KDA · ch ${String(row.chain)}`}
                          </Text>
                        </Inline>
                        <Text as="span" size="xs" color="muted">
                          {TIME.format(row.time)}
                        </Text>
                      </div>
                      <Text as="span" size="xs" mono lines={1} title={row.account}>
                        {shortAccount(row.account)}
                      </Text>
                      <Show when={row.reqKey}>
                        {(rk) => (
                          <div class={s.rowBetween}>
                            <Text as="span" size="xs" color="muted" mono lines={1} title={rk()}>
                              {shortAccount(rk())}
                            </Text>
                            <Inline gap={1}>
                              <Show when={explorerTxUrl(props.explorerUrl, rk())}>
                                {(href) => (
                                  <a
                                    href={href()}
                                    target="_blank"
                                    rel="noopener noreferrer"
                                    title="View in Explorer"
                                    style={{
                                      display: "inline-flex",
                                      "align-items": "center",
                                      color: "var(--primary)",
                                    }}
                                  >
                                    <ExternalLink size={12} />
                                  </a>
                                )}
                              </Show>
                              <CopyButton value={rk()} label="Copy request key" size="xs" />
                            </Inline>
                          </div>
                        )}
                      </Show>
                      <Show when={row.error}>
                        {(err) => (
                          <Text as="span" size="xs" color="danger">
                            {err()}
                          </Text>
                        )}
                      </Show>
                    </div>
                  )}
                </For>
              </Stack>
            </Show>
          </Show>
        </div>
      </div>
    </>
  );
}

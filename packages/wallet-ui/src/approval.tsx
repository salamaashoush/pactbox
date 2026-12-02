import {
  Badge,
  Button,
  Checkbox,
  Code,
  type DescriptionItem,
  DescriptionList,
  IconButton,
  Inline,
  InlineAlert,
  Stack,
  Text,
  ValueInspector,
  confirm,
} from "@barqjs/arc";
import { For, Show, createSignal } from "@barqjs/core";
import { Check } from "@barqjs/lucide/icons/check";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { ChevronRight } from "@barqjs/lucide/icons/chevron-right";
import { Copy } from "@barqjs/lucide/icons/copy";
import { HandCoins } from "@barqjs/lucide/icons/hand-coins";
import { Send } from "@barqjs/lucide/icons/send";
import { ShieldCheck } from "@barqjs/lucide/icons/shield-check";
import { Terminal } from "@barqjs/lucide/icons/terminal";
import { Input } from "@barqjs/ui/input";
import type { DevWallet, Review } from "@pact-toolbox/dev-wallet";
import type { Account } from "@pact-toolbox/wallet";

import { walletStyles } from "./styles.ts";
import { inspectedOf } from "./values.ts";
import { AccountAvatar, WalletBrandIcon } from "./wallet-icons.tsx";

function facts(review: Review, hideCode = false): DescriptionItem[] {
  const list: DescriptionItem[] = [
    { id: "network", term: "Network", details: review.network ?? "none named" },
    { id: "chain", term: "Chain", details: review.chain },
    { id: "sender", term: "Sender, who pays gas", details: <Code>{review.sender}</Code> },
    {
      id: "fee",
      term: "Most it can cost",
      details: `${review.maxFee} KDA (${review.gasLimit.toLocaleString()} gas at ${review.gasPrice})`,
    },
  ];
  if (!hideCode) {
    list.push({ id: "code", term: "Code", details: <Code>{review.code}</Code> });
  }
  return list;
}

/** Identifies the managed amount on well-known fungible capabilities so reviewers see the limit at a glance. */
function managedHint(name: string, args: readonly string[]): string | null {
  const leaf = name.split(".").at(-1);
  if ((leaf === "TRANSFER" || leaf === "TRANSFER_XCHAIN") && args.length >= 3) {
    const amount = args[2];
    if (amount !== undefined) return `up to ${amount}`;
  }
  return null;
}

/** One command as the person approving it reads it: payload, message data, and each signer's capabilities. */
export function CommandReview(props: { review: Review; hideCode?: boolean }) {
  return (
    <Stack gap={1.5}>
      <DescriptionList
        aria-label="Command"
        density="compact"
        items={facts(props.review, props.hideCode === true)}
      />
      <ValueInspector
        aria-label="Message data"
        name="data"
        openLevels={1}
        value={inspectedOf(props.review.data)}
      />
      <For each={props.review.signers.filter((s) => s.held !== null)}>
        {(signer) => (
          <Stack gap={0.5}>
            <Text as="span" size="xs" weight="medium">
              {`${signer.held ?? ""} signs for`}
            </Text>
            <Show
              when={!signer.unrestricted}
              fallback={
                <InlineAlert tone="warning" title="Anything the code does">
                  This signature is scoped to no capability: it authorises every check of its key in
                  this transaction.
                </InlineAlert>
              }
            >
              <For each={signer.caps}>
                {(cap) => {
                  const limit = managedHint(cap.name, cap.args);
                  return (
                    <Inline gap={1}>
                      <Code>{`(${cap.name}${cap.args.map((a) => ` ${a}`).join("")})`}</Code>
                      <Show when={limit !== null}>
                        <Text as="span" size="xs" color="muted">
                          {limit ?? ""}
                        </Text>
                      </Show>
                    </Inline>
                  );
                }}
              </For>
            </Show>
          </Stack>
        )}
      </For>
    </Stack>
  );
}

/**
 * Asks the person whether the wallet signs what it was asked. A single command
 * gets one Sign/Decline decision; a batch of multiple commands lets the user
 * toggle each command or sign them all together. Commands refused by the Rust
 * gate are shown with why and are never signed regardless of the answer.
 */
export async function approveSigning(reviews: readonly Review[]): Promise<boolean[]> {
  const askable = reviews.filter((r) => r.verdict === "ask");
  if (askable.length === 0) {
    return reviews.map((r) => r.verdict === "silent");
  }
  const multi = askable.length > 1;
  const [selected, setSelected] = createSignal<ReadonlySet<string>>(
    new Set(askable.map((r) => r.hash)),
  );

  function toggle(hash: string, on: boolean): void {
    const next = new Set(selected());
    if (on) next.add(hash);
    else next.delete(hash);
    setSelected(next);
  }

  const yes = await confirm({
    title:
      askable.length === 1 ? "Sign this transaction?" : `Sign ${String(askable.length)} transactions?`,
    description: "The development wallet signs with the keys it holds open.",
    confirmLabel: "Sign",
    cancelLabel: "Decline",
    details: () => (
      <Stack gap={3}>
        <For each={reviews.map((review, index) => ({ review, index }))} keyed={(item) => `${item.review.hash}-${String(item.index)}`}>
          {(item) => {
            const review = () => item().review;
            const verdict = review().verdict;
            if (typeof verdict === "object") {
              return (
                <InlineAlert tone="danger" title="Not signed">
                  {verdict.refused}
                </InlineAlert>
              );
            }
            if (multi && verdict === "ask") {
              const hash = review().hash;
              return (
                <div class={walletStyles.batchItem}>
                  <Stack gap={1.5}>
                    <label
                      style={{
                        display: "inline-flex",
                        "align-items": "center",
                        gap: "calc(var(--spacing) * 2)",
                        "font-size": "0.8125rem",
                        cursor: "pointer",
                      }}
                    >
                      <Checkbox
                        aria-label={`Include Chain ${review().chain}`}
                        isSelected={selected().has(hash)}
                        onChange={(checked) => toggle(hash, checked)}
                      />
                      <span>{`Chain ${review().chain}`}</span>
                    </label>
                    <CommandReview review={review()} />
                  </Stack>
                </div>
              );
            }
            return <CommandReview review={review()} />;
          }}
        </For>
      </Stack>
    ),
  });

  if (!yes) {
    return reviews.map(() => false);
  }
  const chosen = selected();
  return reviews.map((r) => {
    if (typeof r.verdict === "object") return false;
    if (r.verdict === "silent") return true;
    return multi ? chosen.has(r.hash) : true;
  });
}

/**
 * Prompts the user inline to unlock one or more sealed stored keys when a
 * signing request references them. Returns `true` if every requested key was
 * unlocked, `false` if the user cancelled.
 */
export async function requestUnlock(
  wallet: DevWallet,
  names: readonly string[],
): Promise<boolean> {
  for (const name of names) {
    let lastError: string | null = null;
    let unlocked = false;
    while (!unlocked) {
      const [passphrase, setPassphrase] = createSignal("");
      const errorText = lastError;
      const yes = await confirm({
        title: `Unlock key "${name}"`,
        description: "This transaction needs a signature from a sealed wallet key.",
        confirmLabel: "Unlock",
        cancelLabel: "Cancel",
        details: () => (
          <Stack gap={2}>
            <Show when={errorText !== null}>
              <InlineAlert tone="danger">{errorText ?? ""}</InlineAlert>
            </Show>
            <Input
              type="password"
              size="sm"
              aria-label={`Passphrase for ${name}`}
              placeholder="Enter key passphrase…"
              autoComplete="current-password"
              value={passphrase()}
              onInput={(e) => setPassphrase((e.currentTarget as HTMLInputElement).value)}
            />
          </Stack>
        ),
      });
      if (!yes) return false;
      try {
        await wallet.unlock(name, passphrase());
        unlocked = true;
      } catch (err) {
        lastError = String(err).replace(/^Error: /, "");
      }
    }
  }
  return true;
}

const shortAddr = (account: string): string =>
  account.length > 22 ? `${account.slice(0, 10)}…${account.slice(-6)}` : account;

export interface ConnectionApprovalRequest {
  readonly origin: string;
  readonly appName?: string;
  readonly appIcon?: string;
  readonly walletName?: string;
  readonly networkId: string;
  readonly accounts: readonly Account[];
  /** Optional currently active account name/label to place first and pre-select. */
  readonly preferredAccount?: string;
}

/**
 * Wallet-side connection approval popup shown by the host Dev Wallet when a
 * dApp invokes `kda_connect` through the Kadena wallet protocol. Lets the user
 * choose which accounts to expose to the requesting dApp, or reject.
 */
export async function requestConnection(
  req: ConnectionApprovalRequest,
): Promise<readonly Account[] | null> {
  const ordered = [...req.accounts].sort((a, b) => {
    const aPref =
      req.preferredAccount !== undefined &&
      (a.label === req.preferredAccount || a.accountName === req.preferredAccount);
    const bPref =
      req.preferredAccount !== undefined &&
      (b.label === req.preferredAccount || b.accountName === req.preferredAccount);
    if (aPref && !bPref) return -1;
    if (!aPref && bPref) return 1;
    return 0;
  });

  const [selected, setSelected] = createSignal<ReadonlySet<string>>(
    new Set(ordered.map((a) => a.accountName)),
  );

  function toggleAccount(accountName: string): void {
    const next = new Set(selected());
    if (next.has(accountName)) next.delete(accountName);
    else next.add(accountName);
    setSelected(next);
  }

  function toggleAll(): void {
    if (selected().size === ordered.length) {
      setSelected(new Set(ordered[0] ? [ordered[0].accountName] : []));
    } else {
      setSelected(new Set(ordered.map((a) => a.accountName)));
    }
  }

  const label = req.appName ?? req.origin;
  const walletLabel = req.walletName ?? "Playground Dev Wallet";
  const appInitial = (label.replace(/^https?:\/\//, "")[0] ?? "D").toUpperCase();

  const yes = await confirm({
    title: "Connection request",
    description: `${label} would like to connect to ${walletLabel}.`,
    confirmLabel: "Connect",
    cancelLabel: "Reject",
    details: () => (
      <Stack gap={3}>
        <div class={walletStyles.approvalHero}>
          <div class={walletStyles.approvalBridgeRow}>
            <span class={walletStyles.approvalAppBadge} aria-hidden="true">
              <Show when={req.appIcon !== undefined} fallback={appInitial}>
                <img
                  src={req.appIcon ?? ""}
                  alt=""
                  style={{ width: "100%", height: "100%", "object-fit": "cover" }}
                />
              </Show>
            </span>
            <span class={walletStyles.approvalBridgeDots} aria-hidden="true">
              <span class={walletStyles.approvalBridgeDot} />
              <span class={walletStyles.approvalBridgeDot} />
              <span class={walletStyles.approvalBridgeDot} />
            </span>
            <WalletBrandIcon id="playground" size={40} />
          </div>
          <span class={walletStyles.approvalOriginPill}>
            <span>{req.origin}</span>
            <span>·</span>
            <span>{req.networkId}</span>
          </span>
        </div>

        <Stack gap={1.5}>
          <div class={walletStyles.approvalListHeader}>
            <span class={walletStyles.connectSectionLabel}>
              {`Accounts (${String(selected().size)} of ${String(ordered.length)})`}
            </span>
            <Show when={ordered.length > 1}>
              <button
                type="button"
                class={walletStyles.approvalGhostToggle}
                onClick={toggleAll}
              >
                {selected().size === ordered.length ? "Primary only" : "Select all"}
              </button>
            </Show>
          </div>
          <div class={walletStyles.approvalAcctList} role="list" aria-label="Accounts to share">
            <For each={ordered} keyed={(a) => a.accountName}>
              {(acct) => {
                const checked = () => selected().has(acct().accountName);
                const displayName = () => acct().label ?? shortAddr(acct().accountName);
                return (
                  <div
                    role="listitem"
                    class={
                      checked()
                        ? `${walletStyles.approvalAcctRow} ${walletStyles.approvalAcctRowChecked}`
                        : walletStyles.approvalAcctRow
                    }
                    onClick={(e: MouseEvent) => {
                      const target = e.target as HTMLElement | null;
                      if (target?.closest('input, button, [role="checkbox"], label') !== null) {
                        return;
                      }
                      toggleAccount(acct().accountName);
                    }}
                  >
                    <span class={walletStyles.walletTileLeft}>
                      <AccountAvatar seed={acct().accountName} label={displayName()} size={26} />
                      <span class={walletStyles.walletTileText}>
                        <span class={walletStyles.walletTileName}>{displayName()}</span>
                        <span class={walletStyles.walletTileSubMono} title={acct().accountName}>
                          {shortAddr(acct().accountName)}
                        </span>
                      </span>
                    </span>
                    <Checkbox
                      aria-label={`Share ${displayName()}`}
                      isSelected={checked()}
                      onChange={() => toggleAccount(acct().accountName)}
                    />
                  </div>
                );
              }}
            </For>
          </div>
        </Stack>

        <div class={walletStyles.approvalPermList}>
          <span class={walletStyles.approvalPermRow}>
            <ShieldCheck size={14} aria-hidden="true" />
            <span>View selected account addresses and balances</span>
          </span>
          <span class={walletStyles.approvalPermRow}>
            <ShieldCheck size={14} aria-hidden="true" />
            <span>Request KIP-15 QuickSign signatures (verified in Rust)</span>
          </span>
        </div>
      </Stack>
    ),
  });

  if (!yes) return null;
  const chosen = ordered.filter((a) => selected().has(a.accountName));
  return chosen.length > 0 ? chosen : null;
}

export interface ExternalSigningRequest {
  readonly origin: string;
  readonly appName?: string;
  readonly appIcon?: string;
  readonly walletName?: string;
  readonly reviews: readonly Review[];
  /** Optional friendly name of the gas-paying sender account (e.g. "alice" or "bob"). */
  readonly senderLabel?: string;
  /** Optional live balance on the target chain (`null` means the account does not exist on-chain yet). */
  readonly senderBalance?: string | null;
  /** Optional 1-click faucet handler to fund an unfunded sender before signing on local devnet. */
  readonly onFundSender?: () => Promise<string | null>;
}

export interface ExternalSigningResult {
  readonly approved: boolean;
  readonly autoApprove: boolean;
}

interface ParsedIntent {
  readonly kind: "transfer" | "call" | "raw";
  readonly title: string;
  readonly moduleName: string | null;
  readonly args: readonly { key: string; value: string }[];
}

function formatInspectedValue(value: unknown): string {
  if (typeof value === "object" && value !== null && "kind" in value) {
    const rec = value as {
      kind?: string;
      value?: unknown;
      text?: string;
      items?: unknown[];
      entries?: { key: string; value: unknown }[];
    };
    switch (rec.kind) {
      case "string":
        return typeof rec.value === "string" ? `"${rec.value}"` : String(rec.value ?? "");
      case "integer":
      case "decimal":
      case "time":
        return String(rec.value ?? "");
      case "boolean":
        return rec.value === true ? "true" : "false";
      case "null":
        return "null";
      case "list": {
        const parts = (rec.items ?? []).map(formatInspectedValue);
        const text = `[${parts.join(", ")}]`;
        return text.length > 72 ? `${text.slice(0, 69)}…` : text;
      }
      case "object": {
        const parts = (rec.entries ?? []).map((e) => `${e.key}: ${formatInspectedValue(e.value)}`);
        const text = `{ ${parts.join(", ")} }`;
        return text.length > 72 ? `${text.slice(0, 69)}…` : text;
      }
      case "other":
        return rec.text ?? "";
    }
  }
  if (typeof value === "string") return `"${value}"`;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  if (value === null || value === undefined) return "null";
  try {
    const text = JSON.stringify(value);
    return text.length > 72 ? `${text.slice(0, 69)}…` : text;
  } catch {
    return String(value);
  }
}

function extractDataEntries(data: unknown): { key: string; value: string }[] {
  if (typeof data !== "object" || data === null) return [];
  const rec = data as { kind?: string; entries?: { key: string; value: unknown }[] };
  if (rec.kind === "object" && Array.isArray(rec.entries)) {
    return rec.entries.map((entry) => ({
      key: entry.key,
      value: formatInspectedValue(entry.value),
    }));
  }
  if (Array.isArray(data)) return [];
  return Object.entries(data as Record<string, unknown>).map(([key, value]) => ({
    key,
    value: formatInspectedValue(value),
  }));
}

function humanizeFunctionName(fnName: string): string {
  const words = fnName
    .split(/[-_]+/)
    .filter((w) => w.length > 0)
    .map((w, i) => (i === 0 ? w.charAt(0).toUpperCase() + w.slice(1) : w));
  return words.join(" ") || fnName;
}

/** Checks whether `code` contains exactly one balanced top-level S-expression (ignoring strings and `;` comments). */
function isSingleTopLevelExpr(code: string): boolean {
  let depth = 0;
  let exprs = 0;
  let inString = false;
  let escaped = false;
  let inComment = false;
  for (let i = 0; i < code.length; i++) {
    const ch = code[i]!;
    if (inComment) {
      if (ch === "\n") inComment = false;
      continue;
    }
    if (inString) {
      if (escaped) {
        escaped = false;
      } else if (ch === "\\") {
        escaped = true;
      } else if (ch === '"') {
        inString = false;
      }
      continue;
    }
    if (ch === ";") {
      inComment = true;
      continue;
    }
    if (ch === '"') {
      if (depth === 0) return false;
      inString = true;
      continue;
    }
    if (ch === "(") {
      if (depth === 0) {
        exprs++;
        if (exprs > 1) return false;
      }
      depth++;
    } else if (ch === ")") {
      depth--;
      if (depth < 0) return false;
    } else if (!/\s/.test(ch) && depth === 0) {
      return false;
    }
  }
  return exprs === 1 && depth === 0 && !inString;
}

/** Extracts a concise, human-readable summary of single-call Pact transactions (never hiding multi-expr payloads). */
function summarizeReview(review: Review): ParsedIntent {
  const trimmed = review.code.trim();
  const dataEntries = extractDataEntries(review.data);

  if (!isSingleTopLevelExpr(trimmed)) {
    return {
      kind: "raw",
      title: "Multi-expression Pact transaction",
      moduleName: null,
      args: dataEntries,
    };
  }

  const callMatch = /^\(\s*([a-zA-Z0-9_-]+(?:\.[a-zA-Z0-9_-]+)+)\b/.exec(trimmed);
  if (callMatch && callMatch[1]) {
    const fullTarget = callMatch[1];
    const lastDot = fullTarget.lastIndexOf(".");
    const moduleName = lastDot > 0 ? fullTarget.slice(0, lastDot) : null;
    const fnName = lastDot > 0 ? fullTarget.slice(lastDot + 1) : fullTarget;
    if (
      moduleName === "coin" &&
      (fnName === "transfer" || fnName === "transfer-create" || fnName === "transfer-crosschain")
    ) {
      return {
        kind: "transfer",
        title: fnName === "transfer-crosschain" ? "Cross-chain KDA transfer" : "Transfer KDA",
        moduleName: fullTarget,
        args: dataEntries,
      };
    }
    return {
      kind: "call",
      title: humanizeFunctionName(fnName),
      moduleName: fullTarget,
      args: dataEntries,
    };
  }
  return {
    kind: "raw",
    title: "Execute Pact transaction",
    moduleName: null,
    args: dataEntries,
  };
}

function describeCapability(
  name: string,
  args: readonly string[],
  maxFee: string,
): { title: string; detail: string; raw: string } {
  const raw = `(${name}${args.map((a) => ` ${a}`).join("")})`;
  const leaf = name.split(".").at(-1);
  if (name === "coin.GAS" || leaf === "GAS") {
    return {
      title: "Pay network gas fee",
      detail: `Up to ${maxFee} KDA`,
      raw,
    };
  }
  if ((leaf === "TRANSFER" || leaf === "TRANSFER_XCHAIN") && args.length >= 3) {
    const to = args[1] ? shortAddr(args[1].replace(/^"|"$/g, "")) : "";
    const amount = args[2] ?? "";
    return {
      title: leaf === "TRANSFER_XCHAIN" ? "Cross-chain transfer" : "Transfer funds",
      detail: `Up to ${amount} KDA${to ? ` → ${to}` : ""}`,
      raw,
    };
  }
  return {
    title: name,
    detail: args.length > 0 ? args.join(", ") : "Scoped capability",
    raw,
  };
}

function formatCompactKda(balance: string | null): string {
  if (balance === null) return "0 KDA";
  const num = Number.parseFloat(balance);
  if (!Number.isFinite(num)) return `${balance} KDA`;
  if (Math.abs(num) >= 1) {
    return `${num.toLocaleString(undefined, { maximumFractionDigits: 4 })} KDA`;
  }
  return `${num.toLocaleString(undefined, { maximumFractionDigits: 6 })} KDA`;
}

function isBalanceUnfunded(balance: string | null | undefined): boolean {
  if (balance === undefined) return false;
  if (balance === null) return true;
  const num = Number.parseFloat(balance);
  return Number.isNaN(num) || num <= 0;
}

/**
 * Wallet-side transaction signing approval popup shown by the host Dev Wallet
 * when a dApp submits a `kda_requestQuickSign` request through the Kadena
 * wallet protocol.
 */
export async function approveExternalSigning(
  req: ExternalSigningRequest,
): Promise<ExternalSigningResult> {
  const [autoApprove, setAutoApprove] = createSignal(false);
  const [copiedHash, setCopiedHash] = createSignal<string | null>(null);
  const [rawOpen, setRawOpen] = createSignal<ReadonlySet<string>>(new Set());
  const [balance, setBalance] = createSignal<string | null | undefined>(req.senderBalance);
  const [funding, setFunding] = createSignal(false);
  const [fundError, setFundError] = createSignal<string | null>(null);

  const label = req.appName ?? req.origin;
  const count = req.reviews.length;
  const first = req.reviews[0];
  const anyRefused = req.reviews.some((r) => typeof r.verdict === "object");

  function copyCode(hash: string, code: string): void {
    void navigator.clipboard?.writeText(code).catch(() => {});
    setCopiedHash(hash);
    setTimeout(() => {
      if (copiedHash() === hash) setCopiedHash(null);
    }, 1400);
  }

  function toggleRaw(hash: string): void {
    const next = new Set(rawOpen());
    if (next.has(hash)) next.delete(hash);
    else next.add(hash);
    setRawOpen(next);
  }

  async function fundNow(): Promise<void> {
    if (!req.onFundSender || funding()) return;
    setFunding(true);
    setFundError(null);
    try {
      const updated = await req.onFundSender();
      setBalance(updated ?? "20.0");
    } catch (err) {
      setFundError(String(err).replace(/^Error: /, ""));
    } finally {
      setFunding(false);
    }
  }

  const networksSummary = (() => {
    const unique = [...new Set(req.reviews.map((r) => r.network ?? "development"))];
    return unique.length > 0 ? unique.join(", ") : "development";
  })();
  const chainsSummary = (() => {
    const unique = [...new Set(req.reviews.map((r) => r.chain))];
    return unique.length === 1 ? `Chain ${unique[0]}` : `Chains ${unique.join(", ")}`;
  })();

  const yes = await confirm({
    title: count === 1 ? "Confirm transaction" : `Confirm ${String(count)} transactions`,
    description: `${label} is requesting your signature on ${networksSummary}.`,
    confirmLabel: "Approve & Sign",
    cancelLabel: "Reject",
    details: () => (
      <Stack gap={2.5}>
        <div class={walletStyles.approvalOriginBar}>
          <span class={walletStyles.approvalOriginLeft}>
            <WalletBrandIcon id="playground" size={28} />
            <span class={walletStyles.walletTileText}>
              <span class={walletStyles.walletTileName}>{label}</span>
              <span class={walletStyles.walletTileSub}>
                {first ? `${networksSummary} · ${chainsSummary}` : req.origin}
              </span>
            </span>
          </span>
          <Badge variant="secondary">KIP-15</Badge>
        </div>

        <For
          each={req.reviews.map((review, index) => ({ review, index }))}
          keyed={(item) => `${item.review.hash}-${String(item.index)}`}
        >
          {(item) => {
            const review = () => item().review;
            const verdict = () => review().verdict;
            const heldSigners = () => review().signers.filter((s) => s.held !== null);
            const intent = () => summarizeReview(review());
            const matchesFirstBalance = () =>
              first !== undefined &&
              review().sender === first.sender &&
              review().chain === first.chain;
            const senderName = () =>
              (matchesFirstBalance() ? req.senderLabel : undefined) ??
              heldSigners()[0]?.held ??
              shortAddr(review().sender);
            const showDetails = () => rawOpen().has(review().hash);
            const unfunded = () => matchesFirstBalance() && isBalanceUnfunded(balance());

            return (
              <Stack gap={2}>
                <Show when={typeof verdict() === "object"}>
                  <InlineAlert tone="danger" title="Refused by wallet policy">
                    {(() => {
                      const v = verdict();
                      return typeof v === "object" ? v.refused : "";
                    })()}
                  </InlineAlert>
                </Show>

                {/* Human-readable action summary card */}
                <div class={walletStyles.approvalIntentCard}>
                  <div class={walletStyles.approvalIntentHead}>
                    <span class={walletStyles.approvalIntentTitleWrap}>
                      <span class={walletStyles.approvalIntentIcon} aria-hidden="true">
                        {intent().kind === "transfer" ? (
                          <Send size={15} />
                        ) : (
                          <Terminal size={15} />
                        )}
                      </span>
                      <span class={walletStyles.walletTileText}>
                        <span class={walletStyles.approvalIntentTitle}>{intent().title}</span>
                        <Show when={intent().moduleName !== null}>
                          <span class={walletStyles.approvalIntentModule}>
                            {intent().moduleName ?? ""}
                          </span>
                        </Show>
                      </span>
                    </span>
                  </div>

                  <Show when={intent().args.length > 0}>
                    <div class={walletStyles.approvalArgList}>
                      <For each={intent().args}>
                        {(arg) => (
                          <div class={walletStyles.approvalArgRow}>
                            <span class={walletStyles.approvalArgKey}>{arg.key}</span>
                            <span class={walletStyles.approvalArgVal}>{arg.value}</span>
                          </div>
                        )}
                      </For>
                    </div>
                  </Show>
                </div>

                {/* Signing account + live balance */}
                <div class={walletStyles.approvalSenderCard}>
                  <span class={walletStyles.walletTileLeft}>
                    <AccountAvatar
                      seed={review().sender}
                      label={senderName()}
                      size={28}
                    />
                    <span class={walletStyles.walletTileText}>
                      <span class={walletStyles.walletTileName}>{senderName()}</span>
                      <span class={walletStyles.walletTileSub} title={review().sender}>
                        {shortAddr(review().sender)}
                      </span>
                    </span>
                  </span>
                  <Show when={matchesFirstBalance() && balance() !== undefined}>
                    <span
                      title={balance() === null ? "Not funded on this chain" : `${balance() ?? "0"} KDA`}
                      class={
                        unfunded()
                          ? `${walletStyles.approvalBalanceBadge} ${walletStyles.approvalBalanceWarn}`
                          : walletStyles.approvalBalanceBadge
                      }
                    >
                      {formatCompactKda(balance() ?? null)}
                    </span>
                  </Show>
                  <Show when={count > 1}>
                    <Badge variant="secondary">
                      {`${review().network ?? "development"} · Ch ${review().chain}`}
                    </Badge>
                  </Show>
                </div>

                {/* Pre-sign gas guard when sender has no balance on this chain */}
                <Show when={unfunded()}>
                  <InlineAlert
                    tone="warning"
                    title={`Insufficient gas on Chain ${review().chain}`}
                  >
                    <Stack gap={1.5}>
                      <Text as="p" size="xs">
                        {`${senderName()} has no KDA on Chain ${review().chain} to pay the gas fee (up to ${review().maxFee} KDA).`}
                      </Text>
                      <Show when={fundError() !== null}>
                        <Text as="p" size="xs" color="danger">
                          {fundError() ?? ""}
                        </Text>
                      </Show>
                      <Show when={req.onFundSender !== undefined}>
                        <div>
                          <Button
                            size="xs"
                            variant="outline"
                            isDisabled={funding()}
                            onPress={() => void fundNow()}
                          >
                            <HandCoins size={13} aria-hidden="true" />
                            {funding() ? "Funding…" : `Fund ${senderName()} +20 KDA`}
                          </Button>
                        </div>
                      </Show>
                    </Stack>
                  </InlineAlert>
                </Show>

                {/* Structured permissions / capabilities */}
                <For each={heldSigners()}>
                  {(signer) => (
                    <Stack gap={1}>
                      <span class={walletStyles.connectSectionLabel}>
                        {`Permissions (${signer.held ?? ""})`}
                      </span>
                      <Show
                        when={!signer.unrestricted}
                        fallback={
                          <InlineAlert tone="warning" title="Unrestricted signature">
                            This signature has no scoped capabilities and can authorize any guard check for its key.
                          </InlineAlert>
                        }
                      >
                        <div class={walletStyles.approvalCapList}>
                          <For each={signer.caps}>
                            {(cap) => {
                              const desc = describeCapability(
                                cap.name,
                                cap.args,
                                review().maxFee,
                              );
                              return (
                                <div class={walletStyles.approvalCapItem}>
                                  <span class={walletStyles.walletTileText}>
                                    <span class={walletStyles.approvalCapTitle}>{desc.title}</span>
                                    <span class={walletStyles.approvalCapDesc}>{desc.detail}</span>
                                  </span>
                                  <span class={walletStyles.approvalCapChip} title={desc.raw}>
                                    {cap.name}
                                  </span>
                                </div>
                              );
                            }}
                          </For>
                        </div>
                      </Show>
                    </Stack>
                  )}
                </For>

                {/* Always show exact Pact expression to prevent visual spoofing */}
                <div class={walletStyles.approvalCodeCard}>
                  <div class={walletStyles.approvalCodeHead}>
                    <span>Pact expression</span>
                    <IconButton
                      label="Copy Pact code"
                      size="xs"
                      variant="ghost"
                      onPress={() => copyCode(review().hash, review().code)}
                    >
                      {copiedHash() === review().hash ? <Check /> : <Copy />}
                    </IconButton>
                  </div>
                  <div class={walletStyles.approvalCodeBox}>{review().code}</div>
                </div>

                {/* Collapsible gas & message data details */}
                <button
                  type="button"
                  class={walletStyles.approvalDisclosureBtn}
                  onClick={() => toggleRaw(review().hash)}
                >
                  <span>
                    {showDetails() ? "Hide gas & message data" : "View gas & message data"}
                  </span>
                  {showDetails() ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                </button>

                <Show when={showDetails()}>
                  <Stack gap={2}>
                    <div class={walletStyles.approvalMetaGrid}>
                      <div class={walletStyles.approvalMetaCell}>
                        <span class={walletStyles.approvalMetaLabel}>Gas limit</span>
                        <span class={walletStyles.approvalMetaValue}>
                          {`${review().gasLimit.toLocaleString()} @ ${review().gasPrice}`}
                        </span>
                      </div>
                      <div class={walletStyles.approvalMetaCell}>
                        <span class={walletStyles.approvalMetaLabel}>Max fee</span>
                        <span class={walletStyles.approvalMetaValue}>
                          {`${review().maxFee} KDA`}
                        </span>
                      </div>
                    </div>

                    <ValueInspector
                      aria-label="Message data"
                      name="data"
                      openLevels={0}
                      value={inspectedOf(review().data)}
                    />
                  </Stack>
                </Show>
              </Stack>
            );
          }}
        </For>

        <Show when={!anyRefused}>
          <label
            style={{
              display: "inline-flex",
              "align-items": "center",
              gap: "calc(var(--spacing) * 2)",
              "font-size": "0.75rem",
              color: "var(--muted-foreground)",
              cursor: "pointer",
            }}
          >
            <Checkbox
              aria-label="Auto-approve local dev transactions for this session"
              isSelected={autoApprove()}
              onChange={(checked) => setAutoApprove(checked)}
            />
            <span>Auto-approve local dev transactions for this session</span>
          </label>
        </Show>
      </Stack>
    ),
  });

  return { approved: yes && !anyRefused, autoApprove: yes && autoApprove() };
}

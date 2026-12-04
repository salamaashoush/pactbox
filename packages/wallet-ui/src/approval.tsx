import {
  Badge,
  Button,
  Checkbox,
  Code,
  Collapsible,
  CopyButton,
  CollapsibleContent,
  CollapsibleTrigger,
  type DescriptionItem,
  DescriptionList,
  Field,
  FieldLabel,
  FieldTitle,
  HashDisplay,
  Inline,
  InlineAlert,
  List,
  ListItem,
  PersonAvatar,
  Stack,
  Text,
  ValueInspector,
  confirm,
} from "@barqjs/arc";
import { For, Show, createSignal } from "@barqjs/core";
import { ChevronRight } from "@barqjs/lucide/icons/chevron-right";
import { HandCoins } from "@barqjs/lucide/icons/hand-coins";
import { Send } from "@barqjs/lucide/icons/send";
import { ShieldCheck } from "@barqjs/lucide/icons/shield-check";
import { Terminal } from "@barqjs/lucide/icons/terminal";
import { Input } from "@barqjs/ui/input";
import type { DevWallet, Review } from "@pact-toolbox/dev-wallet";
import type { Account } from "@pact-toolbox/wallet";

import { inspectedOf } from "./values.ts";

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
                <Stack gap={1.5}>
                  <FieldLabel>
                    <Field orientation="horizontal">
                      <Checkbox isSelected={selected().has(hash)} onChange={(checked) => toggle(hash, checked)} />
                      <FieldTitle>{`Sign on chain ${review().chain}`}</FieldTitle>
                    </Field>
                  </FieldLabel>
                  <CommandReview review={review()} />
                </Stack>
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

  function toggleAll(): void {
    if (selected().size === ordered.length) {
      setSelected(new Set(ordered[0] ? [ordered[0].accountName] : []));
    } else {
      setSelected(new Set(ordered.map((a) => a.accountName)));
    }
  }

  const label = req.appName ?? req.origin;
  const walletLabel = req.walletName ?? "Playground Dev Wallet";

  const yes = await confirm({
    title: "Connection request",
    description: `${label} would like to connect to ${walletLabel}.`,
    confirmLabel: "Connect",
    cancelLabel: "Reject",
    details: () => (
      <Stack gap={3}>
        <DescriptionList
          density="compact"
          layout="inline"
          items={[
            { id: "app", term: "App", details: label },
            { id: "origin", term: "Origin", details: <Code>{req.origin}</Code> },
            { id: "network", term: "Network", details: <Badge variant="secondary">{req.networkId}</Badge> },
          ]}
        />
        <Stack gap={1}>
          <Inline gap={2} align="center" justify="between">
            <Text as="span" size="xs" color="muted">
              {`Accounts to share (${String(selected().size)} of ${String(ordered.length)})`}
            </Text>
            <Show when={ordered.length > 1}>
              <Button size="xs" variant="ghost" onPress={toggleAll}>
                {selected().size === ordered.length ? "Primary only" : "Select all"}
              </Button>
            </Show>
          </Inline>
          <List
            aria-label="Accounts to share"
            items={ordered}
            getKey={(a) => a.accountName}
            getTextValue={(a) => a.label ?? a.accountName}
            selectionMode="multiple"
            virtual={{ rowHeight: 44, height: "14rem" }}
            selectedKeys={selected()}
            onSelectionChange={(keys) =>
              setSelected(keys === "all" ? new Set(ordered.map((a) => a.accountName)) : new Set([...keys].map(String)))
            }
          >
            {(acct) => (
              <ListItem
                size="xs"
                title={acct.label ?? shortAddr(acct.accountName)}
                description={<HashDisplay value={acct.accountName} chars={8} copyable={false} />}
                media={<PersonAvatar person={{ name: acct.label ?? acct.accountName }} size="sm" />}
                mediaVariant="image"
              />
            )}
          </List>
        </Stack>
        <Stack gap={1}>
          <Inline gap={1.5} align="center">
            <ShieldCheck size={14} aria-hidden="true" />
            <Text as="span" size="xs" color="muted">
              View the shared accounts and their balances
            </Text>
          </Inline>
          <Inline gap={1.5} align="center">
            <ShieldCheck size={14} aria-hidden="true" />
            <Text as="span" size="xs" color="muted">
              Ask for KIP-15 quicksign signatures, each verified in Rust
            </Text>
          </Inline>
        </Stack>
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
  const [balance, setBalance] = createSignal<string | null | undefined>(req.senderBalance);
  const [funding, setFunding] = createSignal(false);
  const [fundError, setFundError] = createSignal<string | null>(null);

  const label = req.appName ?? req.origin;
  const count = req.reviews.length;
  const first = req.reviews[0];
  const anyRefused = req.reviews.some((r) => typeof r.verdict === "object");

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
      <Stack gap={3}>
        <DescriptionList
          density="compact"
          layout="inline"
          items={[
            { id: "app", term: "App", details: label },
            { id: "network", term: "Network", details: first ? `${networksSummary} · ${chainsSummary}` : req.origin },
          ]}
        />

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
              first !== undefined && review().sender === first.sender && review().chain === first.chain;
            const senderName = () =>
              (matchesFirstBalance() ? req.senderLabel : undefined) ??
              heldSigners()[0]?.held ??
              shortAddr(review().sender);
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

                <DescriptionList
                  density="compact"
                  layout="inline"
                  items={[
                    {
                      id: "action",
                      term: "Action",
                      details: (
                        <Inline gap={1.5} align="center">
                          {intent().kind === "transfer" ? <Send size={14} aria-hidden="true" /> : <Terminal size={14} aria-hidden="true" />}
                          <Text as="span" size="sm" weight="medium">
                            {intent().title}
                          </Text>
                        </Inline>
                      ),
                    },
                    ...(intent().moduleName !== null
                      ? [{ id: "function", term: "Function", details: <Code>{intent().moduleName ?? ""}</Code> }]
                      : []),
                    ...intent().args.map((arg) => ({ id: `arg-${arg.key}`, term: arg.key, details: <Code>{arg.value}</Code> })),
                    { id: "signer", term: "Signer", details: senderName() },
                    {
                      id: "account",
                      term: "Account",
                      details: <HashDisplay value={review().sender} chars={8} copyable={false} />,
                    },
                    ...(matchesFirstBalance() && balance() !== undefined
                      ? [
                          {
                            id: "balance",
                            term: `Balance on chain ${review().chain}`,
                            details:
                              balance() === null ? (
                                <Badge variant="destructive">Not funded</Badge>
                              ) : (
                                <Text as="span" size="sm" numeric>{`${balance() ?? "0"} KDA`}</Text>
                              ),
                          },
                        ]
                      : []),
                    ...(count > 1
                      ? [{ id: "chain", term: "Chain", details: `${review().network ?? "development"} · ${review().chain}` }]
                      : []),
                  ]}
                />

                <Show when={unfunded()}>
                  <InlineAlert
                    tone="warning"
                    title={`No gas on chain ${review().chain}`}
                    actions={
                      <Show when={req.onFundSender !== undefined}>
                        <Button size="xs" variant="outline" isDisabled={funding()} onPress={() => void fundNow()}>
                          <HandCoins aria-hidden="true" />
                          {funding() ? "Funding…" : `Fund ${senderName()} +20 KDA`}
                        </Button>
                      </Show>
                    }
                  >
                    {`${senderName()} has no KDA on chain ${review().chain} for the gas fee, up to ${review().maxFee} KDA.`}
                    <Show when={fundError() !== null}>
                      <Text as="p" size="xs" color="danger">
                        {fundError() ?? ""}
                      </Text>
                    </Show>
                  </InlineAlert>
                </Show>

                <For each={heldSigners()}>
                  {(signer) => (
                    <Show
                      when={!signer.unrestricted}
                      fallback={
                        <InlineAlert tone="warning" title={`Unrestricted signature (${signer.held ?? ""})`}>
                          This signature is scoped to no capability: it authorises every check of its key in this
                          transaction.
                        </InlineAlert>
                      }
                    >
                      <List
                        aria-label={`What ${signer.held ?? ""} allows`}
                        items={signer.caps.map((cap, i) => ({ id: String(i), ...cap }))}
                        section={() => ({ id: "caps", label: `What ${signer.held ?? ""} allows` })}
                      >
                        {(cap) => {
                          const desc = describeCapability(cap.name, cap.args, review().maxFee);
                          return <ListItem title={desc.title} description={desc.detail} meta={<Code>{cap.name}</Code>} />;
                        }}
                      </List>
                    </Show>
                  )}
                </For>

                <DescriptionList
                  density="compact"
                  items={[
                    {
                      id: "code",
                      term: "Pact expression",
                      details: <Code>{review().code}</Code>,
                      action: <CopyButton value={review().code} label="Copy Pact code" />,
                    },
                  ]}
                />

                <Collapsible>
                  <CollapsibleTrigger asChild>
                    <Button size="xs" variant="ghost">
                      <ChevronRight aria-hidden="true" />
                      Gas and message data
                    </Button>
                  </CollapsibleTrigger>
                  <CollapsibleContent>
                    <Stack gap={2}>
                      <DescriptionList
                        density="compact"
                        layout="inline"
                        items={[
                          { id: "gas", term: "Gas limit", details: `${review().gasLimit.toLocaleString()} at ${review().gasPrice}` },
                          { id: "fee", term: "Most it can cost", details: `${review().maxFee} KDA` },
                        ]}
                      />
                      <ValueInspector aria-label="Message data" name="data" openLevels={0} value={inspectedOf(review().data)} />
                    </Stack>
                  </CollapsibleContent>
                </Collapsible>
              </Stack>
            );
          }}
        </For>

        <Show when={!anyRefused}>
          <FieldLabel>
            <Field orientation="horizontal">
              <Checkbox isSelected={autoApprove()} onChange={(checked) => setAutoApprove(checked)} />
              <FieldTitle>Approve local development transactions without asking for this session</FieldTitle>
            </Field>
          </FieldLabel>
        </Show>
      </Stack>
    ),
  });

  return { approved: yes && !anyRefused, autoApprove: yes && autoApprove() };
}

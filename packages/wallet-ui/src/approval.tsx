import {
  Badge,
  Checkbox,
  Code,
  type DescriptionItem,
  DescriptionList,
  Inline,
  InlineAlert,
  Stack,
  Text,
  ValueInspector,
  confirm,
} from "@barqjs/arc";
import { For, Show, createSignal } from "@barqjs/core";
import { ShieldCheck } from "@barqjs/lucide/icons/shield-check";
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
                    <Checkbox
                      isSelected={selected().has(hash)}
                      onChange={(checked) => toggle(hash, checked)}
                    >
                      {`Chain ${review().chain}`}
                    </Checkbox>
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
            <input
              type="password"
              aria-label={`Passphrase for ${name}`}
              placeholder="Enter key passphrase…"
              autoComplete="current-password"
              class={walletStyles.unlockInput}
              value={passphrase()}
              onInput={(e) => setPassphrase(e.currentTarget.value)}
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

  const yes = await confirm({
    title: "Connect with Playground Dev Wallet",
    description: `${label} wants to connect to your accounts on ${req.networkId}.`,
    confirmLabel: "Connect",
    cancelLabel: "Reject",
    details: () => (
      <Stack gap={2.5}>
        <div class={walletStyles.approvalOriginBar}>
          <span class={walletStyles.approvalOriginLeft}>
            <WalletBrandIcon id="playground" size={28} />
            <span class={walletStyles.walletTileText}>
              <span class={walletStyles.walletTileName}>{label}</span>
              <span class={walletStyles.walletTileSub}>{req.origin}</span>
            </span>
          </span>
          <Badge variant="secondary">{req.networkId}</Badge>
        </div>

        <Stack gap={1}>
          <div style={{ display: "flex", "align-items": "center", "justify-content": "space-between" }}>
            <span class={walletStyles.connectSectionLabel}>
              {`Accounts to share (${String(selected().size)}/${String(ordered.length)})`}
            </span>
            <Show when={ordered.length > 1}>
              <button
                type="button"
                class={walletStyles.selectTrigger}
                style={{ "font-size": "0.75rem", color: "var(--primary)" }}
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
                    onClick={() => toggleAccount(acct().accountName)}
                  >
                    <span class={walletStyles.walletTileLeft}>
                      <AccountAvatar seed={acct().accountName} label={displayName()} size={24} />
                      <span class={walletStyles.walletTileText}>
                        <span class={walletStyles.walletTileName}>{displayName()}</span>
                        <span class={walletStyles.walletTileSub} title={acct().accountName}>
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

        <div class={walletStyles.approvalPermBox}>
          <span class={walletStyles.approvalPermRow}>
            <ShieldCheck size={13} aria-hidden="true" />
            <span>View selected account addresses and balances</span>
          </span>
          <span class={walletStyles.approvalPermRow}>
            <ShieldCheck size={13} aria-hidden="true" />
            <span>Request KIP-15 QuickSign signatures (each tx verified in Rust)</span>
          </span>
        </div>
      </Stack>
    ),
  });

  if (!yes) return null;
  const chosen = ordered.filter((a) => selected().has(a.accountName));
  return chosen.length > 0 ? chosen : ordered.slice(0, 1);
}

export interface ExternalSigningRequest {
  readonly origin: string;
  readonly appName?: string;
  readonly reviews: readonly Review[];
}

export interface ExternalSigningResult {
  readonly approved: boolean;
  readonly autoApprove: boolean;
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
  const label = req.appName ?? req.origin;
  const count = req.reviews.length;
  const first = req.reviews[0];
  const anyRefused = req.reviews.some((r) => typeof r.verdict === "object");

  const yes = await confirm({
    title: count === 1 ? "Sign transaction request" : `Sign ${String(count)} transaction requests`,
    description: `${label} is requesting a KIP-15 QuickSign signature from Playground Dev Wallet.`,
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
                {first ? `${first.network ?? "development"} · Chain ${first.chain}` : req.origin}
              </span>
            </span>
          </span>
          <Badge variant="secondary">KIP-15</Badge>
        </div>

        <For each={req.reviews.map((review, index) => ({ review, index }))} keyed={(item) => `${item.review.hash}-${String(item.index)}`}>
          {(item) => {
            const review = () => item().review;
            const verdict = review().verdict;
            return (
              <Stack gap={1.5}>
                <Show when={typeof verdict === "object"}>
                  <InlineAlert tone="danger" title="Refused by wallet policy">
                    {typeof verdict === "object" ? verdict.refused : ""}
                  </InlineAlert>
                </Show>
                <div class={walletStyles.approvalCodeBox}>{review().code}</div>
                <CommandReview review={review()} hideCode />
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

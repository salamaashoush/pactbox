import {
  AccountAvatar,
  type ApprovalGroup,
  type ApprovalItem,
  type ApprovalNotice,
  Button,
  Checkbox,
  Code,
  type DescriptionItem,
  Label,
  Stack,
  ValueInspector,
  confirm,
  requestApproval,
} from "@barqjs/arc";
import { AddressChip, TransferSummary, WalletIcon, shortAddress } from "@barqjs/arc-wallet";
import { createSignal } from "@barqjs/core";
import { HandCoins } from "@barqjs/lucide/icons/hand-coins";
import type { DevWallet, Review } from "@pactbox/dev-wallet";
import type { Account } from "@pactbox/wallet";

import { inspectedOf } from "./values.ts";
import { WalletBrandIcon } from "./wallet-icons.tsx";

type Capability = Review["signers"][number]["caps"][number];

/** A capability's argument as Pact wrote it, without the quotes around a string. */
function plain(argument: string | undefined): string {
  return (argument ?? "").replace(/^"(.*)"$/, "$1");
}

/** The module a capability belongs to: `coin` of `coin.TRANSFER`. */
function moduleOf(cap: Capability): string {
  return cap.name.slice(0, cap.name.lastIndexOf("."));
}

/** The unit a module's amounts are in: KDA for `coin`, the module's own name otherwise. */
function unitOf(cap: Capability): string {
  return moduleOf(cap) === "coin" ? "KDA" : moduleOf(cap);
}

function isTransfer(cap: Capability): boolean {
  return cap.name.endsWith(".TRANSFER") && cap.args.length === 3;
}

/** The one transfer a command is for, when its capabilities name exactly one. */
function transferOf(review: Review): Capability | undefined {
  const transfers = review.signers.flatMap((signer) => signer.caps.filter(isTransfer));
  return transfers.length === 1 ? transfers[0] : undefined;
}

/** A capability in the reader's words where it is one every wallet meets, and as Pact otherwise. */
function capabilityItem(cap: Capability, id: string, signer: string | undefined): ApprovalItem {
  if (cap.name.endsWith(".GAS") && cap.args.length === 0) {
    return { id, label: "Pay the gas fee", detail: cap.name };
  }
  if (isTransfer(cap)) {
    return {
      id,
      label: `Transfer ${plain(cap.args[2])} ${unitOf(cap)} to ${shortAddress(plain(cap.args[1]))}`,
      detail: cap.name,
    };
  }
  return { id, label: `(${[cap.name, ...cap.args].join(" ")})`, mono: true, detail: signer };
}

function refusalOf(review: Review): string | undefined {
  return typeof review.verdict === "object" ? review.verdict.refused : undefined;
}

function factsOf(review: Review): DescriptionItem[] {
  const schemes = [
    ...new Set(review.signers.filter((s) => s.held !== null && s.scheme !== "ED25519").map((s) => s.scheme)),
  ];
  const schemeSummary = schemes
    .map((s) => (s.startsWith("SLH-DSA") ? `${s} (post-quantum)` : s))
    .join(", ");
  return [
    { id: "sender", term: "Gas payer", details: <AddressChip address={review.sender} variant="text" /> },
    { id: "network", term: "Network", details: `${review.network ?? "none named"} · chain ${review.chain}` },
    ...(schemes.length === 0 ? [] : [{ id: "scheme", term: "Signature", details: schemeSummary }]),
    {
      id: "fee",
      term: "Max fee",
      details: (
        <span title={`${review.gasLimit.toLocaleString()} gas at ${review.gasPrice}`}>{`${review.maxFee} KDA`}</span>
      ),
    },
  ];
}

interface Choice {
  readonly selected: () => boolean;
  readonly onSelectedChange: (selected: boolean) => void;
}

/** One command as the person approving it reads it, from what Rust read of its payload. */
function groupOf(review: Review, index: number, count: number, choice?: Choice): ApprovalGroup {
  const held = review.signers.filter((signer) => signer.held !== null);
  const unrestricted = held.filter((signer) => signer.unrestricted).map((signer) => signer.held ?? "");
  const refusal = refusalOf(review);
  return {
    id: `${review.hash}-${String(index)}`,
    title: count > 1 ? `Transaction ${String(index + 1)} of ${String(count)}` : "Permissions",
    subtitle: count > 1 ? `Chain ${review.chain}` : "What this signature allows",
    facts: factsOf(review),
    items: held.flatMap((signer) =>
      signer.caps.map((cap, at) => capabilityItem(cap, `${signer.public}-${String(at)}`, signer.held ?? undefined)),
    ),
    ...(unrestricted.length === 0
      ? {}
      : {
          warning: `${unrestricted.join(", ")} signs with no capability: the signature allows everything its key guards in this transaction.`,
        }),
    ...(refusal === undefined ? {} : { refusal }),
    ...(choice === undefined || refusal !== undefined
      ? {}
      : { selected: choice.selected(), onSelectedChange: choice.onSelectedChange }),
    contentLabel: "Code and data",
    content: (
      <Stack gap={2}>
        <Code>{review.code}</Code>
        <ValueInspector aria-label="Message data" name="data" openLevels={1} value={inspectedOf(review.data)} />
      </Stack>
    ),
  };
}

/** What a request moves, drawn large: the one transfer of its one command. */
function heroOf(reviews: readonly Review[]) {
  const review = reviews.length === 1 ? reviews[0] : undefined;
  const transfer = review === undefined ? undefined : transferOf(review);
  if (transfer === undefined) return undefined;
  return (
    <TransferSummary
      amount={plain(transfer.args[2])}
      unit={unitOf(transfer)}
      to={{ address: plain(transfer.args[1]) }}
    />
  );
}

/** The commands still to answer, and which of them are ticked, as signals the dialog reads. */
function choices(reviews: readonly Review[]) {
  const askable = reviews.filter((review) => review.verdict === "ask");
  const [ticked, setTicked] = createSignal<ReadonlySet<string>>(new Set(askable.map((review) => review.hash)));
  const choiceOf = (review: Review): Choice | undefined =>
    askable.length > 1 && review.verdict === "ask"
      ? {
          selected: () => ticked().has(review.hash),
          onSelectedChange: (on) => {
            const next = new Set(ticked());
            if (on) next.add(review.hash);
            else next.delete(review.hash);
            setTicked(next);
          },
        }
      : undefined;
  const groups = (): ApprovalGroup[] =>
    reviews.map((review, index) => groupOf(review, index, reviews.length, choiceOf(review)));
  const answer = (approved: boolean): boolean[] =>
    reviews.map((review) => {
      if (review.verdict === "silent") return true;
      if (typeof review.verdict === "object" || !approved) return false;
      return askable.length > 1 ? ticked().has(review.hash) : true;
    });
  return { askable, ticked, groups, answer };
}

/**
 * Asks whether the development wallet signs what it was asked. A batch can
 * leave commands out; a command Rust refused shows why and is never signed.
 */
export async function approveSigning(reviews: readonly Review[]): Promise<boolean[]> {
  const asked = choices(reviews);
  if (asked.askable.length === 0) return asked.answer(false);
  const approved = await requestApproval({
    title: asked.askable.length === 1 ? "Sign transaction" : `Sign ${String(asked.askable.length)} transactions`,
    requester: {
      name: "Development wallet",
      origin: "Signs with the keys it holds open",
      icon: <WalletIcon name="Development wallet" icon={<WalletBrandIcon id="dev" />} />,
    },
    hero: heroOf(reviews),
    get groups() {
      return asked.groups();
    },
    get approveDisabled() {
      return asked.askable.length > 1 && asked.ticked().size === 0;
    },
    approveLabel: "Sign",
    denyLabel: "Reject",
  });
  return asked.answer(approved);
}

/**
 * Asks for the passphrase of each sealed key a request needs, and opens it;
 * a wrong passphrase is said in the question, which stays. `false` once the
 * reader cancels.
 */
export async function requestUnlock(wallet: DevWallet, names: readonly string[]): Promise<boolean> {
  for (const name of names) {
    const answer = await confirm({
      title: `Unlock key "${name}"`,
      description: "This transaction needs a signature from a sealed key.",
      confirmLabel: "Unlock",
      field: { kind: "text", label: `Passphrase for ${name}`, secret: true },
      action: (passphrase: string) => wallet.unlock(name, passphrase),
    });
    if (answer === null) return false;
  }
  return true;
}

export interface ConnectionApprovalRequest {
  readonly origin: string;
  readonly appName?: string;
  readonly appIcon?: string;
  readonly walletName?: string;
  readonly networkId: string;
  readonly accounts: readonly Account[];
  /** An account's name or label to put first. */
  readonly preferredAccount?: string;
}

interface Asking {
  readonly origin: string;
  readonly appName?: string;
  readonly appIcon?: string;
  readonly walletName?: string;
}

function requesterOf(req: Asking) {
  const name = req.appName ?? req.origin;
  return {
    name,
    origin: req.origin,
    badge: req.walletName ?? "Development wallet",
    icon: <WalletIcon name={name} icon={req.appIcon} />,
  };
}

/**
 * Asks whether a page may connect to the development wallet, and which
 * accounts it sees. The accounts chosen, or `null` when refused.
 */
export async function requestConnection(req: ConnectionApprovalRequest): Promise<readonly Account[] | null> {
  const preferred = (account: Account): boolean =>
    req.preferredAccount !== undefined &&
    (account.label === req.preferredAccount || account.accountName === req.preferredAccount);
  const ordered = [...req.accounts].sort((a, b) => Number(preferred(b)) - Number(preferred(a)));
  const [shared, setShared] = createSignal<ReadonlySet<string>>(new Set(ordered.map((a) => a.accountName)));
  function share(name: string, on: boolean): void {
    const next = new Set(shared());
    if (on) next.add(name);
    else next.delete(name);
    setShared(next);
  }
  const approved = await requestApproval({
    title: `Connect to ${req.appName ?? req.origin}`,
    requester: requesterOf(req),
    summary: "It will see the accounts you share and can ask you to sign. Nothing moves without your approval.",
    facts: [{ id: "network", term: "Network", details: req.networkId }],
    get groups(): ApprovalGroup[] {
      return [
        {
          id: "accounts",
          title: "Accounts to share",
          subtitle: `${String(shared().size)} of ${String(ordered.length)}`,
          items: ordered.map((account) => ({
            id: account.accountName,
            label: account.label ?? shortAddress(account.accountName),
            detail: account.label === undefined ? undefined : shortAddress(account.accountName),
            media: <AccountAvatar seed={account.accountName} size="sm" />,
            selected: shared().has(account.accountName),
            onSelectedChange: (on: boolean) => share(account.accountName, on),
          })),
        },
      ];
    },
    get approveDisabled() {
      return shared().size === 0;
    },
    approveLabel: "Connect",
    denyLabel: "Cancel",
  });
  if (!approved) return null;
  const chosen = ordered.filter((account) => shared().has(account.accountName));
  return chosen.length > 0 ? chosen : null;
}

export interface ExternalSigningRequest {
  readonly origin: string;
  readonly appName?: string;
  readonly appIcon?: string;
  readonly walletName?: string;
  readonly reviews: readonly Review[];
  /** The gas payer's name for the first command: "alice". */
  readonly senderLabel?: string;
  /** The first command's sender's balance on its chain, `null` where it has no account there. */
  readonly senderBalance?: string | null;
  /** Funds the first command's sender from the faucet; resolves with its new balance. */
  readonly onFundSender?: () => Promise<string | null>;
}

export interface ExternalSigningResult {
  readonly approved: boolean;
  readonly autoApprove: boolean;
}

function unfunded(balance: string | null | undefined): boolean {
  if (balance === undefined) return false;
  return balance === null || !/[1-9]/.test(balance);
}

/**
 * Asks whether the development wallet signs what a page sent through the
 * Kadena wallet protocol: each command as Rust read it, the sender's gas
 * where it has none on that chain with a way to fund it, and whether to sign
 * the session's next local transactions without asking.
 */
export async function approveExternalSigning(req: ExternalSigningRequest): Promise<ExternalSigningResult> {
  const asked = choices(req.reviews);
  const [autoApprove, setAutoApprove] = createSignal(false);
  const [balance, setBalance] = createSignal(req.senderBalance);
  const [funding, setFunding] = createSignal(false);
  const [fundError, setFundError] = createSignal<string | undefined>(undefined);
  const first = req.reviews[0];
  const refused = req.reviews.some((review) => typeof review.verdict === "object");
  const sender = (): string => req.senderLabel ?? (first === undefined ? "" : shortAddress(first.sender));

  async function fund(): Promise<void> {
    if (req.onFundSender === undefined || funding()) return;
    setFunding(true);
    setFundError(undefined);
    try {
      setBalance(await req.onFundSender());
    } catch (error) {
      setFundError(error instanceof Error ? error.message : String(error));
    } finally {
      setFunding(false);
    }
  }

  function notice(): ApprovalNotice | undefined {
    if (first === undefined || !unfunded(balance())) return undefined;
    return {
      tone: "warning",
      title: `No gas on chain ${first.chain}`,
      body: fundError() ?? `${sender()} has no KDA on chain ${first.chain} for the gas fee, up to ${first.maxFee} KDA.`,
      ...(req.onFundSender === undefined
        ? {}
        : {
            actions: (
              <Button size="xs" variant="outline" isPending={funding()} onPress={() => void fund()}>
                <HandCoins aria-hidden="true" />
                {`Fund ${sender()}`}
              </Button>
            ),
          }),
    };
  }

  const approved = await requestApproval({
    title: req.reviews.length === 1 ? "Sign transaction" : `Sign ${String(req.reviews.length)} transactions`,
    requester: requesterOf(req),
    hero: heroOf(req.reviews),
    get notice() {
      return notice();
    },
    get groups() {
      return asked.groups();
    },
    get approveDisabled() {
      return refused || (asked.askable.length > 1 && asked.ticked().size === 0);
    },
    get options() {
      return refused ? undefined : (
        <Label>
          <Checkbox isSelected={autoApprove()} onChange={setAutoApprove} />
          Do not ask again for local transactions this session
        </Label>
      );
    },
    approveLabel: "Sign",
    denyLabel: "Reject",
  });
  return { approved: approved && !refused, autoApprove: approved && !refused && autoApprove() };
}

import {
  AccountAvatar,
  type ApprovalGroup,
  type ApprovalNotice,
  Button,
  Checkbox,
  Code,
  CopyButton,
  type DescriptionItem,
  DescriptionList,
  HashDisplay,
  Label,
  Stack,
  ValueInspector,
  confirm,
  requestApproval,
} from "@barqjs/arc";
import { createSignal } from "@barqjs/core";
import { HandCoins } from "@barqjs/lucide/icons/hand-coins";
import type { DevWallet, Review } from "@pact-toolbox/dev-wallet";
import type { Account } from "@pact-toolbox/wallet";

import { inspectedOf } from "./values.ts";

const short = (text: string): string => (text.length > 22 ? `${text.slice(0, 10)}…${text.slice(-6)}` : text);

function refusalOf(review: Review): string | undefined {
  return typeof review.verdict === "object" ? review.verdict.refused : undefined;
}

function factsOf(review: Review): DescriptionItem[] {
  return [
    { id: "network", term: "Network", details: `${review.network ?? "none named"}, chain ${review.chain}` },
    { id: "sender", term: "Sender, who pays gas", details: <HashDisplay value={review.sender} chars={10} copyable={false} /> },
    {
      id: "fee",
      term: "Most it can cost",
      details: `${review.maxFee} KDA (${review.gasLimit.toLocaleString()} gas at ${review.gasPrice})`,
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
    title: count > 1 ? `Transaction ${String(index + 1)} of ${String(count)}, chain ${review.chain}` : `Transaction on chain ${review.chain}`,
    subtitle: `Hash ${short(review.hash)}`,
    facts: factsOf(review),
    items: held.flatMap((signer) =>
      signer.caps.map((cap, at) => ({
        id: `${signer.public}-${String(at)}`,
        label: `(${[cap.name, ...cap.args].join(" ")})`,
        mono: true,
        detail: signer.held ?? undefined,
      })),
    ),
    ...(unrestricted.length === 0
      ? {}
      : {
          warning: `${unrestricted.join(", ")} signs with no capability: the signature authorises every check of its key in this transaction.`,
        }),
    ...(refusal === undefined ? {} : { refusal }),
    ...(choice === undefined || refusal !== undefined
      ? {}
      : { selected: choice.selected(), onSelectedChange: choice.onSelectedChange }),
    content: (
      <Stack gap={2}>
        <DescriptionList
          density="compact"
          items={[
            {
              id: "code",
              term: "Code",
              details: <Code>{review.code}</Code>,
              action: <CopyButton value={review.code} label="Copy the code" />,
            },
          ]}
        />
        <ValueInspector aria-label="Message data" name="data" openLevels={1} value={inspectedOf(review.data)} />
      </Stack>
    ),
  };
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
    title: asked.askable.length === 1 ? "Sign this transaction?" : `Sign ${String(asked.askable.length)} transactions?`,
    requester: { name: "Development wallet", badge: "Local keys" },
    summary: "It signs with the keys it holds open.",
    get groups() {
      return asked.groups();
    },
    get approveDisabled() {
      return asked.askable.length > 1 && asked.ticked().size === 0;
    },
    approveLabel: "Sign",
    denyLabel: "Decline",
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

function requesterOf(req: { origin: string; appName?: string; appIcon?: string; walletName?: string }) {
  return {
    name: req.appName ?? req.origin,
    origin: req.origin,
    badge: req.walletName ?? "Playground Dev Wallet",
    ...(req.appIcon === undefined ? {} : { icon: <img src={req.appIcon} alt="" width={20} height={20} /> }),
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
    title: "Connection request",
    requester: requesterOf(req),
    summary: "wants to see the accounts you share and ask for KIP-15 signatures, each verified in Rust.",
    facts: [{ id: "network", term: "Network", details: req.networkId }],
    get groups(): ApprovalGroup[] {
      return [
        {
          id: "accounts",
          title: "Accounts to share",
          subtitle: `${String(shared().size)} of ${String(ordered.length)}`,
          items: ordered.map((account) => ({
            id: account.accountName,
            label: account.label ?? short(account.accountName),
            detail: <HashDisplay value={account.accountName} chars={8} copyable={false} />,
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
    denyLabel: "Reject",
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
  const networks = [...new Set(req.reviews.map((review) => review.network ?? "development"))].join(", ");
  const sender = (): string => req.senderLabel ?? (first === undefined ? "" : short(first.sender));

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
    title: req.reviews.length === 1 ? "Confirm transaction" : `Confirm ${String(req.reviews.length)} transactions`,
    requester: requesterOf(req),
    summary: `asks for your signature on ${networks}.`,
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
          Sign this session's local transactions without asking
        </Label>
      );
    },
    approveLabel: "Approve and sign",
    denyLabel: "Reject",
  });
  return { approved: approved && !refused, autoApprove: approved && !refused && autoApprove() };
}

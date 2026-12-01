import {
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
import type { DevWallet, Review } from "@pact-toolbox/dev-wallet";

import { walletStyles } from "./styles.ts";
import { inspectedOf } from "./values.ts";

function facts(review: Review): DescriptionItem[] {
  return [
    { id: "network", term: "Network", details: review.network ?? "none named" },
    { id: "chain", term: "Chain", details: review.chain },
    { id: "sender", term: "Sender, who pays gas", details: <Code>{review.sender}</Code> },
    {
      id: "fee",
      term: "Most it can cost",
      details: `${review.maxFee} KDA (${review.gasLimit.toLocaleString()} gas at ${review.gasPrice})`,
    },
    { id: "code", term: "Code", details: <Code>{review.code}</Code> },
  ];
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
export function CommandReview(props: { review: Review }) {
  return (
    <Stack gap={1.5}>
      <DescriptionList aria-label="Command" density="compact" items={facts(props.review)} />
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

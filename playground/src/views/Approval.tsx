import {
  Code,
  type DescriptionItem,
  DescriptionList,
  InlineAlert,
  Stack,
  Text,
  ValueInspector,
  confirm,
} from "@barqjs/arc";
import { For, Show } from "@barqjs/core";

import { inspectedOf } from "../pact/values.ts";
import type { Review } from "../wallet/protocol.ts";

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

/** One command as the person approving it reads it. */
function Command(props: { review: Review }) {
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
                {(cap) => <Code>{`(${cap.name}${cap.args.map((a) => ` ${a}`).join("")})`}</Code>}
              </For>
            </Show>
          </Stack>
        )}
      </For>
    </Stack>
  );
}

/**
 * Asks the person whether the wallet signs what it was asked: one decision
 * for every command the wallet would sign. A command the wallet's gate
 * refused is shown with why, and is not signed whatever the answer.
 */
export async function approveSigning(reviews: readonly Review[]): Promise<boolean[]> {
  const asked = reviews.filter((r) => r.verdict !== "silent" && typeof r.verdict !== "object");
  const yes = await confirm({
    title:
      asked.length === 1 ? "Sign this transaction?" : `Sign ${String(asked.length)} transactions?`,
    description: "The development wallet signs with the keys it holds open.",
    confirmLabel: "Sign",
    cancelLabel: "Decline",
    details: () => (
      <Stack gap={3}>
        <For each={reviews} keyed={(review) => review.hash}>
          {(review) => {
            const verdict = review().verdict;
            return typeof verdict === "object" ? (
              <InlineAlert tone="danger" title="Not signed">
                {verdict.refused}
              </InlineAlert>
            ) : (
              <Command review={review()} />
            );
          }}
        </For>
      </Stack>
    ),
  });
  return reviews.map((r) => typeof r.verdict !== "object" && (r.verdict === "silent" || yes));
}

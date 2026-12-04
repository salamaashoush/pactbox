import { Code, type DescriptionItem, DescriptionList, InlineAlert, Stack, Text } from "@barqjs/arc";
import { For, Show } from "@barqjs/core";

import type { DevAccount } from "../pact/protocol.ts";
import type { Transaction } from "../pact/transactions.ts";
import { ResultFacts } from "./CallForm.tsx";

export interface TransactionDetailProps {
  transaction: Transaction;
  accounts: readonly DevAccount[];
}

/** A command's Pact detail in the run log: what was sent, who signed for what, the result. */
export function TransactionDetail(props: TransactionDetailProps) {
  const nameOf = (key: string): string =>
    props.accounts.find((a) => a.public === key)?.name ?? `${key.slice(0, 8)}…`;

  function facts(t: Transaction): DescriptionItem[] {
    const out: DescriptionItem[] = [{ id: "code", term: "Code", details: <Code>{t.code}</Code> }];
    if (t.sent !== null) out.push({ id: "sent", term: "Sent as", details: <Code>{t.sent}</Code> });
    if (t.data !== null && Object.keys(t.data).length > 0) {
      out.push({ id: "data", term: "Data", details: <Code>{JSON.stringify(t.data)}</Code> });
    }
    const signers = t.request?.signers ?? [];
    if (t.request !== null && t.kind === "send") {
      out.push({ id: "sender", term: "Sender", details: t.request.sender ?? "" });
    }
    if (signers.length > 0) {
      out.push({
        id: "signers",
        term: "Signers",
        details: (
          <Stack gap={0.5}>
            <For each={signers}>
              {(s) => (
                <Text as="span" size="xs">
                  {`${nameOf(s.public)}: `}
                  {s.caps.length === 0 ? (
                    "unrestricted"
                  ) : (
                    <Code>
                      {s.caps.map((c) => `(${c.name}${c.args.map((a) => ` ${a}`).join("")})`).join(" ")}
                    </Code>
                  )}
                </Text>
              )}
            </For>
          </Stack>
        ),
      });
    }
    if (t.blockHeight !== null) {
      out.push({ id: "block", term: "Block", details: t.blockHeight.toLocaleString() });
    }
    return out;
  }

  return (
    <Stack gap={1.5}>
      <Show when={props.transaction.error}>
        {(error) => <InlineAlert tone="danger">{error()}</InlineAlert>}
      </Show>
      <DescriptionList aria-label="Command" density="compact" items={facts(props.transaction)} />
      <ResultFacts transaction={props.transaction} requestKey={false} />
    </Stack>
  );
}

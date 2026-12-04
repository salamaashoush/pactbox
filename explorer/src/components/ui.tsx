import {
  Badge,
  Card,
  CardAction,
  CardContent,
  CardHeader,
  CardTitle,
  CopyButton,
  HashDisplay,
  Inline,
  InlineAlert,
  Link as ArcLink,
  Status,
} from "@barqjs/arc";
import { codeSurface, place } from "@barqjs/arc/style";
import { type Child, Show } from "@barqjs/core";
import { layer } from "@barqjs/css";

import { routeHref, type Route } from "../router.ts";

const ui = layer("explorer");
const s = {
  code: ui(codeSurface, place.padded, {
    margin: 0,
    whiteSpace: "pre-wrap",
    overflowWrap: "anywhere",
    maxBlockSize: "24rem",
    overflowY: "auto",
    backgroundColor: "var(--sunken)",
    borderRadius: "var(--radius-md)",
  }),
  codeError: ui({ color: "var(--danger-foreground)" }),
  codeWrap: ui({ position: "relative" }),
  codeCopy: ui({ position: "absolute", insetBlockStart: "0.25rem", insetInlineEnd: "0.25rem" }),
};

export function Link(props: { readonly to: Route; readonly title?: string; readonly children: Child }) {
  return (
    <ArcLink href={routeHref(props.to)} underline="hover" aria-label={props.title}>
      {props.children}
    </ArcLink>
  );
}

export function StatusBadge(props: { readonly status: "success" | "failure" | "pending" }) {
  return (
    <Status tone={props.status === "success" ? "success" : props.status === "failure" ? "danger" : "warning"}>
      {props.status === "success" ? "Success" : props.status === "failure" ? "Failed" : "Pending"}
    </Status>
  );
}

export function ChainBadge(props: { readonly chainId: number | string; readonly clickable?: boolean }) {
  return (
    <Show
      when={props.clickable !== false}
      fallback={<Badge variant="outline">{`Chain ${String(props.chainId)}`}</Badge>}
    >
      <ArcLink
        href={routeHref({ kind: "blocks", chain: String(props.chainId), height: null })}
        underline="none"
        aria-label={`Blocks on chain ${String(props.chainId)}`}
      >
        <Badge variant="outline">{`Chain ${String(props.chainId)}`}</Badge>
      </ArcLink>
    </Show>
  );
}

export function TxLink(props: { readonly requestKey: string; readonly full?: boolean }) {
  return (
    <HashDisplay
      value={props.requestKey}
      href={routeHref({ kind: "tx", requestKey: props.requestKey })}
      mode={props.full ? "none" : "middle"}
      copyLabel="Copy request key"
    />
  );
}

export function BlockLink(props: { readonly hash: string; readonly height?: number | null; readonly full?: boolean }) {
  return (
    <Show
      when={props.height !== undefined && props.height !== null}
      fallback={
        <HashDisplay
          value={props.hash}
          href={routeHref({ kind: "block", hash: props.hash })}
          mode={props.full ? "none" : "middle"}
          copyLabel="Copy block hash"
        />
      }
    >
      <Inline gap={1} align="center" wrap={false}>
        <Link to={{ kind: "block", hash: props.hash }} title={props.hash}>
          {`#${String(props.height)}`}
        </Link>
        <CopyButton value={props.hash} label="Copy block hash" />
      </Inline>
    </Show>
  );
}

export function AccountLink(props: { readonly account: string; readonly full?: boolean }) {
  return (
    <Show when={props.account !== ""} fallback="—">
      <HashDisplay
        value={props.account}
        href={routeHref({ kind: "account", accountName: props.account })}
        mode={props.full ? "none" : "middle"}
        copyLabel="Copy account"
      />
    </Show>
  );
}

export function CodeBlock(props: { readonly text: string; readonly error?: boolean; readonly copyable?: boolean }) {
  return (
    <div class={s.codeWrap}>
      <pre class={props.error ? `${s.code} ${s.codeError}` : s.code}>{props.text}</pre>
      <Show when={props.copyable !== false}>
        <span class={s.codeCopy}>
          <CopyButton value={props.text} label="Copy" />
        </span>
      </Show>
    </div>
  );
}

export function ErrorBanner(props: { readonly title: string; readonly detail: Child; readonly warn?: boolean }) {
  return (
    <InlineAlert tone={props.warn ? "warning" : "danger"} title={props.title}>
      {props.detail}
    </InlineAlert>
  );
}

/** A titled card, the one frame every explorer table and fact list sits in. */
export function Section(props: {
  readonly title: Child;
  readonly action?: Child;
  readonly children: Child;
}) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>{props.title}</CardTitle>
        <Show when={props.action !== undefined}>
          <CardAction>{props.action}</CardAction>
        </Show>
      </CardHeader>
      <CardContent>{props.children}</CardContent>
    </Card>
  );
}


import { Show, createSignal } from "@barqjs/core";
import { AlertCircle } from "@barqjs/lucide/icons/alert-circle";
import { Check } from "@barqjs/lucide/icons/check";
import { Copy } from "@barqjs/lucide/icons/copy";

import { shortHash } from "../api.ts";
import { navigate, routeHref, type Route } from "../router.ts";

export function Link(props: {
  readonly to: Route;
  readonly class?: string;
  readonly title?: string;
  readonly children: unknown;
}) {
  return (
    <a
      href={routeHref(props.to)}
      class={props.class ?? "exp-link"}
      title={props.title}
      onClick={(e: MouseEvent) => {
        if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
        e.preventDefault();
        navigate(props.to);
      }}
    >
      {props.children as never}
    </a>
  );
}

export function CopyButton(props: { readonly value: string; readonly label?: string }) {
  const [copied, setCopied] = createSignal(false);
  let timer: ReturnType<typeof setTimeout> | undefined;

  const onCopy = (e: MouseEvent) => {
    e.stopPropagation();
    void navigator.clipboard?.writeText(props.value).then(() => {
      setCopied(true);
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => setCopied(false), 1500);
    });
  };

  return (
    <button
      type="button"
      class={`exp-copy-btn${copied() ? " copied" : ""}`}
      title={props.label ?? "Copy to clipboard"}
      aria-label={props.label ?? "Copy to clipboard"}
      onClick={onCopy}
    >
      <Show when={copied()} fallback={<Copy size={13} />}>
        <Check size={13} />
      </Show>
    </button>
  );
}

export function StatusBadge(props: { readonly status: "success" | "failure" | "pending" }) {
  const label = () =>
    props.status === "success" ? "Success" : props.status === "failure" ? "Failed" : "Pending";
  return <span class={`exp-badge ${props.status}`}>{label()}</span>;
}

export function ChainBadge(props: { readonly chainId: number | string; readonly clickable?: boolean }) {
  return (
    <Show
      when={props.clickable !== false}
      fallback={<span class="exp-chain-pill">Ch {props.chainId}</span>}
    >
      <Link
        to={{ kind: "blocks", chain: String(props.chainId), height: null }}
        class="exp-chain-pill"
        title={`View blocks on chain ${props.chainId}`}
      >
        Ch {props.chainId}
      </Link>
    </Show>
  );
}

export function TxLink(props: { readonly requestKey: string; readonly full?: boolean }) {
  return (
    <span class="exp-inline">
      <Link
        to={{ kind: "tx", requestKey: props.requestKey }}
        class="exp-link exp-mono"
        title={props.requestKey}
      >
        {props.full ? props.requestKey : shortHash(props.requestKey, 10, 8)}
      </Link>
      <CopyButton value={props.requestKey} label="Copy request key" />
    </span>
  );
}

export function BlockLink(props: { readonly hash: string; readonly height?: number | null; readonly full?: boolean }) {
  return (
    <span class="exp-inline">
      <Link
        to={{ kind: "block", hash: props.hash }}
        class="exp-link exp-mono"
        title={props.hash}
      >
        {props.height !== undefined && props.height !== null
          ? `#${props.height}`
          : props.full
            ? props.hash
            : shortHash(props.hash, 10, 8)}
      </Link>
      <CopyButton value={props.hash} label="Copy block hash" />
    </span>
  );
}

export function AccountLink(props: { readonly account: string; readonly full?: boolean }) {
  return (
    <Show when={Boolean(props.account)} fallback={<span style="color: var(--exp-text-dim)">—</span>}>
      <span class="exp-inline">
        <Link
          to={{ kind: "account", accountName: props.account }}
          class="exp-link exp-mono"
          title={props.account}
        >
          {props.full ? props.account : shortHash(props.account, 12, 8)}
        </Link>
        <CopyButton value={props.account} label="Copy account" />
      </span>
    </Show>
  );
}

export function CodeBlock(props: { readonly text: string; readonly error?: boolean; readonly copyable?: boolean }) {
  return (
    <div style="position: relative">
      <Show when={props.copyable !== false}>
        <div style="position: absolute; top: 8px; right: 8px; z-index: 2">
          <CopyButton value={props.text} label="Copy" />
        </div>
      </Show>
      <pre class={props.error ? "exp-code error" : "exp-code"}>{props.text}</pre>
    </div>
  );
}

export function ErrorBanner(props: { readonly title: string; readonly detail: string; readonly warn?: boolean }) {
  return (
    <div class={props.warn ? "exp-banner warn" : "exp-banner error"}>
      <AlertCircle size={18} style={{ flexShrink: 0, marginTop: "1px" }} />
      <div>
        <div style="font-weight: 600">{props.title}</div>
        <div style="font-size: 13px; color: var(--exp-text-muted); margin-top: 2px">{props.detail}</div>
      </div>
    </div>
  );
}

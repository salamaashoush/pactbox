import { type Child, For, Show, createSignal } from "@barqjs/core";

import type { GuardInfo, ToastItem } from "../api/types.ts";
import { formatTimestamp, relativeTime, shortHash } from "../lib/format.ts";
import { tokenizeJson, tokenizePact, type HighlightToken } from "../lib/pact-highlight.ts";
import { routeHref, type Route } from "../router.ts";
import { dismissToast, nowMs } from "../state/store.ts";
import { IconCheck, IconCopy, IconShield, IconX } from "./Icons.tsx";

export function Link(props: {
  readonly to: Route;
  readonly class?: string;
  readonly title?: string;
  readonly children: Child;
}) {
  return (
    <a href={routeHref(props.to)} class={props.class} title={props.title}>
      {props.children}
    </a>
  );
}

export function RelativeTime(props: { readonly iso: string }) {
  return (
    <span class="subtle num" title={formatTimestamp(props.iso)}>
      {relativeTime(props.iso, nowMs())}
    </span>
  );
}

export function CopyButton(props: { readonly value: string; readonly label?: string }) {
  const [copied, setCopied] = createSignal(false);
  const onCopy = (e: Event) => {
    e.preventDefault();
    e.stopPropagation();
    void navigator.clipboard?.writeText(props.value).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1400);
    });
  };
  return (
    <button
      type="button"
      class={copied() ? "copy-btn copied" : "copy-btn"}
      aria-label={props.label ?? "Copy to clipboard"}
      title={copied() ? "Copied" : (props.label ?? "Copy")}
      onClick={onCopy}
    >
      <Show when={copied()} fallback={<IconCopy size={13} />}>
        <IconCheck size={13} />
      </Show>
    </button>
  );
}

export function ChainBadge(props: { readonly chainId: number | string; readonly clickable?: boolean }) {
  const label = () => `C${String(props.chainId)}`;
  return (
    <Show
      when={props.clickable !== false}
      fallback={<span class="chain-badge num">{label()}</span>}
    >
      <a
        href={routeHref({ kind: "blocks", chain: String(props.chainId), height: null })}
        class="chain-badge num"
        title={`Filter chain ${String(props.chainId)}`}
      >
        {label()}
      </a>
    </Show>
  );
}

export function StatusBadge(props: { readonly status: "success" | "failure" | "pending" }) {
  const cls = () =>
    props.status === "success"
      ? "badge badge-emerald"
      : props.status === "failure"
        ? "badge badge-rose"
        : "badge badge-amber";
  const label = () =>
    props.status === "success" ? "Success" : props.status === "failure" ? "Failed" : "Pending";
  return <span class={cls()}>{label()}</span>;
}

export function BlockLink(props: {
  readonly hash: string;
  readonly height?: number | null;
  readonly full?: boolean;
}) {
  return (
    <span class="hash-inline">
      <a
        href={routeHref({ kind: "block", hash: props.hash })}
        class="hash-link num"
        title={props.hash}
      >
        {props.height !== undefined && props.height !== null
          ? `#${String(props.height)}`
          : props.full
            ? props.hash
            : shortHash(props.hash, 8, 6)}
      </a>
      <CopyButton value={props.hash} label="Copy block hash" />
    </span>
  );
}

export function TxLink(props: { readonly requestKey: string; readonly full?: boolean }) {
  return (
    <span class="hash-inline">
      <a
        href={routeHref({ kind: "tx", requestKey: props.requestKey })}
        class="hash-link"
        title={props.requestKey}
      >
        {props.full ? props.requestKey : shortHash(props.requestKey, 9, 7)}
      </a>
      <CopyButton value={props.requestKey} label="Copy request key" />
    </span>
  );
}

export function AccountLink(props: { readonly account: string; readonly full?: boolean }) {
  return (
    <Show when={props.account !== ""} fallback={<span class="subtle">—</span>}>
      <span class="hash-inline">
        <a
          href={routeHref({ kind: "account", accountName: props.account })}
          class="hash-link"
          title={props.account}
        >
          {props.full ? props.account : shortHash(props.account, 10, 6)}
        </a>
        <CopyButton value={props.account} label="Copy account" />
      </span>
    </Show>
  );
}

export function ModuleLink(props: { readonly chain: string | number; readonly name: string }) {
  return (
    <a
      href={routeHref({ kind: "module", chain: String(props.chain), name: props.name })}
      class="hash-link"
    >
      {props.name}
    </a>
  );
}

export function KpiCard(props: {
  readonly label: string;
  readonly value: Child;
  readonly sub: Child;
  readonly badge?: Child;
}) {
  return (
    <div class="kpi-card">
      <div class="kpi-label">
        <span>{props.label}</span>
        {props.badge}
      </div>
      <div class="kpi-value num">{props.value}</div>
      <div class="kpi-sub">{props.sub}</div>
    </div>
  );
}

export function Card(props: {
  readonly title: Child;
  readonly action?: Child;
  readonly flush?: boolean;
  readonly children: Child;
}) {
  return (
    <section class="card">
      <div class="card-header">
        <h2 class="card-title">{props.title}</h2>
        <Show when={props.action !== undefined}>{props.action}</Show>
      </div>
      <div class={props.flush ? "card-body flush" : "card-body"}>{props.children}</div>
    </section>
  );
}

export function EmptyState(props: { readonly message: string; readonly hint?: string }) {
  return (
    <div class="empty-state">
      <div>{props.message}</div>
      <Show when={props.hint !== undefined}>
        <div class="subtle" style="margin-top:0.35rem">{props.hint}</div>
      </Show>
    </div>
  );
}

export function SkeletonRows(props: { readonly count?: number }) {
  const rows = () => Array.from({ length: props.count ?? 5 }, (_, i) => i);
  return (
    <div class="stack" style="padding:0.9rem 1rem">
      <For each={rows()}>{() => <div class="skeleton" />}</For>
    </div>
  );
}

export function Banner(props: {
  readonly tone: "warn" | "danger" | "info" | "success";
  readonly title: string;
  readonly detail: Child;
  readonly onDismiss?: () => void;
}) {
  return (
    <div class={`exp-banner ${props.tone}`} role={props.tone === "danger" ? "alert" : "status"}>
      <div class="exp-banner-body">
        <strong>{props.title}</strong>
        <span class="muted">{props.detail}</span>
      </div>
      <Show when={props.onDismiss !== undefined}>
        <button
          type="button"
          class="copy-btn"
          aria-label="Dismiss notice"
          onClick={() => props.onDismiss?.()}
        >
          <IconX size={14} />
        </button>
      </Show>
    </div>
  );
}

function TokenSpans(props: { readonly tokens: readonly HighlightToken[] }) {
  return (
    <For each={props.tokens}>
      {(tok) => (
        <Show when={tok.kind !== "plain"} fallback={<>{tok.text}</>}>
          <span class={`tok-${tok.kind}`}>{tok.text}</span>
        </Show>
      )}
    </For>
  );
}

export function CodeTerminal(props: {
  readonly title: string;
  readonly code: string;
  readonly lang?: "pact" | "json" | "plain";
  readonly lineNumbers?: boolean;
  readonly highlightLine?: number | null;
}) {
  const lines = () => props.code.split(/\r?\n/);

  return (
    <div class="terminal">
      <div class="terminal-head">
        <span class="terminal-title">
          <span class="terminal-dots" aria-hidden="true">
            <span />
            <span />
            <span />
          </span>
          <span>{props.title}</span>
        </span>
        <CopyButton value={props.code} label="Copy source" />
      </div>
      <Show
        when={props.lineNumbers}
        fallback={
          <pre class="terminal-code wrap">
            <Show
              when={props.lang === "json"}
              fallback={
                <Show when={props.lang === "plain"} fallback={<TokenSpans tokens={tokenizePact(props.code)} />}>
                  {props.code}
                </Show>
              }
            >
              <TokenSpans tokens={tokenizeJson(props.code)} />
            </Show>
          </pre>
        }
      >
        <div class="terminal-code" role="region" aria-label={props.title}>
          <For each={lines()}>
            {(line, idx) => {
              const ln = () => idx() + 1;
              return (
                <div
                  id={`L${ln()}`}
                  class={props.highlightLine === ln() ? "code-line highlight" : "code-line"}
                >
                  <span class="code-ln num">{ln()}</span>
                  <span class="code-src">
                    <TokenSpans tokens={tokenizePact(line)} />
                  </span>
                </div>
              );
            }}
          </For>
        </div>
      </Show>
    </div>
  );
}

export function GuardView(props: { readonly guard: GuardInfo }) {
  return (
    <div class="guard-box">
      <Show when={props.guard.kind === "keyset"}>
        <div class="row-inline">
          <span class="badge badge-emerald">
            <IconShield size={12} />
            {props.guard.predicate || "keys-all"}
          </span>
          <span class="subtle">{`${props.guard.keys?.length ?? 0} key(s)`}</span>
        </div>
        <div class="stack" style="gap:0.28rem">
          <For each={props.guard.keys ?? []}>
            {(key) => (
              <span class="hash-inline">
                <code style="font-size:0.74rem;word-break:break-all">{key}</code>
                <CopyButton value={key} label="Copy public key" />
              </span>
            )}
          </For>
        </div>
      </Show>

      <Show when={props.guard.kind === "user"}>
        <div class="row-inline">
          <span class="badge badge-cyan">User Guard</span>
          <code style="font-size:0.78rem">{props.guard.fun}</code>
        </div>
        <Show when={(props.guard.args?.length ?? 0) > 0}>
          <code class="subtle" style="font-size:0.74rem;word-break:break-all">
            {props.guard.args?.join(", ")}
          </code>
        </Show>
      </Show>

      <Show when={props.guard.kind === "module"}>
        <div class="row-inline">
          <span class="badge badge-amber">Module Guard</span>
          <code style="font-size:0.78rem">
            {`${props.guard.moduleName ?? ""}${props.guard.guardName ? ` · ${props.guard.guardName}` : ""}`}
          </code>
        </div>
      </Show>

      <Show when={props.guard.kind === "raw"}>
        <code style="font-size:0.75rem;word-break:break-all">{props.guard.raw}</code>
      </Show>
    </div>
  );
}

export function ToastStack(props: { readonly items: readonly ToastItem[] }) {
  return (
    <Show when={props.items.length > 0}>
      <div class="toast-stack" aria-live="polite">
        <For each={props.items}>
          {(item) => (
            <div class={`toast ${item.tone}`}>
              <span>{item.message}</span>
              <button
                type="button"
                class="copy-btn"
                aria-label="Close notification"
                onClick={() => dismissToast(item.id)}
              >
                <IconX size={13} />
              </button>
            </div>
          )}
        </For>
      </div>
    </Show>
  );
}

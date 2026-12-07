import type { CSSProperties, ReactNode } from "react";
import { ConnectButton, type SendTransactionOutcome, usePact } from "@pact-toolbox/react";

export interface TxStatus {
  readonly tone: "info" | "ok" | "err";
  readonly text: string;
  readonly detail?: string;
}

export function formatTxOutcome(label: string, outcome: SendTransactionOutcome): TxStatus {
  return {
    tone: "ok",
    text: label,
    detail: `${outcome.gas} gas · ${outcome.requestKey.slice(0, 12)}…`,
  };
}

export function formatTxError(error: unknown): TxStatus {
  return {
    tone: "err",
    text: error instanceof Error ? error.message : String(error),
  };
}

export const ui = {
  page: {
    fontFamily: "system-ui, -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif",
    maxWidth: 880,
    margin: "0 auto",
    padding: "24px 16px 48px",
    color: "var(--dapp-fg, #f4f4f5)",
    background: "var(--dapp-bg, #09090b)",
    minHeight: "100vh",
    boxSizing: "border-box",
  },
  header: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 12,
    flexWrap: "wrap",
    marginBottom: 20,
    paddingBottom: 16,
    borderBottom: "1px solid var(--dapp-border, #27272a)",
  },
  brand: { display: "flex", alignItems: "center", gap: 12 },
  logo: {
    width: 36,
    height: 36,
    borderRadius: 10,
    background: "linear-gradient(135deg, var(--dapp-accent, #2563eb), #7c3aed)",
    color: "var(--dapp-accent-fg, #ffffff)",
    fontWeight: 800,
    fontSize: 15,
    letterSpacing: "-0.02em",
    display: "inline-flex",
    alignItems: "center",
    justifyContent: "center",
    flexShrink: 0,
  },
  titleRow: { display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" },
  title: { fontSize: 17, fontWeight: 700, letterSpacing: "-0.01em" },
  subtitle: { fontSize: 12, color: "var(--dapp-muted, #a1a1aa)", marginTop: 2 },
  headerRight: { display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" },
  netPill: {
    display: "inline-flex",
    alignItems: "center",
    gap: 6,
    padding: "5px 10px",
    borderRadius: 999,
    border: "1px solid var(--dapp-border, #27272a)",
    background: "var(--dapp-surface, #121215)",
    fontSize: 12,
    color: "var(--dapp-muted, #a1a1aa)",
  },
  dot: { width: 7, height: 7, borderRadius: 99, background: "#22c55e", display: "inline-block" },
  chainSelect: {
    background: "transparent",
    color: "var(--dapp-fg, #f4f4f5)",
    border: "none",
    fontSize: 12,
    fontWeight: 600,
    cursor: "pointer",
    outline: "none",
  },
  stack: { display: "flex", flexDirection: "column", gap: 16 },
  grid2: {
    display: "grid",
    gridTemplateColumns: "repeat(auto-fit, minmax(280px, 1fr))",
    gap: 14,
  },
  statGrid: {
    display: "grid",
    gridTemplateColumns: "repeat(auto-fit, minmax(150px, 1fr))",
    gap: 10,
  },
  stat: {
    background: "var(--dapp-surface, #121215)",
    border: "1px solid var(--dapp-border, #27272a)",
    borderRadius: 12,
    padding: "12px 14px",
    display: "flex",
    flexDirection: "column",
    gap: 4,
  },
  statLabel: { fontSize: 11, textTransform: "uppercase", letterSpacing: "0.05em", color: "var(--dapp-muted, #a1a1aa)" },
  statValue: { fontSize: 18, fontWeight: 700, fontVariantNumeric: "tabular-nums" },
  statSub: { fontSize: 11, color: "var(--dapp-muted, #a1a1aa)" },
  card: {
    background: "var(--dapp-surface, #121215)",
    border: "1px solid var(--dapp-border, #27272a)",
    borderRadius: 14,
    padding: 16,
    display: "flex",
    flexDirection: "column",
    gap: 12,
  },
  cardHead: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 8,
    flexWrap: "wrap",
  },
  cardTitle: { fontSize: 14, fontWeight: 700, margin: 0 },
  row: { display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" },
  between: { display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flexWrap: "wrap" },
  fieldGroup: { display: "flex", flexDirection: "column", gap: 5, flex: 1, minWidth: 140 },
  label: { fontSize: 12, fontWeight: 500, color: "var(--dapp-muted, #a1a1aa)" },
  input: {
    background: "var(--dapp-bg, #09090b)",
    color: "var(--dapp-fg, #f4f4f5)",
    border: "1px solid var(--dapp-border, #27272a)",
    borderRadius: 8,
    padding: "8px 11px",
    fontSize: 13,
    minWidth: 0,
    width: "100%",
    boxSizing: "border-box",
  },
  inputError: {
    border: "1px solid #ef4444",
  },
  textarea: {
    background: "var(--dapp-bg, #09090b)",
    color: "var(--dapp-fg, #f4f4f5)",
    border: "1px solid var(--dapp-border, #27272a)",
    borderRadius: 8,
    padding: "8px 11px",
    fontSize: 13,
    minWidth: 0,
    width: "100%",
    boxSizing: "border-box",
    fontFamily: "inherit",
    resize: "vertical",
  },
  primaryBtn: {
    background: "var(--dapp-accent, #2563eb)",
    color: "var(--dapp-accent-fg, #ffffff)",
    border: "none",
    borderRadius: 8,
    padding: "8px 14px",
    fontSize: 13,
    fontWeight: 600,
    cursor: "pointer",
    whiteSpace: "nowrap",
  },
  ghostBtn: {
    background: "transparent",
    color: "var(--dapp-fg, #f4f4f5)",
    border: "1px solid var(--dapp-border, #27272a)",
    borderRadius: 8,
    padding: "6px 11px",
    fontSize: 12,
    fontWeight: 500,
    cursor: "pointer",
    whiteSpace: "nowrap",
  },
  dangerBtn: {
    background: "rgba(239, 68, 68, 0.1)",
    color: "#f87171",
    border: "1px solid rgba(239, 68, 68, 0.3)",
    borderRadius: 8,
    padding: "6px 11px",
    fontSize: 12,
    fontWeight: 500,
    cursor: "pointer",
    whiteSpace: "nowrap",
  },
  successBtn: {
    background: "rgba(34, 197, 94, 0.14)",
    color: "#4ade80",
    border: "1px solid rgba(34, 197, 94, 0.35)",
    borderRadius: 8,
    padding: "6px 11px",
    fontSize: 12,
    fontWeight: 600,
    cursor: "pointer",
    whiteSpace: "nowrap",
  },
  tabs: {
    display: "inline-flex",
    gap: 4,
    padding: 3,
    borderRadius: 10,
    background: "var(--dapp-bg, #09090b)",
    border: "1px solid var(--dapp-border, #27272a)",
  },
  tab: {
    background: "transparent",
    color: "var(--dapp-muted, #a1a1aa)",
    border: "none",
    borderRadius: 7,
    padding: "6px 12px",
    fontSize: 12,
    fontWeight: 600,
    cursor: "pointer",
  },
  tabActive: {
    background: "var(--dapp-surface, #18181b)",
    color: "var(--dapp-fg, #f4f4f5)",
    boxShadow: "0 1px 2px rgba(0,0,0,0.25)",
  },
  badge: {
    display: "inline-flex",
    alignItems: "center",
    gap: 4,
    fontSize: 11,
    fontWeight: 600,
    padding: "2px 8px",
    borderRadius: 999,
    border: "1px solid var(--dapp-border, #27272a)",
    background: "var(--dapp-bg, #09090b)",
    color: "var(--dapp-muted, #a1a1aa)",
  },
  badgeOk: { background: "rgba(34, 197, 94, 0.14)", color: "#4ade80", borderColor: "rgba(34, 197, 94, 0.35)" },
  badgeWarn: { background: "rgba(245, 158, 11, 0.14)", color: "#fbbf24", borderColor: "rgba(245, 158, 11, 0.35)" },
  badgeErr: { background: "rgba(239, 68, 68, 0.14)", color: "#f87171", borderColor: "rgba(239, 68, 68, 0.35)" },
  badgeAccent: { background: "rgba(37, 99, 235, 0.16)", color: "#60a5fa", borderColor: "rgba(37, 99, 235, 0.35)" },
  muted: { margin: 0, fontSize: 13, color: "var(--dapp-muted, #a1a1aa)" },
  mono: { fontFamily: "ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace", fontSize: 12 },
  item: {
    padding: "12px 14px",
    borderRadius: 10,
    background: "var(--dapp-bg, #09090b)",
    border: "1px solid var(--dapp-border, #27272a)",
    display: "flex",
    flexDirection: "column",
    gap: 8,
  },
  progressTrack: {
    width: "100%",
    height: 7,
    borderRadius: 999,
    background: "var(--dapp-border, #27272a)",
    overflow: "hidden",
  },
  progressFill: {
    height: "100%",
    borderRadius: 999,
    background: "linear-gradient(90deg, var(--dapp-accent, #2563eb), #22c55e)",
    transition: "width 200ms ease",
  },
  status: {
    fontSize: 12,
    padding: "10px 12px",
    borderRadius: 10,
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 10,
    flexWrap: "wrap",
  },
  statusInfo: { background: "rgba(37, 99, 235, 0.14)", color: "#60a5fa", border: "1px solid rgba(37, 99, 235, 0.35)" },
  statusOk: { background: "rgba(34, 197, 94, 0.14)", color: "#4ade80", border: "1px solid rgba(34, 197, 94, 0.35)" },
  statusErr: { background: "rgba(239, 68, 68, 0.14)", color: "#f87171", border: "1px solid rgba(239, 68, 68, 0.35)" },
  empty: {
    padding: "24px 16px",
    textAlign: "center",
    borderRadius: 10,
    border: "1px dashed var(--dapp-border, #27272a)",
    color: "var(--dapp-muted, #a1a1aa)",
    fontSize: 13,
  },
} satisfies Record<string, CSSProperties>;

export interface DappShellProps {
  readonly badge: string;
  readonly icon: string;
  readonly subtitle: string;
  readonly connectOpen?: boolean;
  readonly onConnectOpenChange?: (open: boolean) => void;
  readonly status?: TxStatus | null;
  readonly onDismissStatus?: () => void;
  readonly children: ReactNode;
}

export function DappShell({
  badge,
  icon,
  subtitle,
  connectOpen,
  onConnectOpenChange,
  status,
  onDismissStatus,
  children,
}: DappShellProps) {
  const { network, chainId, chains, setChainId } = usePact();

  return (
    <div style={ui.page}>
      <header style={ui.header}>
        <div style={ui.brand}>
          <span style={ui.logo}>{icon}</span>
          <div>
            <div style={ui.titleRow}>
              <span style={ui.title}>{{name}}</span>
              <span style={{ ...ui.badge, ...ui.badgeAccent }}>{badge}</span>
            </div>
            <div style={ui.subtitle}>{subtitle}</div>
          </div>
        </div>
        <div style={ui.headerRight}>
          <div style={ui.netPill}>
            <span style={ui.dot} />
            <span>{network.id}</span>
            <span>·</span>
            {chains.length > 1 ? (
              <label style={{ display: "inline-flex", alignItems: "center", gap: 4 }}>
                <span>Chain</span>
                <select
                  aria-label="Chain ID"
                  value={chainId}
                  onChange={(e) => setChainId(e.target.value)}
                  style={ui.chainSelect}
                >
                  {chains.map((c) => (
                    <option key={c} value={c}>
                      {c}
                    </option>
                  ))}
                </select>
              </label>
            ) : (
              <span>Chain {chainId}</span>
            )}
          </div>
          <ConnectButton
            showBalance
            connectOpen={connectOpen}
            onConnectOpenChange={onConnectOpenChange}
          />
        </div>
      </header>

      <main style={ui.stack}>
        {status !== null && status !== undefined && (
          <div
            role="status"
            style={{
              ...ui.status,
              ...(status.tone === "ok"
                ? ui.statusOk
                : status.tone === "err"
                  ? ui.statusErr
                  : ui.statusInfo),
            }}
          >
            <div>
              <strong>{status.text}</strong>
              {status.detail !== undefined && <span style={{ marginLeft: 8, opacity: 0.85 }}>{status.detail}</span>}
            </div>
            {onDismissStatus !== undefined && (
              <button
                type="button"
                onClick={onDismissStatus}
                style={{
                  background: "transparent",
                  border: "none",
                  color: "inherit",
                  cursor: "pointer",
                  fontSize: 12,
                  opacity: 0.8,
                }}
              >
                Dismiss
              </button>
            )}
          </div>
        )}
        {children}
      </main>
    </div>
  );
}

export function StatCard({
  label,
  value,
  sub,
}: {
  readonly label: string;
  readonly value: ReactNode;
  readonly sub?: ReactNode;
}) {
  return (
    <div style={ui.stat}>
      <span style={ui.statLabel}>{label}</span>
      <span style={ui.statValue}>{value}</span>
      {sub !== undefined && <span style={ui.statSub}>{sub}</span>}
    </div>
  );
}

export function Tabs<T extends string>({
  items,
  active,
  onChange,
}: {
  readonly items: readonly { readonly id: T; readonly label: string }[];
  readonly active: T;
  readonly onChange: (id: T) => void;
}) {
  return (
    <div style={ui.tabs} role="tablist">
      {items.map((item) => (
        <button
          key={item.id}
          type="button"
          role="tab"
          aria-selected={active === item.id}
          onClick={() => onChange(item.id)}
          style={{ ...ui.tab, ...(active === item.id ? ui.tabActive : {}) }}
        >
          {item.label}
        </button>
      ))}
    </div>
  );
}

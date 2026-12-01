import { useState } from "react";
import { DevWallet, type DevAccount } from "@pact-toolbox/dev-wallet";
import {
  ConnectButton,
  PactProvider,
  useAccount,
  useLocalRead,
  useSendTransaction,
} from "@pact-toolbox/react";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";
import { injectDevWalletProvider } from "@pact-toolbox/wallet-dev";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { capability } from "@pact-toolbox/wasm";
import { chains, network, onDeployed } from "virtual:pact-toolbox/network";

import { {{camel_name}} } from "./pact/index.js";

const CHAIN_ID = String(chains[0] ?? 0);
const PRESET_KEYS = ["greeting", "status", "announcement"] as const;

interface DevGlobal {
  readonly accounts?: readonly DevAccount[];
}

// Under `pact dev`, announce the local DevWallet via `kadena:announceProvider`
// and `window.kadena` so `<PactProvider>` discovers it automatically.
const devGlobal = (globalThis as { __PACT_TOOLBOX_DEV__?: DevGlobal }).__PACT_TOOLBOX_DEV__;
if (network.local && devGlobal?.accounts && devGlobal.accounts.length > 0) {
  const localWallet = new DevWallet({ local: network.id, settingsStorage: null });
  void localWallet.holdDevAccounts(devGlobal.accounts);
  injectDevWalletProvider(localWallet, { urls: [network.url] });
}

const wallets = [eckoWallet(), chainweaverWallet()];

interface ActivityEntry {
  readonly id: string;
  readonly key: string;
  readonly text: string;
  readonly gas: number;
  readonly requestKey: string;
  readonly time: string;
}

export function App() {
  return (
    <PactProvider
      network={network}
      wallets={wallets}
      chainId={CHAIN_ID}
      registryOptions={{ storageKey: "pact-app:{{name}}:wallet" }}
      branding={{ appName: "{{name}}" }}
      onDeployed={onDeployed}
    >
      <MessageBoard />
    </PactProvider>
  );
}

function MessageBoard() {
  const [keyId, setKeyId] = useState<string>("greeting");
  const [draft, setDraft] = useState<string>("Hello from Pact 5!");
  const [connectOpen, setConnectOpen] = useState<boolean>(false);
  const [status, setStatus] = useState<{ tone: "info" | "ok" | "err"; text: string } | null>(null);
  const [activity, setActivity] = useState<readonly ActivityEntry[]>([]);

  const { account, publicKey } = useAccount();
  const {
    data: message,
    isLoading: loadingRead,
    refetch: refreshMessage,
  } = useLocalRead<string>(
    () =>
      {{camel_name}}
        .getMessage(keyId)
        .meta({ chainId: CHAIN_ID })
        .build(network),
    [keyId],
  );
  const { send, isPending } = useSendTransaction();

  async function saveMessage(e: React.FormEvent) {
    e.preventDefault();
    if (!account) {
      setConnectOpen(true);
      return;
    }
    if (!publicKey) {
      setStatus({ tone: "err", text: "Connected account does not expose a signing public key." });
      return;
    }
    setStatus({ tone: "info", text: "Waiting for wallet signature…" });
    try {
      const tx = {{camel_name}}
        .setMessage(keyId, draft)
        .signer(publicKey, [capability("coin.GAS")])
        .meta({ chainId: CHAIN_ID, sender: account.accountName })
        .build(network);
      const outcome = await send(tx);
      setStatus({
        tone: "ok",
        text: `Saved "${keyId}" · ${outcome.gas} gas · ${outcome.requestKey.slice(0, 12)}…`,
      });
      setActivity((prev) => [
        {
          id: `${outcome.requestKey}-${Date.now()}`,
          key: keyId,
          text: draft,
          gas: outcome.gas,
          requestKey: outcome.requestKey,
          time: new Date().toLocaleTimeString(),
        },
        ...prev.slice(0, 7),
      ]);
    } catch (err) {
      setStatus({
        tone: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    }
  }

  return (
    <div style={styles.page}>
      <header style={styles.header}>
        <div style={styles.brand}>
          <span style={styles.logo}>P</span>
          <div>
            <div style={styles.title}>{{name}}</div>
            <div style={styles.meta}>
              <span style={styles.dot} />
              <span>{network.id}</span>
              <span>·</span>
              <span>Chain {CHAIN_ID}</span>
            </div>
          </div>
        </div>

        <ConnectButton
          connectOpen={connectOpen}
          onConnectOpenChange={setConnectOpen}
        />
      </header>

      <main style={styles.stack}>
        <section style={styles.card}>
          <div style={styles.cardHead}>
            <strong style={styles.cardTitle}>On-chain message</strong>
            <button
              type="button"
              style={styles.ghostBtn}
              disabled={loadingRead}
              onClick={() => void refreshMessage()}
            >
              {loadingRead ? "Reading…" : "Refresh"}
            </button>
          </div>

          <div style={styles.chips}>
            {PRESET_KEYS.map((preset) => (
              <button
                key={preset}
                type="button"
                style={keyId === preset ? styles.chipActive : styles.chip}
                onClick={() => setKeyId(preset)}
              >
                {preset}
              </button>
            ))}
            <input
              aria-label="Message key"
              style={styles.keyInput}
              value={keyId}
              onChange={(e) => setKeyId(e.target.value)}
              placeholder="Custom key…"
            />
          </div>

          <div style={styles.valueBox}>
            <span style={styles.valueLabel}>messages[{JSON.stringify(keyId)}]</span>
            <div style={styles.valueText}>
              {message !== null ? message : <span style={{ color: "var(--dapp-muted, #a1a1aa)" }}>(no message stored yet)</span>}
            </div>
          </div>
        </section>

        <section style={styles.card}>
          <strong style={styles.cardTitle}>Write to contract</strong>
          <form onSubmit={(e) => void saveMessage(e)} style={styles.form}>
            <input
              aria-label="Message text"
              style={styles.input}
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              placeholder="Enter text to store on-chain…"
            />
            <button type="submit" disabled={isPending} style={styles.primaryBtn}>
              {isPending ? "Sending…" : account ? "Set message" : "Connect & save"}
            </button>
          </form>
          {status && (
            <div
              role="status"
              style={{
                ...styles.status,
                ...(status.tone === "ok"
                  ? styles.statusOk
                  : status.tone === "err"
                    ? styles.statusErr
                    : styles.statusInfo),
              }}
            >
              {status.text}
            </div>
          )}
        </section>

        {activity.length > 0 && (
          <section style={styles.card}>
            <strong style={styles.cardTitle}>Recent transactions</strong>
            <div style={styles.activityList}>
              {activity.map((item) => (
                <div key={item.id} style={styles.activityRow}>
                  <div>
                    <code style={styles.code}>{item.key}</code>
                    <span style={{ marginLeft: 8 }}>{item.text}</span>
                  </div>
                  <div style={{ fontSize: 12, color: "var(--dapp-muted, #a1a1aa)", whiteSpace: "nowrap" }}>
                    {item.gas} gas · {item.time}
                  </div>
                </div>
              ))}
            </div>
          </section>
        )}
      </main>
    </div>
  );
}

const styles: Record<string, React.CSSProperties> = {
  page: {
    fontFamily: "system-ui, -apple-system, BlinkMacSystemFont, sans-serif",
    maxWidth: 640,
    margin: "0 auto",
    padding: "24px 16px 40px",
    color: "var(--dapp-fg, #fafafa)",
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
  brand: { display: "flex", alignItems: "center", gap: 10 },
  logo: {
    width: 32,
    height: 32,
    borderRadius: 8,
    background: "var(--dapp-accent, #2563eb)",
    color: "var(--dapp-accent-fg, #ffffff)",
    fontWeight: 700,
    display: "inline-flex",
    alignItems: "center",
    justifyContent: "center",
  },
  title: { fontSize: 16, fontWeight: 700 },
  meta: { display: "flex", alignItems: "center", gap: 6, fontSize: 12, color: "var(--dapp-muted, #a1a1aa)" },
  dot: { width: 7, height: 7, borderRadius: 99, background: "#22c55e", display: "inline-block" },
  stack: { display: "flex", flexDirection: "column", gap: 14 },
  card: {
    background: "var(--dapp-surface, #121215)",
    border: "1px solid var(--dapp-border, #27272a)",
    borderRadius: 12,
    padding: 16,
    display: "flex",
    flexDirection: "column",
    gap: 12,
  },
  cardHead: { display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 },
  cardTitle: { fontSize: 13, fontWeight: 600, color: "var(--dapp-fg, #fafafa)" },
  chips: { display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" },
  chip: {
    background: "var(--dapp-surface-2, #18181b)",
    color: "var(--dapp-fg, #fafafa)",
    border: "1px solid var(--dapp-border, #27272a)",
    borderRadius: 99,
    padding: "4px 10px",
    fontSize: 12,
    cursor: "pointer",
  },
  chipActive: {
    background: "var(--dapp-accent, #2563eb)",
    color: "var(--dapp-accent-fg, #ffffff)",
    border: "1px solid var(--dapp-accent, #2563eb)",
    borderRadius: 99,
    padding: "4px 10px",
    fontSize: 12,
    cursor: "pointer",
  },
  keyInput: {
    background: "var(--dapp-bg, #09090b)",
    color: "var(--dapp-fg, #fafafa)",
    border: "1px solid var(--dapp-border, #27272a)",
    borderRadius: 6,
    padding: "4px 8px",
    fontSize: 12,
    width: 120,
  },
  valueBox: {
    background: "var(--dapp-bg, #09090b)",
    border: "1px solid var(--dapp-border, #27272a)",
    borderRadius: 8,
    padding: "12px 14px",
  },
  valueLabel: {
    display: "block",
    fontSize: 11,
    fontFamily: "ui-monospace, monospace",
    color: "var(--dapp-muted, #a1a1aa)",
    marginBottom: 4,
  },
  valueText: { fontSize: 16, fontWeight: 600, wordBreak: "break-word" },
  form: { display: "flex", gap: 8 },
  input: {
    flex: 1,
    background: "var(--dapp-bg, #09090b)",
    color: "var(--dapp-fg, #fafafa)",
    border: "1px solid var(--dapp-border, #27272a)",
    borderRadius: 8,
    padding: "8px 12px",
    fontSize: 14,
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
  },
  ghostBtn: {
    background: "transparent",
    color: "var(--dapp-muted, #a1a1aa)",
    border: "1px solid var(--dapp-border, #27272a)",
    borderRadius: 6,
    padding: "4px 8px",
    fontSize: 12,
    cursor: "pointer",
  },
  status: { fontSize: 12, padding: "8px 10px", borderRadius: 8 },
  statusInfo: { background: "rgba(37, 99, 235, 0.14)", color: "#60a5fa", border: "1px solid rgba(37, 99, 235, 0.35)" },
  statusOk: { background: "rgba(34, 197, 94, 0.14)", color: "#4ade80", border: "1px solid rgba(34, 197, 94, 0.35)" },
  statusErr: { background: "rgba(239, 68, 68, 0.14)", color: "#f87171", border: "1px solid rgba(239, 68, 68, 0.35)" },
  activityList: { display: "flex", flexDirection: "column", gap: 6 },
  activityRow: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 12,
    padding: "6px 8px",
    borderRadius: 6,
    background: "var(--dapp-bg, #09090b)",
    border: "1px solid var(--dapp-border, #27272a)",
    fontSize: 13,
  },
  code: {
    fontFamily: "ui-monospace, monospace",
    fontSize: 12,
    color: "var(--dapp-accent, #3b82f6)",
    background: "var(--dapp-surface-2, #18181b)",
    padding: "1px 6px",
    borderRadius: 4,
  },
};

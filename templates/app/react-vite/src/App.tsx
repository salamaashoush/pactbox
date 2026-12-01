import { useCallback, useEffect, useState } from "react";
import { DevWallet, type DevAccount } from "@pact-toolbox/dev-wallet";
import { type Account, type DetectedWallet, WalletRegistry } from "@pact-toolbox/wallet";
import { devWalletAdapter, playgroundWallet } from "@pact-toolbox/wallet-dev";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { capability, createClient, exec } from "@pact-toolbox/wasm";
import { accounts as devPublicAccounts, chains, network, onDeployed } from "virtual:pact-toolbox/network";

import { {{camel_name}} } from "./pact/index.js";

const CHAIN_ID = String(chains[0] ?? 0);
const PRESET_KEYS = ["greeting", "status", "announcement"] as const;

interface DevGlobal {
  readonly accounts?: readonly DevAccount[];
}

function createWalletRegistry(): WalletRegistry {
  const registry = new WalletRegistry([], { storage: null });
  registry.register(playgroundWallet());

  const devGlobal = (globalThis as { __PACT_TOOLBOX_DEV__?: DevGlobal }).__PACT_TOOLBOX_DEV__;
  if (network.local && devGlobal?.accounts && devGlobal.accounts.length > 0) {
    const localWallet = new DevWallet({ local: network.id, settingsStorage: null });
    void localWallet.holdDevAccounts(devGlobal.accounts);
    registry.register(devWalletAdapter(localWallet, { urls: [network.url] }));
  }

  registry.register(eckoWallet());
  return registry;
}

const client = createClient(network);
const registry = createWalletRegistry();

function shortAddr(addr: string): string {
  return addr.length > 20 ? `${addr.slice(0, 10)}…${addr.slice(-6)}` : addr;
}

function formatKda(raw: unknown): string {
  const val =
    typeof raw === "object" && raw !== null
      ? "decimal" in raw
        ? (raw as { decimal: unknown }).decimal
        : "value" in raw
          ? (raw as { value: unknown }).value
          : raw
      : raw;
  const num = Number(val);
  return Number.isFinite(num) ? num.toFixed(2) : String(val);
}

interface ActivityEntry {
  readonly id: string;
  readonly key: string;
  readonly text: string;
  readonly gas: number;
  readonly requestKey: string;
  readonly time: string;
}

export function App() {
  const [keyId, setKeyId] = useState<string>("greeting");
  const [message, setMessage] = useState<string | null>(null);
  const [loadingRead, setLoadingRead] = useState<boolean>(false);
  const [draft, setDraft] = useState<string>("Hello from Pact 5!");

  const [detected, setDetected] = useState<readonly DetectedWallet[]>([]);
  const [pickerOpen, setPickerOpen] = useState<boolean>(false);
  const [walletName, setWalletName] = useState<string | null>(null);
  const [walletAccounts, setWalletAccounts] = useState<readonly Account[]>([]);
  const [account, setAccount] = useState<Account | null>(null);
  const [balance, setBalance] = useState<string | null>(null);

  const [busy, setBusy] = useState<boolean>(false);
  const [status, setStatus] = useState<{ tone: "info" | "ok" | "err"; text: string } | null>(null);
  const [activity, setActivity] = useState<readonly ActivityEntry[]>([]);

  const syncWallet = useCallback(() => {
    setWalletName(registry.active?.name ?? null);
    setWalletAccounts(registry.accounts);
    setAccount(registry.account);
  }, []);

  const refreshBalance = useCallback(async (acct: Account | null) => {
    if (!acct) {
      setBalance(null);
      return;
    }
    try {
      const cmd = exec(`(coin.get-balance ${JSON.stringify(acct.accountName)})`)
        .meta({ chainId: CHAIN_ID, sender: acct.accountName })
        .build(network);
      const res = await client.local(cmd, { preflight: false, signatureVerification: false });
      if (res.result.status === "success") {
        setBalance(formatKda(res.result.data));
      } else {
        setBalance("0.00");
      }
    } catch {
      setBalance(null);
    }
  }, []);

  const refreshMessage = useCallback(async (targetKey: string) => {
    setLoadingRead(true);
    try {
      const sender = registry.account?.accountName ?? devPublicAccounts[0]?.account ?? "sender00";
      const cmd = {{camel_name}}
        .getMessage(targetKey)
        .meta({ chainId: CHAIN_ID, sender })
        .build(network);
      const res = await client.local(cmd, { preflight: false, signatureVerification: false });
      if (res.result.status === "success") {
        setMessage(String(res.result.data));
      } else {
        setMessage(null);
      }
    } catch {
      setMessage(null);
    } finally {
      setLoadingRead(false);
    }
  }, []);

  useEffect(() => {
    const offWallet = registry.onChange(syncWallet);
    void registry.detect().then((list) => {
      setDetected(list);
      const embedded = list.find((w) => w.available && w.wallet.kind === "embedded");
      if (embedded && !registry.active) {
        void registry.connect(embedded.wallet.id, network.id).catch(() => {});
      }
    });
    return offWallet;
  }, [syncWallet]);

  useEffect(() => {
    void refreshBalance(account);
  }, [account, refreshBalance]);

  useEffect(() => {
    void refreshMessage(keyId);
    return onDeployed(() => {
      void refreshMessage(keyId);
      void refreshBalance(registry.account);
    });
  }, [keyId, refreshMessage, refreshBalance]);

  async function connectWallet(walletId: string) {
    setStatus(null);
    try {
      await registry.connect(walletId, network.id);
      setPickerOpen(false);
    } catch (err) {
      setStatus({
        tone: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    }
  }

  async function saveMessage(e: React.FormEvent) {
    e.preventDefault();
    if (!account) {
      setPickerOpen(true);
      return;
    }
    const pubKey = account.publicKeys[0];
    if (!pubKey) {
      setStatus({ tone: "err", text: "Connected account does not expose a signing public key." });
      return;
    }
    setBusy(true);
    setStatus({ tone: "info", text: "Waiting for wallet signature…" });
    try {
      const tx = {{camel_name}}
        .setMessage(keyId, draft)
        .signer(pubKey, [capability("coin.GAS")])
        .meta({ chainId: CHAIN_ID, sender: account.accountName })
        .build(network);
      const [signed] = await registry.sign([tx]);
      if (!signed) throw new Error("Transaction was not signed.");
      setStatus({ tone: "info", text: "Submitting transaction…" });
      const [desc] = await client.send(signed);
      if (!desc) throw new Error("Node did not return a request descriptor.");
      const results = await client.poll([desc]);
      const outcome = results[desc.requestKey];
      if (!outcome || outcome.result.status !== "success") {
        const msg =
          outcome?.result.status === "failure"
            ? outcome.result.error.message
            : "Transaction did not succeed.";
        throw new Error(msg);
      }
      setStatus({
        tone: "ok",
        text: `Saved "${keyId}" · ${outcome.gas} gas · ${desc.requestKey.slice(0, 12)}…`,
      });
      setActivity((prev) => [
        {
          id: `${desc.requestKey}-${Date.now()}`,
          key: keyId,
          text: draft,
          gas: outcome.gas,
          requestKey: desc.requestKey,
          time: new Date().toLocaleTimeString(),
        },
        ...prev.slice(0, 7),
      ]);
      await refreshMessage(keyId);
      await refreshBalance(account);
    } catch (err) {
      setStatus({
        tone: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setBusy(false);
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

        <div style={styles.walletArea}>
          {account ? (
            <div style={styles.walletPill}>
              {balance !== null && <span style={styles.balance}>{balance} KDA</span>}
              {walletAccounts.length > 1 ? (
                <select
                  aria-label="Active account"
                  style={styles.select}
                  value={account.accountName}
                  onChange={(e) => {
                    const next = walletAccounts.find((a) => a.accountName === e.target.value);
                    if (next) registry.selectAccount(next);
                  }}
                >
                  {walletAccounts.map((a) => (
                    <option key={a.accountName} value={a.accountName}>
                      {a.label ? `${a.label} (${shortAddr(a.accountName)})` : shortAddr(a.accountName)}
                    </option>
                  ))}
                </select>
              ) : (
                <span style={styles.accountText} title={account.accountName}>
                  {account.label ?? shortAddr(account.accountName)}
                </span>
              )}
              <button
                type="button"
                style={styles.ghostBtn}
                onClick={() => void registry.disconnect()}
                title={`Disconnect ${walletName ?? "wallet"}`}
              >
                Disconnect
              </button>
            </div>
          ) : (
            <button type="button" style={styles.primaryBtn} onClick={() => setPickerOpen((v) => !v)}>
              Connect wallet
            </button>
          )}
        </div>
      </header>

      {pickerOpen && !account && (
        <section style={styles.card} aria-label="Connect wallet">
          <div style={styles.cardHead}>
            <strong style={styles.cardTitle}>Choose a wallet</strong>
            <button type="button" style={styles.ghostBtn} onClick={() => setPickerOpen(false)}>
              Close
            </button>
          </div>
          <div style={styles.walletList}>
            {detected.map((item) => (
              <div key={item.wallet.id} style={styles.walletRow}>
                <div>
                  <div style={{ fontWeight: 600, fontSize: 13 }}>{item.wallet.name}</div>
                  <div style={{ fontSize: 12, color: "#94a3b8" }}>
                    {item.available ? item.wallet.kind : "Not detected in this browser"}
                  </div>
                </div>
                <button
                  type="button"
                  disabled={!item.available}
                  style={item.available ? styles.primaryBtn : styles.disabledBtn}
                  onClick={() => void connectWallet(item.wallet.id)}
                >
                  Connect
                </button>
              </div>
            ))}
          </div>
        </section>
      )}

      <main style={styles.stack}>
        <section style={styles.card}>
          <div style={styles.cardHead}>
            <strong style={styles.cardTitle}>On-chain message</strong>
            <button
              type="button"
              style={styles.ghostBtn}
              disabled={loadingRead}
              onClick={() => void refreshMessage(keyId)}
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
              {message !== null ? message : <span style={{ color: "#94a3b8" }}>(no message stored yet)</span>}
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
            <button type="submit" disabled={busy} style={styles.primaryBtn}>
              {busy ? "Sending…" : account ? "Set message" : "Connect & save"}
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
                  <div style={{ fontSize: 12, color: "#94a3b8", whiteSpace: "nowrap" }}>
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
    color: "#e2e8f0",
    background: "#0b0f17",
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
    borderBottom: "1px solid #1e293b",
  },
  brand: { display: "flex", alignItems: "center", gap: 10 },
  logo: {
    width: 32,
    height: 32,
    borderRadius: 8,
    background: "#2563eb",
    color: "#fff",
    fontWeight: 700,
    display: "inline-flex",
    alignItems: "center",
    justifyContent: "center",
  },
  title: { fontSize: 16, fontWeight: 700 },
  meta: { display: "flex", alignItems: "center", gap: 6, fontSize: 12, color: "#94a3b8" },
  dot: { width: 7, height: 7, borderRadius: 99, background: "#22c55e", display: "inline-block" },
  walletArea: { display: "flex", alignItems: "center", gap: 8 },
  walletPill: {
    display: "inline-flex",
    alignItems: "center",
    gap: 8,
    padding: "4px 8px",
    borderRadius: 8,
    background: "#111827",
    border: "1px solid #1e293b",
  },
  balance: { fontSize: 12, fontWeight: 600, color: "#93c5fd", fontVariantNumeric: "tabular-nums" },
  accountText: { fontSize: 12, fontFamily: "ui-monospace, monospace" },
  select: {
    background: "#0b0f17",
    color: "#e2e8f0",
    border: "1px solid #334155",
    borderRadius: 6,
    padding: "3px 6px",
    fontSize: 12,
  },
  stack: { display: "flex", flexDirection: "column", gap: 14 },
  card: {
    background: "#111827",
    border: "1px solid #1e293b",
    borderRadius: 10,
    padding: 16,
    display: "flex",
    flexDirection: "column",
    gap: 12,
  },
  cardHead: { display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 },
  cardTitle: { fontSize: 13, letterSpacing: "0.02em", color: "#cbd5e1" },
  chips: { display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" },
  chip: {
    background: "#0b0f17",
    color: "#cbd5e1",
    border: "1px solid #334155",
    borderRadius: 99,
    padding: "4px 10px",
    fontSize: 12,
    cursor: "pointer",
  },
  chipActive: {
    background: "#1d4ed8",
    color: "#fff",
    border: "1px solid #2563eb",
    borderRadius: 99,
    padding: "4px 10px",
    fontSize: 12,
    cursor: "pointer",
  },
  keyInput: {
    background: "#0b0f17",
    color: "#e2e8f0",
    border: "1px solid #334155",
    borderRadius: 6,
    padding: "4px 8px",
    fontSize: 12,
    width: 120,
  },
  valueBox: {
    background: "#0b0f17",
    border: "1px solid #1e293b",
    borderRadius: 8,
    padding: "12px 14px",
  },
  valueLabel: {
    display: "block",
    fontSize: 11,
    fontFamily: "ui-monospace, monospace",
    color: "#64748b",
    marginBottom: 4,
  },
  valueText: { fontSize: 16, fontWeight: 600, wordBreak: "break-word" },
  form: { display: "flex", gap: 8 },
  input: {
    flex: 1,
    background: "#0b0f17",
    color: "#e2e8f0",
    border: "1px solid #334155",
    borderRadius: 8,
    padding: "8px 12px",
    fontSize: 14,
  },
  primaryBtn: {
    background: "#2563eb",
    color: "#fff",
    border: "none",
    borderRadius: 8,
    padding: "8px 14px",
    fontSize: 13,
    fontWeight: 600,
    cursor: "pointer",
  },
  disabledBtn: {
    background: "#1e293b",
    color: "#64748b",
    border: "none",
    borderRadius: 8,
    padding: "6px 12px",
    fontSize: 12,
    cursor: "not-allowed",
  },
  ghostBtn: {
    background: "transparent",
    color: "#94a3b8",
    border: "1px solid #334155",
    borderRadius: 6,
    padding: "4px 8px",
    fontSize: 12,
    cursor: "pointer",
  },
  walletList: { display: "flex", flexDirection: "column", gap: 8 },
  walletRow: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    padding: "8px 10px",
    borderRadius: 8,
    background: "#0b0f17",
    border: "1px solid #1e293b",
  },
  status: { fontSize: 12, padding: "8px 10px", borderRadius: 8 },
  statusInfo: { background: "#172554", color: "#bfdbfe", border: "1px solid #1e40af" },
  statusOk: { background: "#052e16", color: "#bbf7d0", border: "1px solid #166534" },
  statusErr: { background: "#450a0a", color: "#fecaca", border: "1px solid #991b1b" },
  activityList: { display: "flex", flexDirection: "column", gap: 6 },
  activityRow: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 12,
    padding: "6px 8px",
    borderRadius: 6,
    background: "#0b0f17",
    fontSize: 13,
  },
  code: {
    fontFamily: "ui-monospace, monospace",
    fontSize: 12,
    color: "#93c5fd",
    background: "#1e293b",
    padding: "1px 6px",
    borderRadius: 4,
  },
};

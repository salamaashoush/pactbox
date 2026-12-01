import { useCallback, useEffect, useRef, useState } from "react";
import { DevWallet, type DevAccount } from "@pact-toolbox/dev-wallet";
import { type Account, WalletRegistry } from "@pact-toolbox/wallet";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";
import { injectDevWalletProvider } from "@pact-toolbox/wallet-dev";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { type AccountPickerProps, type MountHandle, mountAccountPicker } from "@pact-toolbox/wallet-ui";
import { capability, createClient, exec } from "@pact-toolbox/wasm";
import { accounts as devPublicAccounts, chains, network, onDeployed } from "virtual:pact-toolbox/network";

import { {{camel_name}} } from "./pact/index.js";

const CHAIN_ID = String(chains[0] ?? 0);
const PRESET_KEYS = ["greeting", "status", "announcement"] as const;

interface DevGlobal {
  readonly accounts?: readonly DevAccount[];
}

function createWalletRegistry(): WalletRegistry {
  // Under `pact dev`, announce the local DevWallet via the standard
  // `kadena:announceProvider` / `window.kadena` protocol.
  const devGlobal = (globalThis as { __PACT_TOOLBOX_DEV__?: DevGlobal }).__PACT_TOOLBOX_DEV__;
  if (network.local && devGlobal?.accounts && devGlobal.accounts.length > 0) {
    const localWallet = new DevWallet({ local: network.id, settingsStorage: null });
    void localWallet.holdDevAccounts(devGlobal.accounts);
    injectDevWalletProvider(localWallet, { urls: [network.url] });
  }

  // WalletRegistry automatically discovers announced Kadena providers
  // (Playground Dev Wallet, local DevWallet, or browser extensions) alongside
  // explicit adapters for eckoWALLET and Chainweaver, persisting the last
  // connected wallet in localStorage so reloads reconnect cleanly.
  return new WalletRegistry([eckoWallet(), chainweaverWallet()], {
    storageKey: "pact-app:{{name}}:wallet",
  });
}

const client = createClient(network);
const registry = createWalletRegistry();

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

  const [account, setAccount] = useState<Account | null>(registry.account);
  const [balance, setBalance] = useState<string | null>(null);
  const [connectOpen, setConnectOpen] = useState<boolean>(false);

  const [busy, setBusy] = useState<boolean>(false);
  const [status, setStatus] = useState<{ tone: "info" | "ok" | "err"; text: string } | null>(null);
  const [activity, setActivity] = useState<readonly ActivityEntry[]>([]);

  const pickerRef = useRef<HTMLDivElement>(null);
  const pickerHandle = useRef<MountHandle<AccountPickerProps> | null>(null);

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

  // Mount the Shadow-DOM `@pact-toolbox/wallet-ui` AccountPicker & ConnectDialog.
  useEffect(() => {
    const el = pickerRef.current;
    if (!el) return;
    const handle = mountAccountPicker(el, {
      registry,
      networkId: network.id,
      branding: { appName: "{{name}}" },
      onConnectOpenChange: setConnectOpen,
    });
    pickerHandle.current = handle;
    void registry.reconnect(network.id).catch(() => {});
    return () => {
      handle();
      pickerHandle.current = null;
    };
  }, []);

  useEffect(() => {
    pickerHandle.current?.update({
      balance: balance !== null ? `${balance} KDA` : undefined,
      connectOpen,
    });
  }, [balance, connectOpen]);

  useEffect(() => {
    setAccount(registry.account);
    return registry.onChange(() => {
      setAccount(registry.account);
    });
  }, []);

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

  async function saveMessage(e: React.FormEvent) {
    e.preventDefault();
    if (!account) {
      setConnectOpen(true);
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

        <div ref={pickerRef} style={styles.walletSlot} />
      </header>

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
  walletSlot: { display: "inline-flex", alignItems: "center" },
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

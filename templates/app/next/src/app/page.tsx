"use client";

import { useCallback, useEffect, useState } from "react";
import { DevWallet, type DevAccount } from "@pact-toolbox/dev-wallet";
import { type Account, type DetectedWallet, WalletRegistry } from "@pact-toolbox/wallet";
import { devWalletAdapter, playgroundWallet } from "@pact-toolbox/wallet-dev";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { capability, createClient, exec } from "@pact-toolbox/wasm";
import { accounts as devPublicAccounts, chains, network, onDeployed } from "virtual:pact-toolbox/network";

import { {{camel_name}} } from "../pact/index.js";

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

export default function Page() {
  const [keyId, setKeyId] = useState<string>("greeting");
  const [message, setMessage] = useState<string | null>(null);
  const [draft, setDraft] = useState<string>("Hello from Next.js + Pact 5!");
  const [detected, setDetected] = useState<readonly DetectedWallet[]>([]);
  const [pickerOpen, setPickerOpen] = useState<boolean>(false);
  const [account, setAccount] = useState<Account | null>(null);
  const [balance, setBalance] = useState<string | null>(null);
  const [busy, setBusy] = useState<boolean>(false);
  const [status, setStatus] = useState<string | null>(null);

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
      setBalance(res.result.status === "success" ? formatKda(res.result.data) : "0.00");
    } catch {
      setBalance(null);
    }
  }, []);

  const refreshMessage = useCallback(async (targetKey: string) => {
    try {
      const sender = registry.account?.accountName ?? devPublicAccounts[0]?.account ?? "sender00";
      const cmd = {{camel_name}}
        .getMessage(targetKey)
        .meta({ chainId: CHAIN_ID, sender })
        .build(network);
      const res = await client.local(cmd, { preflight: false, signatureVerification: false });
      setMessage(res.result.status === "success" ? String(res.result.data) : null);
    } catch {
      setMessage(null);
    }
  }, []);

  useEffect(() => {
    const off = registry.onChange(() => setAccount(registry.account));
    void registry.detect().then((list) => {
      setDetected(list);
      const embedded = list.find((w) => w.available && w.wallet.kind === "embedded");
      if (embedded && !registry.active) {
        void registry.connect(embedded.wallet.id, network.id).catch(() => {});
      }
    });
    return off;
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

  async function save(e: React.FormEvent) {
    e.preventDefault();
    if (!account) {
      setPickerOpen(true);
      return;
    }
    const pubKey = account.publicKeys[0];
    if (!pubKey) return;
    setBusy(true);
    setStatus("Signing and submitting…");
    try {
      const tx = {{camel_name}}
        .setMessage(keyId, draft)
        .signer(pubKey, [capability("coin.GAS")])
        .meta({ chainId: CHAIN_ID, sender: account.accountName })
        .build(network);
      const [signed] = await registry.sign([tx]);
      if (!signed) throw new Error("Not signed");
      const [desc] = await client.send(signed);
      if (!desc) throw new Error("No request descriptor");
      const polled = await client.poll([desc]);
      const outcome = polled[desc.requestKey];
      if (!outcome || outcome.result.status !== "success") {
        throw new Error(
          outcome?.result.status === "failure" ? outcome.result.error.message : "Transaction failed",
        );
      }
      setStatus(`Saved "${keyId}" (${outcome.gas} gas)`);
      await refreshMessage(keyId);
      await refreshBalance(account);
    } catch (err) {
      setStatus(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <main style={{ fontFamily: "system-ui, sans-serif", maxWidth: 600, margin: "0 auto", padding: 24, color: "#e2e8f0" }}>
      <header style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 20 }}>
        <div>
          <h1 style={{ margin: 0, fontSize: 18 }}>{{name}}</h1>
          <small style={{ color: "#94a3b8" }}>{network.id} · Chain {CHAIN_ID}</small>
        </div>
        {account ? (
          <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
            {balance && <span style={{ fontSize: 12, color: "#93c5fd" }}>{balance} KDA</span>}
            <span style={{ fontSize: 12 }}>{account.label ?? shortAddr(account.accountName)}</span>
            <button type="button" onClick={() => void registry.disconnect()}>Disconnect</button>
          </div>
        ) : (
          <button type="button" onClick={() => setPickerOpen((v) => !v)}>Connect wallet</button>
        )}
      </header>
      {pickerOpen && !account && (
        <section style={{ marginBottom: 16, padding: 12, border: "1px solid #1e293b", borderRadius: 8 }}>
          {detected.map((w) => (
            <div key={w.wallet.id} style={{ display: "flex", justifyContent: "space-between", padding: "4px 0" }}>
              <span>{w.wallet.name}</span>
              <button
                type="button"
                disabled={!w.available}
                onClick={() => void registry.connect(w.wallet.id, network.id).then(() => setPickerOpen(false))}
              >
                {w.available ? "Connect" : "Unavailable"}
              </button>
            </div>
          ))}
        </section>
      )}
      <section style={{ padding: 16, background: "#111827", border: "1px solid #1e293b", borderRadius: 10, marginBottom: 14 }}>
        <div style={{ display: "flex", gap: 6, marginBottom: 10 }}>
          {PRESET_KEYS.map((k) => (
            <button key={k} type="button" onClick={() => setKeyId(k)}>{k}</button>
          ))}
        </div>
        <div>
          <small style={{ color: "#94a3b8" }}>messages[{JSON.stringify(keyId)}]</small>
          <p style={{ fontWeight: 600, margin: "6px 0 0" }}>{message ?? "(no message stored yet)"}</p>
        </div>
      </section>
      <form onSubmit={(e) => void save(e)} style={{ display: "flex", gap: 8 }}>
        <input style={{ flex: 1, padding: 8 }} value={draft} onChange={(e) => setDraft(e.target.value)} />
        <button type="submit" disabled={busy}>{busy ? "Sending…" : "Set message"}</button>
      </form>
      {status && <p style={{ fontSize: 12, color: "#93c5fd" }}>{status}</p>}
    </main>
  );
}

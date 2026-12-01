"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { DevWallet, type DevAccount } from "@pact-toolbox/dev-wallet";
import { type Account, WalletRegistry } from "@pact-toolbox/wallet";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";
import { injectDevWalletProvider } from "@pact-toolbox/wallet-dev";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { type AccountPickerProps, type MountHandle, mountAccountPicker } from "@pact-toolbox/wallet-ui";
import { capability, createClient, exec } from "@pact-toolbox/wasm";
import { accounts as devPublicAccounts, chains, network, onDeployed } from "virtual:pact-toolbox/network";

import { {{camel_name}} } from "../pact/index.js";

const CHAIN_ID = String(chains[0] ?? 0);
const PRESET_KEYS = ["greeting", "status", "announcement"] as const;

interface DevGlobal {
  readonly accounts?: readonly DevAccount[];
}

function createWalletRegistry(): WalletRegistry {
  const devGlobal = (globalThis as { __PACT_TOOLBOX_DEV__?: DevGlobal }).__PACT_TOOLBOX_DEV__;
  if (typeof window !== "undefined" && network.local && devGlobal?.accounts && devGlobal.accounts.length > 0) {
    const localWallet = new DevWallet({ local: network.id, settingsStorage: null });
    void localWallet.holdDevAccounts(devGlobal.accounts);
    injectDevWalletProvider(localWallet, { urls: [network.url] });
  }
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

export default function Page() {
  const [keyId, setKeyId] = useState<string>("greeting");
  const [message, setMessage] = useState<string | null>(null);
  const [loadingRead, setLoadingRead] = useState<boolean>(false);
  const [draft, setDraft] = useState<string>("Hello from Pact 5!");

  const [account, setAccount] = useState<Account | null>(registry.account);
  const [balance, setBalance] = useState<string | null>(null);
  const [connectOpen, setConnectOpen] = useState<boolean>(false);

  const [busy, setBusy] = useState<boolean>(false);
  const [status, setStatus] = useState<string>("");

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
      setBalance(res.result.status === "success" ? formatKda(res.result.data) : "0.00");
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
      setMessage(res.result.status === "success" ? String(res.result.data) : null);
    } catch {
      setMessage(null);
    } finally {
      setLoadingRead(false);
    }
  }, []);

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
      setStatus("Connected account does not expose a signing public key.");
      return;
    }
    setBusy(true);
    setStatus("Waiting for wallet signature…");
    try {
      const tx = {{camel_name}}
        .setMessage(keyId, draft)
        .signer(pubKey, [capability("coin.GAS")])
        .meta({ chainId: CHAIN_ID, sender: account.accountName })
        .build(network);
      const [signed] = await registry.sign([tx]);
      if (!signed) throw new Error("Transaction was not signed.");
      const [desc] = await client.send(signed);
      if (!desc) throw new Error("Node did not return a request descriptor.");
      const polled = await client.poll([desc]);
      const outcome = polled[desc.requestKey];
      if (!outcome || outcome.result.status !== "success") {
        throw new Error(
          outcome?.result.status === "failure" ? outcome.result.error.message : "Transaction failed.",
        );
      }
      setStatus(`Saved "${keyId}" · ${outcome.gas} gas`);
      await refreshMessage(keyId);
      await refreshBalance(account);
    } catch (err) {
      setStatus(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <main
      style={{
        fontFamily: "system-ui, -apple-system, sans-serif",
        maxWidth: 640,
        margin: "0 auto",
        padding: "24px 16px 40px",
        color: "var(--dapp-fg, #fafafa)",
        background: "var(--dapp-bg, #09090b)",
        minHeight: "100vh",
      }}
    >
      <header
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          gap: 12,
          marginBottom: 20,
          paddingBottom: 16,
          borderBottom: "1px solid var(--dapp-border, #27272a)",
        }}
      >
        <div>
          <h1 style={{ margin: 0, fontSize: 18 }}>{{name}}</h1>
          <div style={{ fontSize: 12, color: "var(--dapp-muted, #a1a1aa)" }}>
            {network.id} · Chain {CHAIN_ID}
          </div>
        </div>
        <div ref={pickerRef} />
      </header>

      <section
        style={{
          background: "var(--dapp-surface, #121215)",
          border: "1px solid var(--dapp-border, #27272a)",
          borderRadius: 12,
          padding: 16,
          marginBottom: 14,
        }}
      >
        <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginBottom: 10 }}>
          {PRESET_KEYS.map((preset) => (
            <button
              key={preset}
              type="button"
              onClick={() => setKeyId(preset)}
              style={{
                background: keyId === preset ? "var(--dapp-accent, #2563eb)" : "var(--dapp-surface-2, #18181b)",
                color: keyId === preset ? "#ffffff" : "var(--dapp-fg, #fafafa)",
                border: "1px solid var(--dapp-border, #27272a)",
                borderRadius: 99,
                padding: "4px 10px",
                fontSize: 12,
                cursor: "pointer",
              }}
            >
              {preset}
            </button>
          ))}
        </div>
        <p style={{ margin: "6px 0 0", fontSize: 15 }}>
          {loadingRead ? "Reading…" : (message ?? "(no message stored yet)")}
        </p>
      </section>

      <form onSubmit={(e) => void saveMessage(e)} style={{ display: "flex", gap: 8 }}>
        <input
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          style={{
            flex: 1,
            padding: "8px 12px",
            borderRadius: 8,
            background: "var(--dapp-surface, #121215)",
            color: "var(--dapp-fg, #fafafa)",
            border: "1px solid var(--dapp-border, #27272a)",
          }}
        />
        <button
          type="submit"
          disabled={busy}
          style={{
            padding: "8px 14px",
            borderRadius: 8,
            border: "none",
            background: "var(--dapp-accent, #2563eb)",
            color: "#ffffff",
            fontWeight: 600,
            cursor: "pointer",
          }}
        >
          {busy ? "Sending…" : account ? "Set message" : "Connect & save"}
        </button>
      </form>
      {status && <p style={{ fontSize: 12, color: "var(--dapp-muted, #a1a1aa)", marginTop: 10 }}>{status}</p>}
    </main>
  );
}

"use client";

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

import { {{camel_name}} } from "../pact/index.js";

const CHAIN_ID = String(chains[0] ?? 0);
const PRESET_KEYS = ["greeting", "status", "announcement"] as const;

interface DevGlobal {
  readonly accounts?: readonly DevAccount[];
}

if (typeof window !== "undefined") {
  const devGlobal = (globalThis as { __PACT_TOOLBOX_DEV__?: DevGlobal }).__PACT_TOOLBOX_DEV__;
  if (network.local && devGlobal?.accounts && devGlobal.accounts.length > 0) {
    const localWallet = new DevWallet({ local: network.id, settingsStorage: null });
    void localWallet.holdDevAccounts(devGlobal.accounts);
    injectDevWalletProvider(localWallet, { urls: [network.url] });
  }
}

const wallets = [eckoWallet(), chainweaverWallet()];

export default function Page() {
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
    } catch (err) {
      setStatus({
        tone: "err",
        text: err instanceof Error ? err.message : String(err),
      });
    }
  }

  return (
    <main style={{ fontFamily: "system-ui, sans-serif", maxWidth: 640, margin: "0 auto", padding: "24px 16px" }}>
      <header style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12, marginBottom: 20, paddingBottom: 16, borderBottom: "1px solid var(--dapp-border, #27272a)" }}>
        <div>
          <h1 style={{ margin: 0, fontSize: 17 }}>{{name}}</h1>
          <div style={{ fontSize: 12, color: "var(--dapp-muted, #a1a1aa)" }}>
            {network.id} · Chain {CHAIN_ID}
          </div>
        </div>
        <ConnectButton
          connectOpen={connectOpen}
          onConnectOpenChange={setConnectOpen}
        />
      </header>

      <section style={{ background: "var(--dapp-surface, #121215)", border: "1px solid var(--dapp-border, #27272a)", borderRadius: 12, padding: 16, marginBottom: 14 }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 10 }}>
          <strong style={{ fontSize: 13 }}>On-chain message</strong>
          <button
            type="button"
            disabled={loadingRead}
            onClick={() => void refreshMessage()}
            style={{ background: "transparent", color: "var(--dapp-muted, #a1a1aa)", border: "1px solid var(--dapp-border, #27272a)", borderRadius: 6, padding: "4px 8px", fontSize: 12, cursor: "pointer" }}
          >
            {loadingRead ? "Reading…" : "Refresh"}
          </button>
        </div>
        <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginBottom: 10 }}>
          {PRESET_KEYS.map((preset) => (
            <button
              key={preset}
              type="button"
              onClick={() => setKeyId(preset)}
              style={{
                background: keyId === preset ? "var(--dapp-accent, #2563eb)" : "var(--dapp-surface-2, #18181b)",
                color: keyId === preset ? "#fff" : "var(--dapp-fg, #fafafa)",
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
        <div style={{ background: "var(--dapp-bg, #09090b)", border: "1px solid var(--dapp-border, #27272a)", borderRadius: 8, padding: "12px 14px" }}>
          <div style={{ fontSize: 11, fontFamily: "ui-monospace, monospace", color: "var(--dapp-muted, #a1a1aa)", marginBottom: 4 }}>
            messages[{JSON.stringify(keyId)}]
          </div>
          <strong style={{ fontSize: 16 }}>
            {message !== null ? message : "(no message stored yet)"}
          </strong>
        </div>
      </section>

      <section style={{ background: "var(--dapp-surface, #121215)", border: "1px solid var(--dapp-border, #27272a)", borderRadius: 12, padding: 16 }}>
        <strong style={{ display: "block", fontSize: 13, marginBottom: 10 }}>Write to contract</strong>
        <form onSubmit={(e) => void saveMessage(e)} style={{ display: "flex", gap: 8 }}>
          <input
            aria-label="Message text"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            style={{ flex: 1, background: "var(--dapp-bg, #09090b)", color: "var(--dapp-fg, #fafafa)", border: "1px solid var(--dapp-border, #27272a)", borderRadius: 8, padding: "8px 12px", fontSize: 14 }}
          />
          <button
            type="submit"
            disabled={isPending}
            style={{ background: "var(--dapp-accent, #2563eb)", color: "#fff", border: "none", borderRadius: 8, padding: "8px 14px", fontSize: 13, fontWeight: 600, cursor: "pointer" }}
          >
            {isPending ? "Sending…" : account ? "Set message" : "Connect & save"}
          </button>
        </form>
        {status && (
          <p role="status" style={{ fontSize: 12, marginTop: 10, color: status.tone === "err" ? "#f87171" : status.tone === "ok" ? "#4ade80" : "#60a5fa" }}>
            {status.text}
          </p>
        )}
      </section>
    </main>
  );
}

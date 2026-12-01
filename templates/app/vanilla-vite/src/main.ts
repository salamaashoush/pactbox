/// <reference types="@pact-toolbox/unplugin/client" />
import { DevWallet, type DevAccount } from "@pact-toolbox/dev-wallet";
import { WalletRegistry } from "@pact-toolbox/wallet";
import { devWalletAdapter, playgroundWallet } from "@pact-toolbox/wallet-dev";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { capability, createClient } from "@pact-toolbox/wasm";
import { accounts as devPublicAccounts, chains, network, onDeployed } from "virtual:pact-toolbox/network";

import { {{camel_name}} } from "./pact/index.js";

const CHAIN_ID = String(chains[0] ?? 0);
const client = createClient(network);
const registry = new WalletRegistry([], { storage: null });
registry.register(playgroundWallet());

const devGlobal = (globalThis as { __PACT_TOOLBOX_DEV__?: { accounts?: readonly DevAccount[] } })
  .__PACT_TOOLBOX_DEV__;
if (network.local && devGlobal?.accounts && devGlobal.accounts.length > 0) {
  const localWallet = new DevWallet({ local: network.id, settingsStorage: null });
  void localWallet.holdDevAccounts(devGlobal.accounts);
  registry.register(devWalletAdapter(localWallet, { urls: [network.url] }));
}
registry.register(eckoWallet());

const app = document.getElementById("app");
let currentMessage = "(no message stored yet)";
let statusText = "";

function escapeHtml(text: string): string {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

async function refresh() {
  const sender = registry.account?.accountName ?? devPublicAccounts[0]?.account ?? "sender00";
  try {
    const cmd = {{camel_name}}
      .getMessage("greeting")
      .meta({ chainId: CHAIN_ID, sender })
      .build(network);
    const res = await client.local(cmd, { preflight: false, signatureVerification: false });
    currentMessage = res.result.status === "success" ? String(res.result.data) : "(no message stored yet)";
  } catch {
    currentMessage = "(no message stored yet)";
  }
  render();
}

function render() {
  if (!app) return;
  const acct = registry.account;
  app.innerHTML = `
    <main style="font-family:system-ui,sans-serif;max-width:560px;margin:2rem auto;padding:1rem;color:#e2e8f0;background:#0b0f17;border-radius:10px">
      <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:1rem">
        <h1 style="margin:0;font-size:1.1rem">{{name}} <small style="color:#94a3b8">${escapeHtml(network.id)}</small></h1>
        <button id="wallet-btn" type="button">${acct ? escapeHtml(acct.label ?? acct.accountName.slice(0, 14)) : "Connect wallet"}</button>
      </div>
      <p>On-chain greeting: <strong>${escapeHtml(currentMessage)}</strong></p>
      <form id="msg-form" style="display:flex;gap:8px">
        <input id="msg-input" value="Hello from Pact 5!" style="flex:1;padding:6px 8px" />
        <button type="submit">Set message</button>
      </form>
      <p style="font-size:12px;color:#93c5fd">${escapeHtml(statusText)}</p>
    </main>
  `;
  app.querySelector("#wallet-btn")?.addEventListener("click", async () => {
    if (registry.active) {
      await registry.disconnect();
    } else {
      const list = await registry.detect();
      const first = list.find((w) => w.available);
      if (first) await registry.connect(first.wallet.id, network.id);
    }
    render();
  });
  app.querySelector("#msg-form")?.addEventListener("submit", async (e) => {
    e.preventDefault();
    const acctNow = registry.account;
    const pubKey = acctNow?.publicKeys[0];
    if (!acctNow || !pubKey) {
      statusText = "Connect a wallet first.";
      render();
      return;
    }
    const input = app.querySelector<HTMLInputElement>("#msg-input");
    const draft = input?.value ?? "";
    statusText = "Signing and submitting…";
    render();
    try {
      const tx = {{camel_name}}
        .setMessage("greeting", draft)
        .signer(pubKey, [capability("coin.GAS")])
        .meta({ chainId: CHAIN_ID, sender: acctNow.accountName })
        .build(network);
      const [signed] = await registry.sign([tx]);
      if (!signed) throw new Error("Not signed");
      const [desc] = await client.send(signed);
      if (!desc) throw new Error("No request key");
      const polled = await client.poll([desc]);
      const outcome = polled[desc.requestKey];
      statusText = outcome?.result.status === "success" ? `Saved (${outcome.gas} gas)` : "Transaction failed";
      await refresh();
    } catch (err) {
      statusText = err instanceof Error ? err.message : String(err);
      render();
    }
  });
}

registry.onChange(() => render());
void registry.detect().then((list) => {
  const embedded = list.find((w) => w.available && w.wallet.kind === "embedded");
  if (embedded) void registry.connect(embedded.wallet.id, network.id).catch(() => {});
});
void refresh();
onDeployed(() => {
  void refresh();
});

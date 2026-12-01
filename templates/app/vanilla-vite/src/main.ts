/// <reference types="@pact-toolbox/unplugin/client" />
import { DevWallet, type DevAccount } from "@pact-toolbox/dev-wallet";
import { WalletRegistry } from "@pact-toolbox/wallet";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";
import { injectDevWalletProvider } from "@pact-toolbox/wallet-dev";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { mountAccountPicker } from "@pact-toolbox/wallet-ui";
import { capability, createClient, exec } from "@pact-toolbox/wasm";
import { accounts as devPublicAccounts, chains, network, onDeployed } from "virtual:pact-toolbox/network";

import { {{camel_name}} } from "./pact/index.js";

const CHAIN_ID = String(chains[0] ?? 0);
const client = createClient(network);

const devGlobal = (globalThis as { __PACT_TOOLBOX_DEV__?: { accounts?: readonly DevAccount[] } })
  .__PACT_TOOLBOX_DEV__;
if (network.local && devGlobal?.accounts && devGlobal.accounts.length > 0) {
  const localWallet = new DevWallet({ local: network.id, settingsStorage: null });
  void localWallet.holdDevAccounts(devGlobal.accounts);
  injectDevWalletProvider(localWallet, { urls: [network.url] });
}

const registry = new WalletRegistry([eckoWallet(), chainweaverWallet()], {
  storageKey: "pact-app:{{name}}:wallet",
});

const app = document.getElementById("app");
let currentMessage = "(no message stored yet)";
let statusText = "";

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
  return Number.isFinite(num) ? `${num.toFixed(2)} KDA` : `${String(val)} KDA`;
}

if (app) {
  app.innerHTML = `
    <main style="font-family:system-ui,-apple-system,sans-serif;max-width:600px;margin:0 auto;padding:24px 16px;color:var(--dapp-fg,#fafafa)">
      <header style="display:flex;justify-content:space-between;align-items:center;gap:12px;margin-bottom:20px;padding-bottom:16px;border-bottom:1px solid var(--dapp-border,#27272a)">
        <div>
          <h1 style="margin:0;font-size:17px">{{name}}</h1>
          <div style="font-size:12px;color:var(--dapp-muted,#a1a1aa)">${network.id} · Chain ${CHAIN_ID}</div>
        </div>
        <div id="wallet-slot"></div>
      </header>
      <section style="background:var(--dapp-surface,#121215);border:1px solid var(--dapp-border,#27272a);border-radius:12px;padding:16px;margin-bottom:14px">
        <div style="font-size:12px;color:var(--dapp-muted,#a1a1aa);margin-bottom:6px">On-chain greeting</div>
        <strong id="msg-value" style="font-size:16px">(no message stored yet)</strong>
      </section>
      <form id="msg-form" style="display:flex;gap:8px">
        <input id="msg-input" value="Hello from Pact 5!" style="flex:1;padding:8px 12px;border-radius:8px;background:var(--dapp-surface,#121215);color:var(--dapp-fg,#fafafa);border:1px solid var(--dapp-border,#27272a)" />
        <button id="msg-submit" type="submit" style="padding:8px 14px;border-radius:8px;border:none;background:var(--dapp-accent,#2563eb);color:#fff;font-weight:600;cursor:pointer">Connect &amp; save</button>
      </form>
      <p id="msg-status" style="font-size:12px;color:var(--dapp-muted,#a1a1aa);margin-top:10px"></p>
    </main>
  `;

  const walletSlot = app.querySelector<HTMLElement>("#wallet-slot");
  const msgValue = app.querySelector<HTMLElement>("#msg-value");
  const msgStatus = app.querySelector<HTMLElement>("#msg-status");
  const msgSubmit = app.querySelector<HTMLButtonElement>("#msg-submit");
  const msgInput = app.querySelector<HTMLInputElement>("#msg-input");

  let picker: ReturnType<typeof mountAccountPicker> | null = null;
  if (walletSlot) {
    picker = mountAccountPicker(walletSlot, {
      registry,
      networkId: network.id,
      branding: { appName: "{{name}}" },
      onConnectOpenChange: (open) => picker?.update({ connectOpen: open }),
    });
    void registry.reconnect(network.id).catch(() => {});
  }

  function renderText() {
    if (msgValue) msgValue.textContent = currentMessage;
    if (msgStatus) msgStatus.textContent = statusText;
    if (msgSubmit) msgSubmit.textContent = registry.account ? "Set message" : "Connect & save";
  }

  async function refreshBalance() {
    const acct = registry.account;
    if (!acct) {
      picker?.update({ balance: undefined });
      return;
    }
    try {
      const cmd = exec(`(coin.get-balance ${JSON.stringify(acct.accountName)})`)
        .meta({ chainId: CHAIN_ID, sender: acct.accountName })
        .build(network);
      const res = await client.local(cmd, { preflight: false, signatureVerification: false });
      picker?.update({ balance: res.result.status === "success" ? formatKda(res.result.data) : "0.00 KDA" });
    } catch {
      picker?.update({ balance: undefined });
    }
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
    renderText();
  }

  app.querySelector("#msg-form")?.addEventListener("submit", async (e) => {
    e.preventDefault();
    const acct = registry.account;
    if (!acct) {
      picker?.update({ connectOpen: true });
      return;
    }
    const pubKey = acct.publicKeys[0];
    if (!pubKey) {
      statusText = "Connected account has no signing key.";
      renderText();
      return;
    }
    statusText = "Waiting for wallet signature…";
    renderText();
    try {
      const tx = {{camel_name}}
        .setMessage("greeting", msgInput?.value ?? "")
        .signer(pubKey, [capability("coin.GAS")])
        .meta({ chainId: CHAIN_ID, sender: acct.accountName })
        .build(network);
      const [signed] = await registry.sign([tx]);
      if (!signed) throw new Error("Not signed");
      const [desc] = await client.send(signed);
      if (!desc) throw new Error("No request key");
      const polled = await client.poll([desc]);
      const outcome = polled[desc.requestKey];
      statusText = outcome?.result.status === "success" ? `Saved (${outcome.gas} gas)` : "Transaction failed";
      await refresh();
      await refreshBalance();
    } catch (err) {
      statusText = err instanceof Error ? err.message : String(err);
      renderText();
    }
  });

  registry.onChange(() => {
    renderText();
    void refreshBalance();
  });

  void refresh();
  onDeployed(() => {
    void refresh();
    void refreshBalance();
  });
}

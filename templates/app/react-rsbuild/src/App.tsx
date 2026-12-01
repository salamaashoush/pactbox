import { useEffect, useState } from "react";
import { createClient } from "@pact-toolbox/wasm";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import { network, onDeployed } from "virtual:pact-toolbox/network";

import { {{camel_name}} } from "./pact/index.js";

const client = createClient(network);
const wallet = eckoWallet();

export function App() {
  const [message, setMessage] = useState<string>("");
  const [draft, setDraft] = useState<string>("hello");
  const [account, setAccount] = useState<string | null>(null);
  const [status, setStatus] = useState<string>("");

  async function refresh() {
    try {
      const text = await client.read({{camel_name}}.getMessage("greeting"), { chainId: "0" });
      setMessage(String(text));
    } catch {
      setMessage("(no message stored yet)");
    }
  }

  useEffect(() => {
    void refresh();
    return onDeployed(() => {
      void refresh();
    });
  }, []);

  async function connect() {
    const accounts = await wallet.connect(network.id);
    setAccount(accounts[0]?.accountName ?? null);
  }

  async function save() {
    if (!account) return;
    setStatus("Submitting...");
    const tx = {{camel_name}}
      .setMessage("greeting", draft)
      .meta({ chainId: "0", sender: account })
      .build(network);
    const [signed] = await wallet.sign([tx]);
    const res = await client.submitAndPoll(signed);
    setStatus(res.status === "success" ? "Saved!" : "Failed");
    await refresh();
  }

  return (
    <main style={{ fontFamily: "system-ui, sans-serif", maxWidth: 520, margin: "3rem auto" }}>
      <h1>{{name}}</h1>
      <p>
        On-chain message: <strong>{message}</strong>
      </p>
      {account ? (
        <div>
          <p>Connected: {account}</p>
          <input value={draft} onChange={(e) => setDraft(e.target.value)} />
          <button type="button" onClick={() => void save()}>
            Save message
          </button>
        </div>
      ) : (
        <button type="button" onClick={() => void connect()}>
          Connect wallet
        </button>
      )}
      {status && <p>{status}</p>}
    </main>
  );
}

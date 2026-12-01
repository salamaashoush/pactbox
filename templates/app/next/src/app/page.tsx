"use client";

import { useEffect, useState } from "react";
import { createClient } from "@pact-toolbox/wasm";
import { network, onDeployed } from "virtual:pact-toolbox/network";

import { {{camel_name}} } from "../pact/index.js";

const client = createClient(network);

export default function Page() {
  const [message, setMessage] = useState<string>("");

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

  return (
    <main style={{ fontFamily: "system-ui, sans-serif", maxWidth: 520, margin: "3rem auto" }}>
      <h1>{{name}}</h1>
      <p>
        On-chain message: <strong>{message}</strong>
      </p>
    </main>
  );
}

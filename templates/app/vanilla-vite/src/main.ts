import { createClient } from "@pact-toolbox/wasm";
import { network, onDeployed } from "virtual:pact-toolbox/network";

import { {{camel_name}} } from "./pact/index.js";

const client = createClient(network);
const app = document.getElementById("app");

async function render() {
  if (!app) return;
  let text = "(no message stored yet)";
  try {
    text = String(await client.read({{camel_name}}.getMessage("greeting"), { chainId: "0" }));
  } catch {
    // not yet written
  }
  app.innerHTML = `<h1>{{name}}</h1><p>On-chain message: <strong>${text}</strong></p>`;
}

void render();
onDeployed(() => {
  void render();
});

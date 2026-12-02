import { render } from "@barqjs/web";

import { App } from "./App.tsx";
import { EXPLORER_CSS } from "./styles.ts";

const styleEl = document.createElement("style");
styleEl.textContent = EXPLORER_CSS;
document.head.appendChild(styleEl);

const root = document.getElementById("app");
if (root) {
  render(() => <App />, root);
}

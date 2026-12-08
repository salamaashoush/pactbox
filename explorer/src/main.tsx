import "./styles/tokens.css";
import "./styles/explorer.css";

import { render } from "@barqjs/web";

import { App } from "./App.tsx";
import { interceptLinks } from "./router.ts";

const root = document.getElementById("app");
if (root) {
  interceptLinks(document);
  render(() => <App />, root);
}

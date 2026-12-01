import { render } from "@barqjs/web";

import { App } from "./App.tsx";

const root = document.getElementById("app");
if (root === null) throw new Error("no #app in index.html");

root.replaceChildren();
document.getElementById("boot-skeleton-style")?.remove();
document.documentElement.classList.remove("boot-dark");

render(() => <App />, root);

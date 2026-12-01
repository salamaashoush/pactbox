import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { encodeProjectZip, filesToTree, importProjectZip } from "../src/pact/projects.ts";
import {
  ROOT_URI,
  appEntryOf,
  chainDocOf,
  chainTab,
  chainUri,
  isPact,
  languageOf,
  pathOf,
  tabOf,
  uriOf,
} from "../src/pact/workspace.ts";

describe("playground workspace URI helpers", () => {
  it("normalizes chainUri to Monaco's canonical single-slash pact-chain:/ form and parses both forms", () => {
    const uri = chainUri(0, "coin");
    assert.equal(uri, "pact-chain:/0/coin.pact");
    assert.deepEqual(chainDocOf(uri), { chain: 0, name: "coin" });
    assert.deepEqual(chainDocOf("pact-chain:///2/free.todos.pact"), { chain: 2, name: "free.todos" });
    assert.equal(chainDocOf("file:///workspace/app.pact"), undefined);
    assert.equal(chainDocOf("pact-chain:/bad"), undefined);
    assert.equal(tabOf(uri), chainTab(0, "coin"));
    assert.equal(tabOf("pact-chain:///1/ns.mod.pact"), "chain:1/ns.mod");
  });

  it("maps workspace URIs, paths, app entrypoints, and languages consistently", () => {
    assert.equal(uriOf("pact/app.pact"), `${ROOT_URI}pact/app.pact`);
    assert.equal(pathOf(uriOf("pact/app.pact")), "pact/app.pact");
    assert.equal(tabOf(uriOf("pact/app.repl")), "pact/app.repl");
    assert.equal(isPact("a.pact"), true);
    assert.equal(isPact("a.repl"), true);
    assert.equal(isPact("pact.toml"), false);
    assert.equal(languageOf("a.pact"), "pact");
    assert.equal(languageOf("pact.toml"), "toml");
    assert.equal(languageOf("src/App.tsx"), "typescript");
    assert.equal(languageOf("src/main.js"), "javascript");
    assert.equal(languageOf("package.json"), "json");
    assert.equal(languageOf("index.html"), "html");
    assert.equal(languageOf("styles.css"), "css");
    assert.equal(languageOf("README.md"), "markdown");
    assert.equal(languageOf("unknown.bin"), undefined);
    assert.equal(appEntryOf(["pact.toml", "src/main.tsx", "src/App.tsx"]), "src/main.tsx");
    assert.equal(appEntryOf(["pact.toml", "src/app/page.tsx"]), "src/app/page.tsx");
    assert.equal(appEntryOf(["pact.toml", "token.pact"]), undefined);
  });
});

describe("playground project ZIP export/import and tree helpers", () => {
  it("round-trips nested workspace files through PKZIP encoding and decoding", async () => {
    const original = {
      "pact.toml": 'name = "hello-dapp"\n',
      "pact/hello.pact": '(module hello "admin" (defun hi () "Hello, λ!"))\n',
      "src/App.tsx": 'export function App() { return <h1>Hello</h1>; }\n',
      "package.json": '{"name":"hello-dapp"}\n',
    };
    const zipBytes = encodeProjectZip("hello-dapp", original);
    const decoded = await importProjectZip(zipBytes.buffer);
    assert.deepEqual(decoded, original);

    const tree = filesToTree(decoded);
    assert.equal(tree["pact.toml"], original["pact.toml"]);
    assert.equal(tree.pact["hello.pact"], original["pact/hello.pact"]);
    assert.equal(tree.src["App.tsx"], original["src/App.tsx"]);
  });
});

import assert from "node:assert/strict";
import { describe, it } from "node:test";

import {
  ROOT_URI,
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

  it("maps workspace URIs, paths, and languages consistently", () => {
    assert.equal(uriOf("pact/app.pact"), `${ROOT_URI}pact/app.pact`);
    assert.equal(pathOf(uriOf("pact/app.pact")), "pact/app.pact");
    assert.equal(tabOf(uriOf("pact/app.repl")), "pact/app.repl");
    assert.equal(isPact("a.pact"), true);
    assert.equal(isPact("a.repl"), true);
    assert.equal(isPact("pact.toml"), false);
    assert.equal(languageOf("a.pact"), "pact");
    assert.equal(languageOf("pact.toml"), "toml");
    assert.equal(languageOf("README.md"), undefined);
  });
});

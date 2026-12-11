// One contract for both runtime packages: run with PACT_RUNTIME set to a
// built package directory (dist/wasm or dist/node). With PACT_BIN set to a
// `pact` binary, the client is also checked against a local network it
// serves.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { createServer } from "node:net";
import { join } from "node:path";
import { after, before, describe, test } from "node:test";
import { pathToFileURL } from "node:url";

const dir = process.env.PACT_RUNTIME;
assert.ok(dir, "PACT_RUNTIME names the package directory to test");
const rt = await import(pathToFileURL(join(dir, "index.js")).href);
const vectors = JSON.parse(readFileSync(new URL("./vectors.json", import.meta.url), "utf8"));

const SENDER00 = {
  account: "sender00",
  public: "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca",
  secret: "251a920c403ae8c8f65f59142316af3c82b631fba46ddea92ee8c95035bd2898",
};

// Signs for each of `secrets` that the command names as a signer, as a
// host holding several keys does.
const signWith =
  (...secrets) =>
  (command) => {
    const signers = new Set(JSON.parse(command.cmd).signers.map((s) => s.pubKey));
    return secrets.reduce((c, secret) => (signers.has(rt.publicKey(secret)) ? rt.signWithKey(c, secret) : c), command);
  };

// coin's descriptor as `pact codegen` writes it (crates/pactbox-codegen/tests/golden/coin.ts).
const COIN = JSON.parse(
  /}>\((".*")\);\n$/s.exec(
    readFileSync(new URL("../../../crates/pactbox-codegen/tests/golden/coin.ts", import.meta.url), "utf8"),
  )[1],
);
const coin = rt.defineModule(COIN);

describe("vectors shared with pactbox-api", () => {
  test("hashes and keys", () => {
    for (const [text, hash] of vectors.hashes) assert.equal(rt.hash(text), hash);
    assert.equal(rt.publicKey(vectors.secret), vectors.public);
  });

  test("a command is built as pactbox-api encodes it, and signed as it signs", () => {
    const testnet = rt.network("testnet06");
    const tx = rt
      .exec('(coin.transfer "a" "b" (read-decimal "amount"))')
      .data("amount", { decimal: "1.5" })
      .data("count", 170141183460469231731687303715884105727n)
      .data("note", "tab\there \b")
      .signer(vectors.public, [rt.capability("coin.TRANSFER", "a", "b", { decimal: "1.5" })])
      .meta({ chainId: "1", sender: `k:${vectors.public}`, creationTime: 1700000000 })
      .nonce("vector")
      .build(testnet);
    assert.equal(tx.cmd, vectors.cmd);
    assert.equal(tx.hash, vectors.hash);
    assert.equal(JSON.stringify(JSON.parse(tx.cmd)), tx.cmd, "the text survives JavaScript");
    const signed = rt.signWithKey(tx, vectors.secret);
    assert.deepEqual(signed.sigs, [{ pubKey: vectors.public, sig: vectors.sig }]);
    assert.equal(rt.isSigned(signed), true);
    assert.equal(rt.isSigned(tx), false);
  });
});

describe("Ed448 keys", () => {
  const ed = vectors.ed448;
  const local = rt.network("development", { url: "http://x" });
  const command = { cmd: ed.cmd, hash: rt.hash(ed.cmd), sigs: [{ pubKey: ed.publicKey, sig: null }] };

  test("a signature pactbox-api made verifies, and a forged one names its key", () => {
    const signed = rt.addSignatures(command, [{ pubKey: ed.publicKey, sig: ed.sig }]);
    assert.equal(rt.isSigned(signed), true);
    assert.equal(rt.decodePayload(ed.cmd).signers[0].scheme, "ED448");
    const forged = `${ed.sig.slice(0, -4)}${ed.sig.endsWith("0000") ? "0100" : "0000"}`;
    assert.throws(
      () => rt.addSignatures(command, [{ pubKey: ed.publicKey, sig: forged }]),
      (e) => e instanceof rt.SignatureError && e.publicKey === ed.publicKey,
    );
  });

  test("derives, generates, builds signers, and signs with Ed448 on both @pactbox/wasm and @pactbox/node", () => {
    const pair = rt.keyPair(ed.secret);
    assert.equal(pair.scheme, "ED448");
    assert.equal(pair.publicKey, ed.publicKey);
    assert.equal(pair.keysetKey, ed.keysetKey);
    assert.equal(pair.account, `k:${ed.keysetKey}`);
    assert.equal(rt.publicKey({ secretKey: ed.secret, scheme: "ED448" }), ed.publicKey);

    const tx = rt.exec("(+ 1 2)").signer(ed.publicKey).meta({ chainId: "0" }).build(local);
    const [signer] = rt.decodePayload(tx.cmd).signers;
    assert.equal(signer.scheme, "ED448");
    assert.equal(signer.publicKey, ed.publicKey);

    assert.deepEqual(rt.signWithKey(command, ed.secret).sigs, [{ pubKey: ed.publicKey, sig: ed.sig }]);

    const fresh = rt.keygen("ED448");
    assert.equal(fresh.scheme, "ED448");
    assert.equal(fresh.publicKey.length, 114);
    assert.equal(fresh.secretKey.length, 114);
    assert.equal(fresh.keysetKey.length, 64);
    assert.equal(fresh.account, `k:${fresh.keysetKey}`);

    const freshTx = rt.exec("(+ 1 2)").signer(fresh.publicKey).meta({ chainId: "0" }).build(local);
    const freshSigned = rt.signWithKey(freshTx, fresh.secretKey);
    assert.equal(rt.isSigned(freshSigned), true);

    const asEd25519 = rt
      .exec("(+ 1 2)")
      .signer({ publicKey: fresh.publicKey, scheme: "ED25519" })
      .meta({ chainId: "0" })
      .build(local);
    assert.throws(() => rt.signWithKey(asEd25519, fresh.secretKey), rt.SignatureError);
  });
});

describe("SLH-DSA keys", () => {
  const pq = vectors.slhDsa;
  const publicKey = pq.keysetKey.slice(1);
  const local = rt.network("development", { url: "http://x" });
  const command = { cmd: pq.cmd, hash: rt.hash(pq.cmd), sigs: [{ pubKey: publicKey, sig: null }] };

  test("a signature pactbox-api made verifies, and a forged one names its key", () => {
    const signed = rt.addSignatures(command, [{ pubKey: publicKey, sig: pq.sig }]);
    assert.equal(rt.isSigned(signed), true);
    assert.equal(rt.decodePayload(pq.cmd).signers[0].scheme, "SLH-DSA-SHA2-128s");
    const forged = `${pq.sig.slice(0, -2)}${pq.sig.endsWith("AA") ? "BA" : "AA"}`;
    assert.throws(
      () => rt.addSignatures(command, [{ pubKey: publicKey, sig: forged }]),
      (e) => e instanceof rt.SignatureError && e.publicKey === publicKey,
    );
  });

  test("a q key builds an SLH-DSA signer", () => {
    const tx = rt.exec("(+ 1 2)").signer(pq.keysetKey).meta({ chainId: "0" }).build(local);
    const [signer] = rt.decodePayload(tx.cmd).signers;
    assert.equal(signer.scheme, "SLH-DSA-SHA2-128s");
    assert.equal(signer.publicKey, publicKey);
  });

  if (dir.endsWith("wasm")) {
    test("@pactbox/wasm verifies SLH-DSA but refuses SLH-DSA keys", () => {
      const refused = (e) => e instanceof rt.SignatureError && /does not make them/.test(e.message);
      assert.throws(() => rt.signWithKey(command, pq.secret), refused);
      assert.throws(() => rt.keyPair({ secretKey: pq.secret, scheme: "SLH-DSA-SHA2-128s" }), refused);
      assert.throws(() => rt.keygen("SLH-DSA-SHA2-128s"), refused);
    });
  } else {
    test("a key's pair and its q: account come from its secret", () => {
      const pair = rt.keyPair(pq.secret);
      assert.equal(pair.scheme, "SLH-DSA-SHA2-128s");
      assert.equal(pair.keysetKey, pq.keysetKey);
      assert.equal(pair.account, `q:${publicKey}`);
      assert.equal(rt.publicKey({ secretKey: pq.secret, scheme: "SLH-DSA-SHA2-128s" }), publicKey);
      assert.throws(() => rt.keyPair({ secretKey: pq.secret, scheme: "SLH-DSA-SHA2-192s" }), rt.ValueError);
    });

    test("signs hedged SLH-DSA signatures that verify, and refuses a key of the wrong scheme for its signer", () => {
      const [signed] = rt.signWithKey(command, pq.secret).sigs;
      assert.equal(signed.pubKey, publicKey);
      assert.notEqual(signed.sig, pq.sig, "SLH-DSA signs hedged; the vector is the deterministic signature");
      rt.addSignatures(command, [signed]);
      const fresh = rt.keygen("SLH-DSA-SHA2-128s");
      assert.equal(fresh.account, `q:${fresh.publicKey}`);
      const asEd25519 = rt.exec("(+ 1 2)").signer({ publicKey: fresh.publicKey, scheme: "ED25519" }).meta({ chainId: "0" }).build(local);
      assert.throws(() => rt.signWithKey(asEd25519, fresh.secretKey), rt.SignatureError);
    });
  }
});

describe("signatures the runtime does not verify", () => {
  test("WebAuthn on P-384 is refused, naming the curve", () => {
    const { publicKey, cmd, sig } = vectors.p384;
    const command = { cmd, hash: rt.hash(cmd), sigs: [{ pubKey: publicKey, sig: null }] };
    assert.throws(
      () => rt.addSignatures(command, [{ pubKey: publicKey, sig }]),
      (e) => e instanceof rt.SignatureError && e.message.includes("P-384") && e.publicKey === publicKey,
    );
  });
});

describe("values", () => {
  test("a JavaScript number is never a Pact value", () => {
    assert.throws(
      () => rt.exec("1").data("n", 1).meta({ chainId: "0" }).build(rt.network("development", { url: "http://x" })),
      rt.ValueError,
    );
  });

  test("generated calls read typed arguments from message data", () => {
    const local = rt.network("development", { url: "http://x" });
    const tx = coin.transfer("k:a", "k:b", rt.decimal("1.0")).meta({ chainId: "0" }).build(local);
    const payload = rt.decodePayload(tx.cmd);
    assert.equal(payload.exec.code, '(coin.transfer (read-msg "a0") (read-msg "a1") (read-msg "a2"))');
    assert.deepEqual(payload.exec.data.a2, { decimal: "1.0" });
    assert.throws(() => coin.transfer("k:a", "k:b", 1).meta({ chainId: "0" }).build(local), rt.ValueError);
    assert.equal(typeof coin.constants.MINIMUM_PRECISION, "bigint");
    assert.deepEqual(coin.ref.refName, { namespace: null, name: "coin" });
    const cap = coin.cap.TRANSFER("k:a", "k:b", rt.decimal("1.0"));
    const capTx = rt.exec("1").signer("ab", [cap]).meta({ chainId: "0" }).build(local);
    assert.deepEqual(rt.decodePayload(capTx.cmd).signers[0].caps, [
      { name: "coin.TRANSFER", args: ["k:a", "k:b", { decimal: "1.0" }] },
    ]);
    const events = [{ name: "TRANSFER", module: "coin", moduleHash: "h", params: ["k:a", "k:b", { decimal: "2.5" }] }];
    assert.deepEqual(coin.event.TRANSFER.match(events), [["k:a", "k:b", "2.5"]]);
  });

  test("times keep microseconds", () => {
    assert.equal(rt.time(new Date(Date.UTC(2024, 0, 1, 0, 0, 0, 123))), "2024-01-01T00:00:00.123000Z");
    assert.equal(rt.time(new Date(Date.UTC(2024, 0, 1))), "2024-01-01T00:00:00Z");
    assert.equal(rt.time("2024-01-01T00:00:00.123456Z"), "2024-01-01T00:00:00.123456Z");
    assert.throws(() => rt.decimal("1e5"), rt.ValueError);
  });

  test("decimal and time reject invalid inputs with ValueError", () => {
    assert.equal(rt.decimal(42n), "42");
    assert.equal(rt.decimal(" -1.25 "), "-1.25");
    assert.throws(() => rt.decimal(""), rt.ValueError);
    assert.throws(() => rt.decimal("not-a-number"), rt.ValueError);
    assert.throws(() => rt.decimal("1.2.3"), rt.ValueError);
    assert.throws(() => rt.time(new Date("invalid")), rt.ValueError);
    assert.throws(() => rt.time("2024-01-01"), rt.ValueError);
    assert.throws(() => rt.time(""), rt.ValueError);
  });

  test("keyset, keysetRef, decimal formatting/comparison, time helpers, and shortenAccount", () => {
    assert.deepEqual(rt.keyset(["k1", "k2"]), { keys: ["k1", "k2"], pred: "keys-all" });
    assert.deepEqual(rt.keyset(["k1"], "keys-any"), { keys: ["k1"], pred: "keys-any" });
    assert.deepEqual(rt.keysetRef("admin"), { keysetref: "admin" });
    assert.deepEqual(rt.keysetRef("admin", "free"), { keysetref: { ns: "free", ksn: "admin" } });

    // Pure string decimal formatting (exact, arbitrary precision, no floats).
    assert.equal(rt.formatDecimal("1000.0"), "1,000");
    assert.equal(rt.formatDecimal("1000.0", { minDecimals: 2 }), "1,000.00");
    assert.equal(rt.formatDecimal("1234.5678", { maxDecimals: 2 }), "1,234.57");
    assert.equal(rt.formatDecimal("9.999", { maxDecimals: 2, minDecimals: 2 }), "10.00");
    assert.equal(rt.formatDecimal("-0.004", { maxDecimals: 2 }), "0");
    assert.equal(
      rt.formatDecimal("123456789012345678901234567890.12345678901234567890"),
      "123,456,789,012,345,678,901,234,567,890.1234567890123456789",
    );
    assert.equal(rt.formatDecimal("1500", { compact: true }), "1.5K");
    assert.equal(rt.formatDecimal("2500000", { compact: true }), "2.5M");
    assert.equal(rt.formatDecimal("1234567890", { compact: true, maxDecimals: 2 }), "1.23B");
    assert.equal(rt.formatDecimal("999999.99", { compact: true, maxDecimals: 1 }), "1M");
    assert.throws(() => rt.formatDecimal("1e5"), rt.ValueError);

    // Pure BigInt/string decimal comparison.
    assert.equal(rt.compareDecimal("0", "-0.000"), 0);
    assert.equal(rt.compareDecimal("1.5", "1.5000"), 0);
    assert.equal(rt.compareDecimal("-1.5", "-1.25"), -1);
    assert.equal(rt.compareDecimal("-1.25", "-1.5"), 1);
    assert.equal(
      rt.compareDecimal("999999999999999999999999999999.000000000000000000001", "999999999999999999999999999999.000000000000000000002"),
      -1,
    );
    assert.throws(() => rt.compareDecimal("abc", "1"), rt.ValueError);

    // Time helpers.
    const base = new Date(Date.UTC(2025, 4, 1, 12, 0, 0));
    const later = rt.timeFromNow(90, base);
    assert.equal(later, "2025-05-01T12:01:30Z");
    assert.equal(rt.parseTime(later).getTime(), base.getTime() + 90_000);
    assert.equal(rt.parseTime(rt.time("2024-01-01T00:00:00.123456Z")).getUTCMilliseconds(), 123);
    assert.throws(() => rt.parseTime(""), rt.ValueError);
    assert.throws(() => rt.timeFromNow(Number.NaN, base), rt.ValueError);

    // Account shortening.
    assert.equal(rt.shortenAccount("alice"), "alice");
    assert.equal(
      rt.shortenAccount("k:368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca"),
      "k:368820…3cca",
    );
    assert.equal(
      rt.shortenAccount("q:abcdef1234567890abcdef1234567890", 4, 4),
      "q:abcd…7890",
    );
  });

  test("defpact continuation helpers (.continue and .rollback) build cont transactions", () => {
    const local = rt.network("development", { url: "http://x" });
    const contTx = coin.pact.transferCrosschain
      .continue("pact-id-1", 1, { proof: "spv-proof-b64", data: { note: "step1" } })
      .meta({ chainId: "1", sender: "sender00" })
      .build(local);
    const contPayload = rt.decodePayload(contTx.cmd);
    assert.equal(contPayload.cont.pactId, "pact-id-1");
    assert.equal(contPayload.cont.step, 1);
    assert.equal(contPayload.cont.rollback, false);
    assert.equal(contPayload.cont.proof, "spv-proof-b64");
    assert.deepEqual(contPayload.cont.data, { note: "step1" });

    const rbTx = coin.pact.transferCrosschain
      .rollback("pact-id-1", 0, { proof: null })
      .meta({ chainId: "0", sender: "sender00" })
      .build(local);
    const rbPayload = rt.decodePayload(rbTx.cmd);
    assert.equal(rbPayload.cont.pactId, "pact-id-1");
    assert.equal(rbPayload.cont.step, 0);
    assert.equal(rbPayload.cont.rollback, true);
    assert.equal(rbPayload.cont.proof, null);
  });

  test("module proxies are not accidental thenables", async () => {
    assert.equal(coin.then, undefined);
    assert.equal(coin.pact.then, undefined);
    assert.equal(coin.cap.then, undefined);
    assert.equal(coin.event.then, undefined);
    assert.equal(coin.toJSON, undefined);
    assert.equal(await Promise.resolve(coin), coin);
    assert.equal(await Promise.resolve(coin.cap), coin.cap);
  });

  test("bound module refs resolve lazily at build time and explicitly via resolveRef", () => {
    const readDescriptor = (file) =>
      JSON.parse(
        /}>\((".*")\);\n$/s.exec(
          readFileSync(new URL(`../../../crates/pactbox-codegen/tests/golden/${file}`, import.meta.url), "utf8"),
        )[1],
      );
    const escrow = rt.defineModule(readDescriptor("escrow.ts"));
    const fungibleV2 = rt.defineInterface(readDescriptor("fungible-v2.ts"));
    const tokenDesc = JSON.stringify({
      name: "my-token",
      namespace: { bound: "app" },
      implements: ["fungible-v2", "app.extra"],
      functions: {},
      pacts: {},
      capabilities: {},
    });
    const myToken = rt.defineModule(tokenDesc);
    assert.ok(typeof myToken.ref.boundRef === "string");

    const boundNet = rt.network("testnet06", { bindings: { app: "n_abc" } });
    const unboundNet = rt.network("testnet06");

    // Explicit resolution resolves both module and bound interfaces in refSpec.
    const resolved = rt.resolveRef(myToken.ref, boundNet);
    assert.deepEqual(resolved, {
      refName: { namespace: "n_abc", name: "my-token" },
      refSpec: [
        { namespace: "n_abc", name: "extra" },
        { namespace: null, name: "fungible-v2" },
      ],
    });
    assert.deepEqual(rt.resolveRef(coin.ref, unboundNet).refName, { namespace: null, name: "coin" });
    assert.throws(() => rt.resolveRef(myToken.ref, unboundNet), rt.ValueError);

    // Lazy resolution in interface.at(...) and capability.
    const ifaceTx = fungibleV2
      .at(myToken.ref)
      .transfer("k:a", "k:b", rt.decimal("1.0"))
      .signer("ab", [fungibleV2.at(myToken.ref).cap.TRANSFER("k:a", "k:b", rt.decimal("1.0"))])
      .meta({ chainId: "0" })
      .build(boundNet);
    const ifacePayload = rt.decodePayload(ifaceTx.cmd);
    assert.equal(ifacePayload.exec.code, '(n_abc.my-token.transfer (read-msg "a0") (read-msg "a1") (read-msg "a2"))');
    assert.equal(ifacePayload.signers[0].caps[0].name, "n_abc.my-token.TRANSFER");

    // Lazy resolution in generated call argument and untyped data.
    const dealTx = escrow
      .openDeal(
        "d1",
        "k:a",
        "k:b",
        rt.decimal("1.0"),
        5n,
        rt.time("2024-01-01T00:00:00Z"),
        { keys: ["ab"], pred: "keys-all" },
        ["t"],
        { ref: myToken.ref },
        myToken.ref,
      )
      .meta({ chainId: "0" })
      .build(boundNet);
    const dealPayload = rt.decodePayload(dealTx.cmd);
    assert.equal(dealPayload.exec.data.a9.refName.namespace, "n_abc");
    assert.equal(dealPayload.exec.data.a9.refName.name, "my-token");
    assert.equal(dealPayload.exec.data.a8.ref.refName.namespace, "n_abc");

    // Missing binding fails cleanly at build time.
    assert.throws(
      () => fungibleV2.at(myToken.ref).getBalance("k:a").meta({ chainId: "0" }).build(unboundNet),
      rt.ValueError,
    );
  });
});

describe("signing", () => {
  const local = rt.network("development", { url: "http://x" });
  const keys = rt.keygen();
  const tx = rt.exec("(+ 1 2)").signer(keys.publicKey).meta({ chainId: "0" }).build(local);

  test("a signature that does not verify names its key", () => {
    const other = rt.keygen();
    const forged = rt.signWithKey(rt.exec("(+ 1 3)").signer(keys.publicKey).meta({ chainId: "0" }).build(local), keys.secretKey);
    assert.throws(
      () => rt.addSignatures(tx, [{ pubKey: keys.publicKey, sig: forged.sigs[0].sig }]),
      (e) => e instanceof rt.SignatureError && e.publicKey === keys.publicKey,
    );
    assert.throws(() => rt.signWithKey(tx, other.secretKey), rt.SignatureError);
  });

  test("quicksign answers are checked before they are kept", () => {
    const request = rt.quicksignRequest([tx]);
    assert.deepEqual(request.commandSigDatas, [{ cmd: tx.cmd, sigs: [{ pubKey: keys.publicKey, sig: null }] }]);
    assert.ok(rt.quicksignRequest([tx], "chainweaver").cmdSigDatas);
    const sig = rt.signWithKey(tx, keys.secretKey).sigs[0].sig;
    const answer = {
      responses: [
        { commandSigData: { cmd: tx.cmd, sigs: [{ pubKey: keys.publicKey, sig }] }, outcome: { result: "success", hash: "ignored" } },
      ],
    };
    const [outcome] = rt.quicksignResponse([tx], answer);
    assert.equal(outcome.status, "signed");
    assert.equal(rt.isSigned(outcome.command), true);
    const changed = { responses: [{ ...answer.responses[0], commandSigData: { cmd: `${tx.cmd} `, sigs: [] } }] };
    assert.throws(() => rt.quicksignResponse([tx], changed), rt.WalletError);
    assert.throws(() => rt.quicksignResponse([tx], { error: { type: "reject" } }), rt.WalletError);
  });

  test("signature data round-trips and combines", () => {
    const yaml = rt.sigData(tx);
    assert.deepEqual(rt.readSigData(yaml), tx);
    const signed = rt.signWithKey(tx, keys.secretKey);
    assert.deepEqual(rt.combineSigs([yaml, rt.sigData(signed)]), signed);
  });
});

describe("the client's transport", () => {
  test("a refusal for rate is retried after the wait the node asks for", async () => {
    const answers = [
      new Response("slow down", { status: 429, headers: { "retry-after": "0" } }),
      new Response('{"hashes":{},"origin":null,"weight":"AAAA","height":7,"instance":"x","id":"y"}', { status: 200 }),
    ];
    const seen = [];
    const client = rt.createClient(rt.network("development", { url: "http://node.example" }), {
      fetch: async (url, init) => {
        seen.push([init.method, url]);
        return answers.shift();
      },
    });
    const cut = await client.cut();
    assert.equal(cut.height, 7);
    assert.deepEqual(seen, [
      ["GET", "http://node.example/chainweb/0.0/development/cut"],
      ["GET", "http://node.example/chainweb/0.0/development/cut"],
    ]);
  });

  test("a refused command keeps the node's text", async () => {
    const client = rt.createClient(rt.network("development", { url: "http://node.example" }), {
      fetch: async () => new Response("Validation failed: bad nonce", { status: 400 }),
    });
    const tx = rt.signWithKey(
      rt.exec("1").signer(SENDER00.public).meta({ chainId: "0" }).build(rt.network("development", { url: "http://x" })),
      SENDER00.secret,
    );
    await assert.rejects(client.send(tx), (e) => e instanceof rt.CommandRefused && e.message === "Validation failed: bad nonce");
  });

  test("a fetch that fails is a NetworkError", async () => {
    const client = rt.createClient(rt.network("development", { url: "http://node.example" }), {
      fetch: async () => {
        throw new TypeError("fetch failed");
      },
    });
    await assert.rejects(client.cut(), rt.NetworkError);
  });

  test("a response body read failure translates to NetworkError", async () => {
    const client = rt.createClient(rt.network("development", { url: "http://node.example" }), {
      fetch: async () => ({
        status: 200,
        headers: new Headers(),
        text: async () => {
          throw new TypeError("body stream aborted");
        },
      }),
    });
    await assert.rejects(client.cut(), rt.NetworkError);
  });

  test("send preserves input order across multiple chains", async () => {
    const localNet = rt.network("development", { url: "http://node.example" });
    const makeSigned = (chainId, code) =>
      rt.signWithKey(
        rt.exec(code).signer(SENDER00.public).meta({ chainId }).build(localNet),
        SENDER00.secret,
      );
    const c1a = makeSigned("1", "(+ 1 1)");
    const c0 = makeSigned("0", "(+ 2 2)");
    const c1b = makeSigned("1", "(+ 3 3)");
    const client = rt.createClient(localNet, {
      fetch: async (_url, init) => {
        const body = JSON.parse(init.body);
        return new Response(JSON.stringify({ requestKeys: body.cmds.map((c) => c.hash) }), { status: 200 });
      },
    });
    const sent = await client.send([c1a, c0, c1b]);
    assert.deepEqual(
      sent.map((d) => [d.chainId, d.requestKey]),
      [
        ["1", c1a.hash],
        ["0", c0.hash],
        ["1", c1b.hash],
      ],
    );
  });

  test("poll, status, and listen retype generated command results via descriptor WeakMap", async () => {
    const localNet = rt.network("development", { url: "http://node.example" });
    const signed = rt.signWithKey(
      coin.getBalance(SENDER00.account).signer(SENDER00.public).meta({ chainId: "0" }).build(localNet),
      SENDER00.secret,
    );
    const rawResult = {
      reqKey: signed.hash,
      txId: 1,
      result: { status: "success", data: { decimal: "42.5" } },
      gas: 100,
      logs: null,
      continuation: null,
      metaData: null,
      events: [],
    };
    const client = rt.createClient(localNet, {
      fetch: async (url) => {
        if (url.endsWith("/send")) {
          return new Response(JSON.stringify({ requestKeys: [signed.hash] }), { status: 200 });
        }
        if (url.endsWith("/poll")) {
          return new Response(JSON.stringify({ [signed.hash]: rawResult }), { status: 200 });
        }
        if (url.endsWith("/listen")) {
          return new Response(JSON.stringify(rawResult), { status: 200 });
        }
        throw new Error(`unexpected url ${url}`);
      },
    });
    const [desc] = await client.send(signed);
    assert.deepEqual(Object.keys(desc).sort(), ["chainId", "networkId", "requestKey"]);

    const statusRes = await client.status([desc]);
    assert.equal(statusRes[desc.requestKey].result.data, "42.5");

    const polledRes = await client.poll([desc]);
    assert.equal(polledRes[desc.requestKey].result.data, "42.5");

    const listenRes = await client.listen(desc);
    assert.equal(listenRes.result.data, "42.5");
  });

  test("waitForSpv polls until ready, respects timeout, honors AbortSignal, and fails fast on ValueError", async () => {
    const localNet = rt.network("development", { url: "http://node.example" });
    const validKey = rt.hash("spv-test");
    let attempts = 0;
    const client = rt.createClient(localNet, {
      fetch: async () => {
        attempts += 1;
        if (attempts < 3) {
          return new Response("SPV target not reachable", { status: 400 });
        }
        return new Response(JSON.stringify("proof-payload"), { status: 200 });
      },
    });
    const desc = { requestKey: validKey, chainId: "0", networkId: "development" };
    const proof = await client.waitForSpv(desc, "1", { intervalMs: 1, timeoutMs: 2_000 });
    assert.equal(proof, "proof-payload");
    assert.equal(attempts, 3);

    // Invalid requestKey fails fast with ValueError instead of waiting for Timeout.
    await assert.rejects(
      client.waitForSpv({ requestKey: "not-a-key", chainId: "0", networkId: "development" }, "1", {
        intervalMs: 100,
        timeoutMs: 5_000,
      }),
      rt.ValueError,
    );

    const slowClient = rt.createClient(localNet, {
      fetch: async () => new Response("SPV target not reachable", { status: 400 }),
    });
    await assert.rejects(
      slowClient.waitForSpv(desc, "1", { intervalMs: 5, timeoutMs: 15 }),
      rt.Timeout,
    );

    const controller = new AbortController();
    controller.abort(new Error("user cancelled"));
    await assert.rejects(
      slowClient.waitForSpv(desc, "1", { intervalMs: 5, timeoutMs: 5_000, signal: controller.signal }),
      /user cancelled/,
    );
  });

  test("estimateGas runs preflight local without sig verification, applies margin and floor, and throws on failure", async () => {
    const localNet = rt.network("development", { url: "http://node.example" });
    const seenUrls = [];
    let nextResponse;
    const client = rt.createClient(localNet, {
      fetch: async (url) => {
        seenUrls.push(url);
        return nextResponse();
      },
    });
    const cmd = rt.exec("(+ 1 2)").meta({ chainId: "0" }).build(localNet);
    const preflightBody = (preflightResult) =>
      new Response(JSON.stringify({ preflightResult, preflightWarnings: [] }), { status: 200 });

    nextResponse = () =>
      preflightBody({
        reqKey: cmd.hash,
        result: { status: "success", data: 3 },
        gas: 400,
        logs: null,
        continuation: null,
        metaData: null,
        events: [],
      });
    assert.equal(await client.estimateGas(cmd), 1500);
    assert.match(seenUrls[0], /preflight=true/);
    assert.match(seenUrls[0], /signatureVerification=false/);

    nextResponse = () =>
      preflightBody({
        reqKey: cmd.hash,
        result: { status: "success", data: 3 },
        gas: 4000,
        logs: null,
        continuation: null,
        metaData: null,
        events: [],
      });
    assert.equal(await client.estimateGas(cmd), 5000);
    assert.equal(await client.estimateGas(cmd, { margin: 1.5 }), 6000);

    nextResponse = () =>
      preflightBody({
        reqKey: cmd.hash,
        result: { status: "failure", error: { type: "EvalError", message: "boom", info: "<toplevel>:1", callStack: [] } },
        gas: 50,
        logs: null,
        continuation: null,
        metaData: null,
        events: [],
      });
    await assert.rejects(client.estimateGas(cmd), (e) => e instanceof rt.PactFailure && e.message === "boom");
  });

  test("createClient honors explicit options.clock for poll deadline", async () => {
    let now = 1_000_000;
    const client = rt.createClient(rt.network("development", { url: "http://node.example" }), {
      clock: () => now,
      fetch: async () => new Response("{}", { status: 200 }),
    });
    await assert.rejects(
      client.poll([{ requestKey: "k1", chainId: "0", networkId: "development" }], {
        deadline: now - 1,
      }),
      rt.Timeout,
    );
  });

  test("onDeployed ignores malformed JSON, unsubscribes cleanly, and propagates callback errors", () => {
    const original = globalThis.EventSource;
    const listeners = new Map();
    let closed = false;
    let openedUrl = null;
    class FakeEventSource {
      constructor(url) {
        openedUrl = url;
      }
      addEventListener(type, fn) {
        listeners.set(type, fn);
      }
      close() {
        closed = true;
      }
    }
    globalThis.EventSource = FakeEventSource;
    try {
      // Non-local network is a no-op.
      const unsubRemote = rt.onDeployed(rt.network("testnet06"), () => {
        throw new Error("should not fire");
      });
      assert.equal(openedUrl, null);
      unsubRemote();

      const seen = [];
      const unsub = rt.onDeployed(rt.network("development", { url: "http://127.0.0.1:8080/" }), (ev) => {
        seen.push(ev);
        if (ev.revision === 99) throw new Error("callback boom");
      });
      assert.equal(openedUrl, "http://127.0.0.1:8080/dev/events");
      const handler = listeners.get("deployed");
      handler({ data: "not-json" });
      assert.equal(seen.length, 0);
      handler({ data: JSON.stringify({ revision: 1, modules: ["m"] }) });
      assert.deepEqual(seen, [{ revision: 1, modules: ["m"] }]);
      assert.throws(() => handler({ data: JSON.stringify({ revision: 99, modules: [] }) }), /callback boom/);
      unsub();
      assert.equal(closed, true);
    } finally {
      globalThis.EventSource = original;
    }
  });
});

const pactBin = process.env.PACT_BIN;
describe("against a local network", { skip: pactBin ? false : "PACT_BIN is not set" }, () => {
  let child;
  let net;

  before(async () => {
    const port = await new Promise((resolve) => {
      const s = createServer();
      s.listen(0, () => {
        const { port } = s.address();
        s.close(() => resolve(port));
      });
    });
    child = spawn(pactBin, ["server", "--chains", "3", "--genesis", "--port", String(port)], { stdio: "ignore" });
    net = rt.network("development", { url: `http://127.0.0.1:${port}` });
    for (let i = 0; ; i++) {
      try {
        if ((await fetch(`${net.url}/info`)).ok) break;
      } catch {
        if (i > 100) throw new Error("pact server did not start");
      }
      await new Promise((r) => setTimeout(r, 100));
    }
  });

  after(() => child?.kill());

  test("a generated read runs through local, its result typed", async () => {
    const client = rt.createClient(net);
    const tx = coin.getBalance(SENDER00.account).meta({ chainId: "0" }).build(net);
    const result = await client.local(tx, { signatureVerification: false });
    assert.equal(result.result.status, "success");
    assert.equal(typeof result.result.data, "string", "a decimal result is Pact's text");
  });

  test("a signed transfer is sent, polled and paid for", async () => {
    const client = rt.createClient(net);
    const receiver = rt.keygen();
    const amount = rt.decimal("1.25");
    const tx = coin
      .transferCreate(SENDER00.account, `k:${receiver.publicKey}`, { keys: [receiver.publicKey], pred: "keys-all" }, amount)
      .signer(SENDER00.public, [coin.cap.TRANSFER(SENDER00.account, `k:${receiver.publicKey}`, amount), coin.cap.GAS()])
      .meta({ chainId: "0", sender: SENDER00.account })
      .build(net);
    const preflight = await client.local(tx, { preflight: true, signatureVerification: false });
    assert.equal(preflight.result.status, "success", JSON.stringify(preflight.result));
    const sent = await client.send(rt.signWithKey(tx, SENDER00.secret));
    const results = await client.poll(sent);
    const result = results[sent[0].requestKey];
    assert.equal(result.result.status, "success", JSON.stringify(result.result));
    assert.deepEqual(coin.event.TRANSFER.match(result.events)[0], [SENDER00.account, `k:${receiver.publicKey}`, "1.25"]);
    const balance = await client.local(coin.getBalance(`k:${receiver.publicKey}`).meta({ chainId: "0" }).build(net));
    assert.equal(balance.result.data, "1.25");
  });

  test("accounts: fund, details, transfer and a cross-chain transfer resumed", async () => {
    const keys = rt.keygen();
    const me = `k:${keys.publicKey}`;
    const sign = signWith(keys.secretKey, SENDER00.secret);
    await assert.rejects(
      rt.accounts(net).fund(me, { chain: "0", amount: rt.decimal("50.0") }),
      (e) => e instanceof rt.SignatureError,
      "the runtime holds no operator key: the caller signs for it",
    );
    const acc = rt.accounts(net, { sign });
    const funded = await acc.fund(me, { chain: "0", amount: rt.decimal("50.0") });
    assert.equal(funded.result.status, "success");
    const found = await acc.details(me, ["0", "1", "2"]);
    assert.equal(found[0].details.balance, "50.0");
    assert.deepEqual(found[0].details.guard, { pred: "keys-all", keys: [keys.publicKey] });
    assert.equal(found[1].details, null);

    const other = rt.keygen();
    const paid = await acc.transfer({ from: me, publicKey: keys.publicKey, to: `k:${other.publicKey}`, amount: rt.decimal("2.5"), chain: "0", toGuard: { keys: [other.publicKey], pred: "keys-all" } });
    assert.equal(paid.result.status, "success");
    await assert.rejects(
      acc.transfer({ from: me, publicKey: keys.publicKey, to: `k:${other.publicKey}`, amount: rt.decimal("5000.0"), chain: "0" }),
      (e) => e instanceof rt.PactFailure && e.result.result.status === "failure",
    );

    const controller = new AbortController();
    let saved;
    const interrupted = rt.accounts(net, { sign, signal: controller.signal });
    await assert.rejects(
      interrupted.transfer({
        from: me,
        publicKey: keys.publicKey,
        to: me,
        amount: rt.decimal("10.0"),
        chain: "0",
        toChain: "2",
        onState: (state) => {
          if (state.start && !saved) {
            saved = state;
            controller.abort(new Error("stopped"));
          }
        },
      }),
    );
    assert.ok(saved?.start, "the first step was sent before the stop");
    const states = [];
    const done = await acc.resume(saved, { onState: (s) => states.push(s) });
    assert.equal(done.start.result.status, "success");
    assert.equal(done.finish.result.status, "success");
    assert.ok(states.at(-1).finish, "the continuation's request key is reported");
    const after = await acc.details(me, ["2"]);
    assert.equal(after[0].details.balance, "10.0");
  });
});

import type { TestNode } from "@barqjs/arc-workbench";
import * as WasmRuntime from "@pact-toolbox/wasm";

import type { DevAccount, Files } from "./protocol.ts";
import { uriOf } from "./workspace.ts";
import { bundleTsTest } from "../preview/bundler.ts";

const TS_TEST_RE = /\.(test|spec)\.(ts|tsx|js|mjs)$/;

/** Returns `true` for TypeScript/JavaScript test files (`*.test.ts`, `*.spec.ts`, etc.). */
export function isTsTest(path: string): boolean {
  return TS_TEST_RE.test(path);
}

export interface DiscoveredTsTest {
  readonly name: string;
  readonly line: number;
}

/**
 * Lightweight static discovery of `test("...", ...)` / `it("...", ...)` calls
 * with 1-based line numbers so the Test Explorer lists TypeScript tests before
 * they run and jumps cleanly to source lines.
 */
export function discoverTsTests(source: string): readonly DiscoveredTsTest[] {
  const out: DiscoveredTsTest[] = [];
  const lines = source.split("\n");
  const callRe = /\b(?:test|it)(?:\.(?:only|skip|concurrent))?\(\s*(["'`])((?:\\.|(?!\1).)+)\1/;
  for (let i = 0; i < lines.length; i++) {
    const match = callRe.exec(lines[i] ?? "");
    if (match && match[2]) {
      out.push({ name: match[2], line: i + 1 });
    }
  }
  return out;
}

/** Builds a queued `TestNode` tree for a TypeScript test file from static discovery. */
export function discoveredTsTestNode(path: string, source: string): TestNode {
  const uri = uriOf(path);
  const cases = discoverTsTests(source);
  return {
    id: path,
    name: path,
    status: "queued",
    location: { uri, line: 1 },
    children: cases.map((c, idx) => ({
      id: `${path}#${String(idx)}`,
      name: c.name,
      status: "queued",
      location: { uri, line: c.line },
    })),
  };
}

export interface TsTestEnv {
  readonly projectName: string;
  readonly networkId: string;
  readonly namespace: string | null;
  readonly accounts: readonly DevAccount[];
  readonly bridge: {
    localRaw(chain: number, body: string, preflight: boolean, skipSignatures: boolean): Promise<Record<string, unknown>>;
    sendRaw(chain: number, body: string): Promise<Record<string, unknown>>;
    poll(chain: number, keys: string[]): Promise<Record<string, unknown>>;
  };
  readonly onChainMutated?: () => void;
}

interface PactCommandResultLike {
  readonly result?: {
    readonly status?: string;
    readonly data?: unknown;
    readonly error?: { readonly message?: string };
  };
  readonly events?: readonly { readonly name?: string; readonly module?: { readonly name?: string; readonly namespace?: string | null }; readonly params?: readonly unknown[] }[];
}

function deepEqual(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (typeof a !== typeof b || a === null || b === null || typeof a !== "object") return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((v, i) => deepEqual(v, b[i]));
  }
  const ka = Object.keys(a as Record<string, unknown>);
  const kb = Object.keys(b as Record<string, unknown>);
  if (ka.length !== kb.length) return false;
  return ka.every((k) =>
    Object.prototype.hasOwnProperty.call(b, k) &&
    deepEqual((a as Record<string, unknown>)[k], (b as Record<string, unknown>)[k]),
  );
}

interface ExpectMatchers {
  toBe(expected: unknown): void;
  toEqual(expected: unknown): void;
  toStrictEqual(expected: unknown): void;
  toBeTruthy(): void;
  toBeFalsy(): void;
  toBeNull(): void;
  toBeUndefined(): void;
  toBeDefined(): void;
  toContain(item: unknown): void;
  toMatch(pattern: string | RegExp): void;
  toBeGreaterThan(n: number): void;
  toBeLessThan(n: number): void;
  toThrow(expected?: string | RegExp): void;
  toSucceed(expectedData?: unknown): void;
  toFail(expectedMessage?: string | RegExp): void;
  toEmit(eventName: string, expectedParams?: readonly unknown[]): void;
  readonly not: ExpectMatchers;
}

function createExpect(actual: unknown, negated = false): ExpectMatchers {
  const check = (pass: boolean, message: string): void => {
    const ok = negated ? !pass : pass;
    if (!ok) throw new Error(message);
  };
  const matchers = {
    toBe(expected: unknown) {
      check(Object.is(actual, expected), `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to be ${JSON.stringify(expected)}`);
    },
    toEqual(expected: unknown) {
      check(deepEqual(actual, expected), `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to equal ${JSON.stringify(expected)}`);
    },
    toStrictEqual(expected: unknown) {
      check(deepEqual(actual, expected), `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to strictly equal ${JSON.stringify(expected)}`);
    },
    toBeTruthy() {
      check(Boolean(actual), `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to be truthy`);
    },
    toBeFalsy() {
      check(!actual, `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to be falsy`);
    },
    toBeNull() {
      check(actual === null, `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to be null`);
    },
    toBeUndefined() {
      check(actual === undefined, `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to be undefined`);
    },
    toBeDefined() {
      check(actual !== undefined, `Expected value ${negated ? "not " : ""}to be defined`);
    },
    toContain(item: unknown) {
      const ok =
        typeof actual === "string"
          ? actual.includes(String(item))
          : Array.isArray(actual)
            ? actual.includes(item)
            : false;
      check(ok, `Expected ${JSON.stringify(actual)} ${negated ? "not " : ""}to contain ${JSON.stringify(item)}`);
    },
    toMatch(pattern: string | RegExp) {
      const str = String(actual);
      const ok = typeof pattern === "string" ? str.includes(pattern) : pattern.test(str);
      check(ok, `Expected ${JSON.stringify(str)} ${negated ? "not " : ""}to match ${String(pattern)}`);
    },
    toBeGreaterThan(n: number) {
      check(Number(actual) > n, `Expected ${String(actual)} ${negated ? "not " : ""}to be > ${String(n)}`);
    },
    toBeLessThan(n: number) {
      check(Number(actual) < n, `Expected ${String(actual)} ${negated ? "not " : ""}to be < ${String(n)}`);
    },
    toThrow(expected?: string | RegExp) {
      let threw = false;
      let errMsg = "";
      try {
        if (typeof actual === "function") (actual as () => void)();
      } catch (e) {
        threw = true;
        errMsg = e instanceof Error ? e.message : String(e);
      }
      const matches =
        threw &&
        (expected === undefined ||
          (typeof expected === "string" ? errMsg.includes(expected) : expected.test(errMsg)));
      check(matches, `Expected function ${negated ? "not " : ""}to throw${expected ? ` matching ${String(expected)}` : ""}`);
    },
    toSucceed(expectedData?: unknown) {
      const res = actual as PactCommandResultLike | undefined;
      const status = res?.result?.status;
      if (status !== "success") {
        const msg = res?.result?.error?.message ?? JSON.stringify(actual);
        check(false, `Expected Pact command to succeed, but failed: ${msg}`);
        return;
      }
      if (expectedData !== undefined) {
        check(
          deepEqual(res?.result?.data, expectedData),
          `Expected Pact result data ${JSON.stringify(res?.result?.data)} to equal ${JSON.stringify(expectedData)}`,
        );
      } else {
        check(true, "Expected Pact command not to succeed");
      }
    },
    toFail(expectedMessage?: string | RegExp) {
      const res = actual as PactCommandResultLike | undefined;
      const status = res?.result?.status;
      const msg = res?.result?.error?.message ?? "";
      const failed = status === "failure";
      const matches =
        failed &&
        (expectedMessage === undefined ||
          (typeof expectedMessage === "string" ? msg.includes(expectedMessage) : expectedMessage.test(msg)));
      check(
        matches,
        failed
          ? `Expected failure message ${JSON.stringify(msg)} to match ${String(expectedMessage)}`
          : `Expected Pact command to fail, but succeeded with ${JSON.stringify(res?.result?.data)}`,
      );
    },
    toEmit(eventName: string, expectedParams?: readonly unknown[]) {
      const res = actual as PactCommandResultLike | undefined;
      const events = res?.events ?? [];
      const found = events.some((ev) => {
        const full = ev.module?.name
          ? `${ev.module.namespace ? `${ev.module.namespace}.` : ""}${ev.module.name}.${ev.name ?? ""}`
          : (ev.name ?? "");
        const nameOk = ev.name === eventName || full === eventName || full.endsWith(`.${eventName}`);
        if (!nameOk) return false;
        return expectedParams === undefined || deepEqual(ev.params, expectedParams);
      });
      check(found, `Expected Pact command ${negated ? "not " : ""}to emit event "${eventName}"`);
    },
  };
  return {
    ...matchers,
    get not() {
      return createExpect(actual, !negated);
    },
  };
}

const TEST_ORIGIN = "https://playground.local";

function makeTestFetch(env: TsTestEnv): WasmRuntime.Fetch {
  return async (url: string, init: RequestInit): Promise<Response> => {
    const parsed = new URL(url, TEST_ORIGIN);
    const match = /\/chainweb\/0\.0\/[^/]+\/chain\/(\d+)\/pact\/api\/v1\/(local|send|poll|listen)$/.exec(
      parsed.pathname,
    );
    if (!match) return fetch(url, init);
    const chain = Number(match[1]);
    const endpoint = match[2]!;
    const bodyText = typeof init.body === "string" ? init.body : "";
    try {
      let data: Record<string, unknown>;
      if (endpoint === "local") {
        const preflight = parsed.searchParams.get("preflight") !== "false";
        const skipSigs = parsed.searchParams.get("signatureVerification") === "false";
        data = await env.bridge.localRaw(chain, bodyText, preflight, skipSigs);
      } else if (endpoint === "send") {
        data = await env.bridge.sendRaw(chain, bodyText);
        env.onChainMutated?.();
      } else if (endpoint === "poll") {
        const req = JSON.parse(bodyText || "{}") as { requestKeys?: string[] };
        data = await env.bridge.poll(chain, req.requestKeys ?? []);
      } else {
        const req = JSON.parse(bodyText || "{}") as { listen?: string };
        const key = req.listen ?? "";
        const polled = await env.bridge.poll(chain, key ? [key] : []);
        data = (key ? (polled[key] as Record<string, unknown> | undefined) : undefined) ?? {
          error: "request key not found",
        };
      }
      if ("error" in data && typeof data.error === "string") {
        return new Response(data.error, { status: 400, headers: { "content-type": "text/plain" } });
      }
      return new Response(JSON.stringify(data), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    } catch (err) {
      return new Response(err instanceof Error ? err.message : String(err), {
        status: 500,
        headers: { "content-type": "text/plain" },
      });
    }
  };
}

/**
 * Compiles and runs a TypeScript test file (`*.test.ts` / `*.spec.ts`) in the
 * browser against the Playground's live Chainweb devnet and returns a
 * `TestNode` ready for the Test Explorer.
 */
export async function runTsTestFile(
  path: string,
  files: Files,
  env: TsTestEnv,
  onlyTestName?: string,
): Promise<TestNode> {
  const uri = uriOf(path);
  const source = files[path] ?? "";
  const discovered = discoverTsTests(source);
  const lineByName = new Map(discovered.map((d) => [d.name, d.line]));

  const bundled = await bundleTsTest(files, path);
  if (!bundled.ok) {
    return {
      id: path,
      name: path,
      status: "failed",
      location: { uri, line: 1 },
      children: [
        {
          id: `${path}#bundle-error`,
          name: "compile error",
          status: "failed",
          failure: { message: bundled.error, location: { uri, line: 1 } },
          location: { uri, line: 1 },
        },
      ],
    };
  }

  interface RegisteredCase {
    readonly name: string;
    readonly fn: (fixtures: Record<string, unknown>) => unknown | Promise<unknown>;
    readonly skip?: boolean;
    readonly only?: boolean;
  }

  const cases: RegisteredCase[] = [];
  const beforeAlls: (() => unknown | Promise<unknown>)[] = [];
  const afterAlls: (() => unknown | Promise<unknown>)[] = [];
  const beforeEachs: (() => unknown | Promise<unknown>)[] = [];
  const afterEachs: (() => unknown | Promise<unknown>)[] = [];
  const suiteStack: string[] = [];

  const registerTest = (
    name: string,
    fn: (fixtures: Record<string, unknown>) => unknown | Promise<unknown>,
    skip = false,
    only = false,
  ) => {
    const fullName = suiteStack.length > 0 ? `${suiteStack.join(" › ")} › ${name}` : name;
    cases.push({ name: fullName, fn, skip, only });
  };

  const testFn = Object.assign(
    (name: string, fn: (fixtures: Record<string, unknown>) => unknown | Promise<unknown>) =>
      registerTest(name, fn, false, false),
    {
      skip: (name: string, fn: (fixtures: Record<string, unknown>) => unknown | Promise<unknown>) =>
        registerTest(name, fn, true, false),
      only: (name: string, fn: (fixtures: Record<string, unknown>) => unknown | Promise<unknown>) =>
        registerTest(name, fn, false, true),
    },
  );

  const describeFn = (name: string, fn: () => void) => {
    suiteStack.push(name);
    try {
      fn();
    } finally {
      suiteStack.pop();
    }
  };

  const g = globalThis as Record<string, unknown>;
  const prevHarness = g.__PACT_TS_TEST_HARNESS__;
  const prevRuntime = g.__PACT_TS_TEST_RUNTIME__;

  const testFetch = makeTestFetch(env);
  const patchedRuntime = {
    ...WasmRuntime,
    createClient(net: WasmRuntime.Network, opts?: Parameters<typeof WasmRuntime.createClient>[1]) {
      return WasmRuntime.createClient(net, { ...opts, fetch: opts?.fetch ?? testFetch });
    },
  };

  g.__PACT_TS_TEST_HARNESS__ = {
    describe: describeFn,
    test: testFn,
    it: testFn,
    expect: (val: unknown) => createExpect(val),
    beforeAll: (fn: () => unknown | Promise<unknown>) => beforeAlls.push(fn),
    afterAll: (fn: () => unknown | Promise<unknown>) => afterAlls.push(fn),
    beforeEach: (fn: () => unknown | Promise<unknown>) => beforeEachs.push(fn),
    afterEach: (fn: () => unknown | Promise<unknown>) => afterEachs.push(fn),
  };
  g.__PACT_TS_TEST_RUNTIME__ = patchedRuntime;

  const blobUrl = URL.createObjectURL(new Blob([bundled.js], { type: "text/javascript" }));
  try {
    await import(/* @vite-ignore */ blobUrl);

    const bindings: Record<string, string> = {};
    if (env.namespace) bindings[env.projectName] = env.namespace;
    const net = WasmRuntime.network(env.networkId, {
      url: TEST_ORIGIN,
      bindings,
      local: true,
    });
    const client = patchedRuntime.createClient(net);
    const accountsRecord: Record<
      string,
      {
        readonly name: string;
        readonly account: string;
        readonly publicKey: string;
        readonly secretKey: string;
        readonly sign: (tx: WasmRuntime.UnsignedCommand) => WasmRuntime.UnsignedCommand;
      }
    > = {};
    for (const a of env.accounts) {
      accountsRecord[a.name] = {
        name: a.name,
        account: a.account,
        publicKey: a.public,
        secretKey: a.secret,
        sign: (tx: WasmRuntime.UnsignedCommand) => WasmRuntime.signWithKey(tx, a.secret),
      };
    }

    const fixtures = { network: net, client, accounts: accountsRecord };

    for (const hook of beforeAlls) await hook();

    const hasOnly = onlyTestName === undefined && cases.some((c) => c.only);
    const children: TestNode[] = [];
    for (let i = 0; i < cases.length; i++) {
      const c = cases[i]!;
      const line = lineByName.get(c.name) ?? discovered[i]?.line ?? 1;
      const location = { uri, line };
      if ((onlyTestName !== undefined && c.name !== onlyTestName) || (hasOnly && !c.only)) {
        children.push({
          id: `${path}#${String(i)}`,
          name: c.name,
          status: "skipped",
          location,
        });
        continue;
      }
      if (c.skip) {
        children.push({
          id: `${path}#${String(i)}`,
          name: c.name,
          status: "skipped",
          location,
        });
        continue;
      }
      const start = performance.now();
      try {
        for (const hook of beforeEachs) await hook();
        await c.fn(fixtures);
        for (const hook of afterEachs) await hook();
        children.push({
          id: `${path}#${String(i)}`,
          name: c.name,
          status: "passed",
          duration: Math.round(performance.now() - start),
          location,
        });
      } catch (err) {
        const message = err instanceof Error ? err.message : String(err);
        children.push({
          id: `${path}#${String(i)}`,
          name: c.name,
          status: "failed",
          duration: Math.round(performance.now() - start),
          failure: { message, location },
          location,
        });
      }
    }

    for (const hook of afterAlls) await hook();

    const anyFailed = children.some((ch) => ch.status === "failed");
    const anyPassed = children.some((ch) => ch.status === "passed");
    return {
      id: path,
      name: path,
      status: anyFailed ? "failed" : anyPassed ? "passed" : "queued",
      location: { uri, line: 1 },
      children,
    };
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    return {
      id: path,
      name: path,
      status: "failed",
      location: { uri, line: 1 },
      children: [
        {
          id: `${path}#runtime-error`,
          name: "test suite error",
          status: "failed",
          failure: { message, location: { uri, line: 1 } },
          location: { uri, line: 1 },
        },
      ],
    };
  } finally {
    URL.revokeObjectURL(blobUrl);
    g.__PACT_TS_TEST_HARNESS__ = prevHarness;
    g.__PACT_TS_TEST_RUNTIME__ = prevRuntime;
  }
}

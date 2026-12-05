import type { HostHandle } from "@pact-toolbox/test";

export type IsolationMode = "test" | "file" | "none";

export interface PactToolboxOptions {
  /**
   * The `pact.toml` network the tests run on: `[test] network`, else the
   * first local network. `pact test --network` overrides it.
   */
  readonly network?: string;
  /**
   * A running devnet serving that local network, which the tests deploy
   * to and share, one file at a time: `[test] node` otherwise. `pact test
   * --node` overrides it.
   */
  readonly node?: string;
  /** Default state isolation across tests: `"test"` (default), `"file"`, or `"none"`. */
  readonly isolation?: IsolationMode;
  /** Override the chain graph a local network is forked with (`"1"`, `"2"`, `"3"`, `"10"`, `"20"`, `"pair"`, etc.). */
  readonly chains?: string;
  /** Directory at or inside the Pact project; defaults to Vite's project root. */
  readonly root?: string;
  /** Home namespace key in `network.bindings` (default `"home"`). */
  readonly homeNamespace?: string;
}

export interface PactToolboxProvided {
  readonly handle: HostHandle;
  readonly isolation: IsolationMode;
  readonly homeNamespace?: string;
  /** Why the last redeploy in watch mode failed; every file fails with it until one succeeds. */
  readonly redeployError?: string;
}

export const OPTIONS_ENV = "PACT_TOOLBOX_VITEST_OPTIONS";
export const HOST_REGISTRY_KEY = Symbol.for("@pact-toolbox/vitest/activeHost");

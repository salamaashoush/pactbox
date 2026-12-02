import type { HostHandle } from "@pact-toolbox/test";

export type IsolationMode = "test" | "file" | "none";

export interface PactToolboxOptions {
  /** Local network name from `pact.toml`; defaults to the first local network. */
  readonly network?: string;
  /** Default state isolation across tests: `"test"` (default), `"file"`, or `"none"`. */
  readonly isolation?: IsolationMode;
  /** Override the chain graph for test runs (`"1"`, `"2"`, `"3"`, `"10"`, `"20"`, `"pair"`, etc.). */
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
}

export const OPTIONS_ENV = "PACT_TOOLBOX_VITEST_OPTIONS";
export const HOST_REGISTRY_KEY = Symbol.for("@pact-toolbox/vitest/activeHost");

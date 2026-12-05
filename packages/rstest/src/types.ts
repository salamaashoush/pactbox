import type { HostHandle } from "@pact-toolbox/test";

export type IsolationMode = "test" | "file" | "none";

export interface PactToolboxRstestOptions {
  /**
   * The `pact.toml` network the tests run on: `[test] network`, else the
   * first local network. `pact test --network` overrides it.
   */
  readonly network?: string;
  /**
   * A running node serving that local network: `[test] node` otherwise.
   * `pact test --node` overrides it. The tests deploy to a `pact devnet`
   * and share it, one file at a time; a node without its `/dev/*` routes
   * is the remote network its `/info` describes.
   */
  readonly node?: string;
  /** Default state isolation across tests: `"test"` (default), `"file"`, or `"none"`. */
  readonly isolation?: IsolationMode;
  /** Override the chain graph a local network is forked with (`"1"`, `"2"`, `"3"`, `"10"`, `"20"`, `"pair"`, etc.). */
  readonly chains?: string;
  /** Directory at or inside the Pact project; defaults to `process.cwd()`. */
  readonly root?: string;
  /** Home namespace key in `network.bindings` (default `"home"`). */
  readonly homeNamespace?: string;
}

export interface PactToolboxHostEnv {
  readonly handle: HostHandle;
  readonly isolation: IsolationMode;
  readonly homeNamespace?: string;
}

export const OPTIONS_ENV = "PACT_TOOLBOX_RSTEST_OPTIONS";
/** Rstest's `reporters` as JSON, which `pact test` sets for the JSON report it reads. */
export const REPORTERS_ENV = "PACT_TOOLBOX_RSTEST_REPORTERS";
export const HOST_ENV = "PACT_TOOLBOX_HOST";

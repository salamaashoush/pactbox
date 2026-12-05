import type { ScaffoldOptions } from "./protocol.ts";

/** A project `pact new` writes, as the playground offers it. */
export interface PactTemplate {
  readonly id: string;
  readonly label: string;
  readonly description: string;
  readonly options: ScaffoldOptions;
}

export const PROJECT_TEMPLATES: readonly PactTemplate[] = [
  {
    id: "react-vite",
    label: "React + Vite",
    description: "Todo list: Pact 5 module with owner guards and events, typed TS client, React 19 UI and Vitest tests. Previewed live.",
    options: { kind: "app", framework: "react", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "react-rsbuild",
    label: "React + Rsbuild",
    description: "Todo list: Pact 5 module, typed TS client and React 19 UI on Rsbuild, with Rstest tests. Previewed live.",
    options: { kind: "app", framework: "react", bundler: "rsbuild", testRunner: "rstest" },
  },
  {
    id: "next",
    label: "Next.js App Router",
    description: "Todo list: Pact 5 module, typed TS client and a Next.js 15 client page with the Dev Wallet overlay, with Vitest tests.",
    options: { kind: "app", framework: "next", testRunner: "vitest" },
  },
  {
    id: "vanilla-vite",
    label: "Vanilla TypeScript",
    description: "Todo list: Pact 5 module and a zero-framework TypeScript UI on @pact-toolbox/wasm and WalletRegistry, with Vitest tests. Previewed live.",
    options: { kind: "app", framework: "vanilla", bundler: "vite", testRunner: "vitest" },
  },
  {
    id: "contracts",
    label: "Pact 5 Contracts",
    description: "Todo list as a Pact 5 module alone: pact.toml, the module and its .repl suite.",
    options: { kind: "contracts" },
  },
];

/** The file a new project opens on: its app's page, else its first script. */
export function entryOf(paths: readonly string[]): string | undefined {
  return (
    ["src/App.tsx", "src/app/page.tsx", "src/main.ts"].find((one) => paths.includes(one)) ??
    paths.find((one) => one.endsWith(".repl")) ??
    paths[0]
  );
}

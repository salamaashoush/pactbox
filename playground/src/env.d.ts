/// <reference types="vite/client" />

declare module "react" {
  const React: Record<string, unknown>;
  export = React;
}

declare module "react-dom" {
  const ReactDOM: Record<string, unknown>;
  export = ReactDOM;
}

declare module "react-dom/client" {
  export function createRoot(container: Element | DocumentFragment): {
    render(node: unknown): void;
    unmount(): void;
  };
  export function hydrateRoot(container: Element | Document, initialChildren: unknown): {
    render(node: unknown): void;
    unmount(): void;
  };
  const client: Record<string, unknown>;
  export default client;
}

declare module "react/jsx-runtime" {
  export const Fragment: unknown;
  export function jsx(type: unknown, props: unknown, key?: unknown): unknown;
  export function jsxs(type: unknown, props: unknown, key?: unknown): unknown;
}

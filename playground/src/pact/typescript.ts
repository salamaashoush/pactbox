/**
 * Built-in Monaco language services (TypeScript, JavaScript, JSON, CSS, HTML),
 * backed by `@barqjs/arc-monaco`'s incremental `createTypeScriptService`.
 *
 * Supplies Vite-bundled Monaco worker entrypoints, starter-project ambient
 * declarations (`vitest`, `@vitejs/plugin-react`, `@rsbuild/*`, `next/*`), and
 * workspace `@pactbox/*` + React + Vite `.d.ts` libraries while exposing
 * `addDeclarations()` so unpacked npm `.d.ts` + `@types/*` files from
 * `@barqjs/arc-playground` flow directly into Monaco IntelliSense.
 */
import { type TypeScriptService, createTypeScriptService } from "@barqjs/arc-monaco";
import type { VirtualFs } from "@barqjs/arc-workbench";
import * as monaco from "monaco-editor";

import { ROOT_URI } from "./workspace.ts";

// Each `new Worker(new URL(…, import.meta.url))` is written literally so Vite
// emits dedicated worker bundles rather than plain asset URLs.
function workerFor(label: string): Worker {
  switch (label) {
    case "typescript":
    case "javascript":
      return new Worker(new URL("../worker/typescript.worker.ts", import.meta.url), { type: "module" });
    case "json":
      return new Worker(new URL("../worker/json.worker.ts", import.meta.url), { type: "module" });
    case "css":
    case "scss":
    case "less":
      return new Worker(new URL("../worker/css.worker.ts", import.meta.url), { type: "module" });
    case "html":
    case "handlebars":
    case "razor":
      return new Worker(new URL("../worker/html.worker.ts", import.meta.url), { type: "module" });
    default:
      return new Worker(new URL("../worker/editor.worker.ts", import.meta.url), { type: "module" });
  }
}

/** Ambient test and framework declarations used by starter projects. */
const AMBIENT_DECLARATIONS = `
declare module "vitest" {
  export function describe(name: string, fn: () => void): void;
  export function it(name: string, fn: (ctx: any) => void | Promise<void>): void;
  export function test(name: string, fn: (ctx: any) => void | Promise<void>): void;
  export function expect(value: any): any;
  export function beforeAll(fn: () => void | Promise<void>): void;
  export function afterAll(fn: () => void | Promise<void>): void;
  export function beforeEach(fn: () => void | Promise<void>): void;
  export function afterEach(fn: () => void | Promise<void>): void;
}
declare module "vitest/config" {
  export function defineConfig(config: any): any;
}
declare module "@vitejs/plugin-react" {
  export default function react(options?: any): any;
}
declare module "@rsbuild/core" {
  export function defineConfig(config: any): any;
}
declare module "@rsbuild/plugin-react" {
  export function pluginReact(options?: any): any;
}
declare module "@rstest/core" {
  export function defineConfig(config: any): any;
  export function describe(name: string, fn: () => void): void;
  export function it(name: string, fn: (ctx: any) => void | Promise<void>): void;
  export function test(name: string, fn: (ctx: any) => void | Promise<void>): void;
  export function expect(value: any): any;
}
declare module "next" {
  export interface Metadata {
    title?: string | { default?: string; template?: string };
    description?: string;
    [key: string]: unknown;
  }
  export interface NextConfig {
    [key: string]: unknown;
  }
}
declare module "next/link" {
  import type { AnchorHTMLAttributes, ReactNode } from "react";
  export interface LinkProps extends AnchorHTMLAttributes<HTMLAnchorElement> {
    href: string;
    children?: ReactNode;
  }
  export default function Link(props: LinkProps): ReactNode;
}
declare module "next/navigation" {
  export function usePathname(): string;
  export function useSearchParams(): URLSearchParams;
  export function useRouter(): {
    push(href: string): void;
    replace(href: string): void;
    back(): void;
    refresh(): void;
  };
  export function redirect(url: string): never;
}
declare module "next/image" {
  import type { ImgHTMLAttributes, ReactNode } from "react";
  export interface ImageProps extends ImgHTMLAttributes<HTMLImageElement> {
    src: string;
    alt: string;
    width?: number | string;
    height?: number | string;
    fill?: boolean;
    priority?: boolean;
  }
  export default function Image(props: ImageProps): ReactNode;
}
`;

/**
 * Serves TypeScript, JavaScript, and JSON language intelligence over `fs`
 * using `@barqjs/arc-monaco`'s incremental TypeScript service.
 */
export function serveTypeScript(fs: VirtualFs): TypeScriptService {
  const service = createTypeScriptService({
    monaco,
    fs,
    rootUri: ROOT_URI,
    workerFor,
    ambientDeclarations: {
      "node_modules/@pactbox/playground-ambient.d.ts": AMBIENT_DECLARATIONS,
    },
    onlyVisible: false,
  });

  let disposed = false;
  void import("virtual:pactbox/type-libs").then(({ default: libs }) => {
    if (!disposed) service.addDeclarations(libs);
  });

  return {
    addDeclarations: (decls) => {
      if (!disposed) service.addDeclarations(decls);
    },
    sync: () => {
      if (!disposed) service.sync();
    },
    dispose: () => {
      disposed = true;
      service.dispose();
    },
  };
}

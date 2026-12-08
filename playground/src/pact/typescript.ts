/**
 * Built-in Monaco language services (TypeScript, JavaScript, JSON, CSS, HTML):
 * registers Monaco's real language workers via `self.MonacoEnvironment` before
 * any editor mounts, syncs `tsconfig.json` compiler options, loads all
 * `@pactbox/*`, React, and Vite `.d.ts` declarations under
 * `file:///workspace/node_modules/...`, and mirrors non-open workspace code
 * files so cross-file IntelliSense, hover, diagnostics, go-to-definition, and
 * references work across the whole project.
 */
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

self.MonacoEnvironment = {
  getWorker: (_id: string, label: string) => workerFor(label),
};

const ts = monaco.typescript;

/** Virtual modules and ambient test globals used by starter projects. */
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

function compilerOptions(tsconfig: string | undefined): monaco.typescript.CompilerOptions {
  const defaults: monaco.typescript.CompilerOptions = {
    target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.ESNext,
    // TypeScript's `bundler` moduleResolution (enum value 100).
    moduleResolution: 100 as monaco.typescript.ModuleResolutionKind,
    jsx: ts.JsxEmit.ReactJSX,
    strict: true,
    skipLibCheck: true,
    allowImportingTsExtensions: true,
    allowSyntheticDefaultImports: true,
    esModuleInterop: true,
    resolveJsonModule: true,
    isolatedModules: true,
    noEmit: true,
    baseUrl: ROOT_URI,
  };
  let given: Record<string, unknown> = {};
  try {
    // Strip line comments so JSONC tsconfig files parse cleanly.
    const cleaned = (tsconfig ?? "{}").replace(/^\s*\/\/.*$/gm, "");
    given = (JSON.parse(cleaned) as { compilerOptions?: Record<string, unknown> }).compilerOptions ?? {};
  } catch {
    return defaults;
  }
  const out: monaco.typescript.CompilerOptions = { ...defaults };
  for (const [key, value] of Object.entries(given)) {
    if (key === "target" || key === "module" || key === "moduleResolution" || key === "jsx" || key === "lib") {
      continue;
    }
    out[key] = value as monaco.typescript.CompilerOptions[string];
  }
  const jsxMap: Record<string, monaco.typescript.JsxEmit> = {
    preserve: ts.JsxEmit.Preserve,
    react: ts.JsxEmit.React,
    "react-jsx": ts.JsxEmit.ReactJSX,
    "react-jsxdev": ts.JsxEmit.ReactJSXDev,
    "react-native": ts.JsxEmit.ReactNative,
  };
  if (typeof given.jsx === "string") {
    const mapped = jsxMap[given.jsx.toLowerCase()];
    if (mapped !== undefined) out.jsx = mapped;
  }
  const resMap: Record<string, number> = {
    classic: 1,
    node: 2,
    node10: 2,
    node16: 3,
    nodenext: 99,
    bundler: 100,
  };
  if (typeof given.moduleResolution === "string") {
    const mapped = resMap[given.moduleResolution.toLowerCase()];
    if (mapped !== undefined) out.moduleResolution = mapped as monaco.typescript.ModuleResolutionKind;
  }
  if (Array.isArray(given.lib)) {
    out.lib = given.lib.map((entry) => `lib.${String(entry).toLowerCase()}.d.ts`);
  }
  out.baseUrl = ROOT_URI;
  return out;
}

function isScript(path: string): boolean {
  return /\.(?:ts|tsx|mts|cts|js|jsx|mjs|cjs)$/.test(path);
}

/**
 * Serves TypeScript, JavaScript, and JSON language intelligence over `fs`
 * until the returned cleanup function is called.
 */
export function serveTypeScript(fs: VirtualFs): () => void {
  let declarations: Readonly<Record<string, string>> = {};
  let timer: ReturnType<typeof setTimeout> | undefined;
  let stopped = false;
  let givenOptions = "";
  let givenLibs = "";

  // Allow comments and trailing commas in tsconfig.json; validate package.json & JSON files.
  monaco.json.jsonDefaults.setDiagnosticsOptions({
    validate: true,
    allowComments: true,
    trailingCommas: "ignore",
    schemas: [],
  });

  function isOpen(path: string): boolean {
    return monaco.editor.getModel(monaco.Uri.parse(`${ROOT_URI}${path}`)) !== null;
  }

  function sync(): void {
    if (stopped) return;
    const tsconfig = fs.read("tsconfig.json");
    const options = compilerOptions(tsconfig);
    const optionsKey = JSON.stringify(options);
    if (optionsKey !== givenOptions) {
      givenOptions = optionsKey;
      ts.typescriptDefaults.setCompilerOptions(options);
      ts.javascriptDefaults.setCompilerOptions({ ...options, allowJs: true, checkJs: false });
    }

    const libs: { content: string; filePath: string }[] = [
      { content: AMBIENT_DECLARATIONS, filePath: `${ROOT_URI}node_modules/@pactbox/playground-ambient.d.ts` },
    ];
    for (const [path, content] of Object.entries(declarations)) {
      if (!fs.exists(path)) {
        libs.push({ content, filePath: `${ROOT_URI}${path}` });
      }
    }
    // Mirror non-open workspace code files so cross-file imports resolve even
    // before the imported tab is opened; open tabs use their live Monaco model.
    for (const path of fs.files()) {
      if ((!isScript(path) && path !== "package.json") || isOpen(path)) continue;
      const content = fs.read(path);
      if (content !== undefined) {
        libs.push({ content, filePath: `${ROOT_URI}${path}` });
      }
    }
    const libsKey = libs.map((lib) => `${lib.filePath}\0${lib.content}`).join("\0");
    if (libsKey !== givenLibs) {
      givenLibs = libsKey;
      ts.typescriptDefaults.setExtraLibs(libs);
      ts.javascriptDefaults.setExtraLibs(libs);
    }
  }

  function schedule(): void {
    if (timer !== undefined) clearTimeout(timer);
    timer = setTimeout(sync, 250);
  }

  ts.typescriptDefaults.setEagerModelSync(true);
  ts.javascriptDefaults.setEagerModelSync(true);
  ts.typescriptDefaults.setDiagnosticsOptions({
    noSemanticValidation: false,
    noSyntaxValidation: false,
    onlyVisible: true,
  });
  ts.javascriptDefaults.setDiagnosticsOptions({
    noSemanticValidation: false,
    noSyntaxValidation: false,
    onlyVisible: true,
  });

  sync();
  const stopFs = fs.onChange(schedule);
  const onOpen = monaco.editor.onDidCreateModel(schedule);
  const onClose = monaco.editor.onWillDisposeModel(schedule);

  void import("virtual:pactbox/type-libs").then(({ default: libs }) => {
    declarations = libs;
    sync();
  });

  return () => {
    stopped = true;
    if (timer !== undefined) clearTimeout(timer);
    stopFs();
    onOpen.dispose();
    onClose.dispose();
  };
}

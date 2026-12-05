// Build-only ambient declarations so `packages/rstest` type-checks cleanly
// without `@rstest/core` or `@types/node` installed in this directory.
// Stripped from `dist/` by `build.mjs`.

declare const process: {
  readonly env: Record<string, string | undefined>;
  cwd(): string;
};

declare interface ImportMeta {
  resolve(specifier: string): string;
}

declare module "node:url" {
  export function fileURLToPath(url: string | URL): string;
}

declare module "node:module" {
  export function createRequire(filename: string | URL): { resolve(id: string): string };
}

declare module "node:fs" {
  export function mkdirSync(path: string, options?: { recursive?: boolean }): string | undefined;
  export function writeFileSync(path: string, data: string): void;
}

declare module "node:path" {
  export function join(...paths: string[]): string;
}

declare module "@rstest/core" {
  export interface MatcherResult {
    readonly pass: boolean;
    readonly message: () => string;
  }

  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  export interface Assertion<T = any> {
    readonly _phantom?: T;
  }

  export interface TaskContext {
    readonly task?: {
      readonly name?: string;
      readonly concurrent?: boolean;
    };
    skip(): never;
  }

  export interface TestAPIs<ExtraContext = Record<string, never>> {
    (name: string, fn: (ctx: ExtraContext & TaskContext) => unknown): void;
    extend<T extends object>(
      fixtures: {
        [K in keyof T]:
          | readonly [
              (ctx: ExtraContext & Partial<T> & TaskContext, use: (value: T[K]) => Promise<void>) => Promise<void> | void,
              { readonly scope?: "test" | "file" | "worker" },
            ]
          | ((ctx: ExtraContext & Partial<T> & TaskContext, use: (value: T[K]) => Promise<void>) => Promise<void> | void);
      },
    ): TestAPIs<ExtraContext & T>;
  }

  export const test: TestAPIs;
  export const expect: {
    <T>(actual: T): Assertion<T>;
    extend(matchers: Record<string, (...args: unknown[]) => MatcherResult>): void;
  };
  export function beforeAll(fn: () => Promise<void> | void): void;
  export function beforeEach(
    fn: (ctx: TaskContext) => Promise<(() => Promise<void> | void) | void> | (() => Promise<void> | void) | void,
  ): void;
  export function afterAll(fn: () => Promise<void> | void): void;
  export function afterEach(fn: () => Promise<void> | void): void;
  export function describe(name: string, fn: () => void): void;
}

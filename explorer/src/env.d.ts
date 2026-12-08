/// <reference types="vite/client" />

declare module "node:fs" {
  export function existsSync(path: string): boolean;
  export function readFileSync(path: string, encoding: "utf8"): string;
  export function writeFileSync(path: string, data: string): void;
  export function rmSync(path: string): void;
}

declare module "node:path" {
  export function join(...paths: string[]): string;
}

declare const process: {
  readonly env: Readonly<Record<string, string | undefined>>;
};

declare module "bun:test" {
  export function describe(name: string, fn: () => void): void;
  export function test(name: string, fn: () => void | Promise<void>): void;
  export function expect(value: unknown): {
    toBe(expected: unknown): void;
    toEqual(expected: unknown): void;
  };
}

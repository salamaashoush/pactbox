// Ambient Node.js declarations for zero-install workspace compilation;
// stripped from `dist/` by `build.mjs`.
declare const process: {
  readonly pid: number;
  readonly execPath: string;
  readonly env: Record<string, string | undefined>;
  cwd(): string;
  once(event: string, listener: () => void): void;
};

declare class Buffer extends Uint8Array {
  static from(data: Uint8Array | ArrayLike<number> | string, encoding?: string): Buffer;
  toString(encoding?: string): string;
  indexOf(value: number | Uint8Array, byteOffset?: number): number;
}

declare interface ImportMeta {
  resolve(specifier: string): string;
}

declare module "node:fs" {
  export interface Dirent {
    readonly name: string;
    isDirectory(): boolean;
    isFile(): boolean;
  }
  export function existsSync(path: string): boolean;
  export function readFileSync(path: string, encoding: "utf8"): string;
  export function readFileSync(path: string): Buffer;
  export function writeFileSync(path: string, data: string): void;
  export function mkdirSync(path: string, options?: { recursive?: boolean }): void;
  export function readdirSync(path: string, options: { withFileTypes: true }): Dirent[];
  export function statSync(path: string): { size: number; isFile(): boolean };
  export function realpathSync(path: string): string;
  export function rmSync(path: string, options?: { recursive?: boolean; force?: boolean }): void;
}

declare module "node:path" {
  export function join(...paths: string[]): string;
  export function dirname(p: string): string;
  export function extname(p: string): string;
  export function relative(from: string, to: string): string;
}

declare module "node:url" {
  export function fileURLToPath(url: string | URL): string;
}

declare module "node:module" {
  export function createRequire(filename: string | URL): { resolve(id: string): string };
}

declare module "node:child_process" {
  export interface ReadableLike {
    on(event: "data", listener: (chunk: Buffer) => void): void;
  }
  export interface ChildProcess {
    readonly stdout: ReadableLike | null;
    readonly stderr: ReadableLike | null;
    readonly killed: boolean;
    readonly exitCode: number | null;
    on(event: "exit", listener: (code: number | null) => void): void;
    on(event: "error", listener: (error: Error) => void): void;
    once(event: "exit", listener: (code: number | null) => void): void;
    kill(signal?: string): boolean;
  }
  export function spawn(
    command: string,
    args: readonly string[],
    options?: {
      cwd?: string;
      stdio?: unknown;
      env?: Record<string, string | undefined>;
    },
  ): ChildProcess;
}

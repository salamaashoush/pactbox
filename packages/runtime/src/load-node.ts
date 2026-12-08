// `@pactbox/node`: loads the local workspace addon when present, otherwise
// resolves the matching `@pactbox/node-<platform>` optionalDependency package.
import { createRequire } from "node:module";
import process from "node:process";

const load = createRequire(import.meta.url);

function platformSuffix(): string {
  const key = `${process.platform}-${process.arch}`;
  switch (key) {
    case "darwin-arm64":
      return "darwin-arm64";
    case "darwin-x64":
      return "darwin-x64";
    case "linux-x64":
      return "linux-x64-gnu";
    case "linux-arm64":
      return "linux-arm64-gnu";
    case "win32-x64":
      return "win32-x64-msvc";
    default:
      throw new Error(
        `@pactbox/node has no prebuilt native addon for ${key}. Use @pactbox/wasm on unsupported platforms.`,
      );
  }
}

function isModuleNotFound(err: unknown): boolean {
  const code = (err as { code?: unknown } | null)?.code;
  return code === "MODULE_NOT_FOUND" || code === "ERR_MODULE_NOT_FOUND";
}

function loadAddon(): typeof import("./native.js") {
  try {
    return load("./runtime.node") as typeof import("./native.js");
  } catch (err) {
    if (!isModuleNotFound(err)) {
      throw err;
    }
  }
  const pkg = `@pactbox/node-${platformSuffix()}`;
  try {
    return load(`${pkg}/runtime.node`) as typeof import("./native.js");
  } catch (cause) {
    const detail = cause instanceof Error ? cause.message : String(cause);
    throw new Error(
      `Failed to load native runtime addon from ${pkg}. Ensure optional dependencies are installed (do not pass --no-optional / --omit=optional), or use @pactbox/wasm.\nCause: ${detail}`,
    );
  }
}

export const native = loadAddon();

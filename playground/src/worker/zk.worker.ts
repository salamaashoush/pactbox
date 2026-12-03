/// <reference lib="webworker" />
/**
 * Lazy ZK / Midnight compiler & inspector worker.
 *
 * Only instantiated when `compileTarget !== "kadena"`. Attempts to dynamically
 * load the optional `@pact-toolbox/zk-wasm` package if built in this workspace;
 * otherwise performs honest static inspection and reports the exact CLI
 * commands (`pact build --target ...`, `pact zk setup`, `pact zk audit`)
 * without fabricating proofs or mock artifacts.
 */
import { TARGET_INFO, type CompileTarget } from "../pact/target.ts";
import {
  type ZkCompileArtifact,
  type ZkCompileResult,
  type ZkWorkerRequest,
  type ZkWorkerResponse,
  inspectPactZkSource,
} from "../pact/zk-client.ts";

declare const self: DedicatedWorkerGlobalScope;

interface OptionalZkWasmArtifact {
  path: string;
  content?: string | Uint8Array | { kind: "text"; data: string } | { kind: "binary"; data: number[] };
}

interface OptionalZkWasmModule {
  default?: () => Promise<unknown>;
  compile_midnight?: (source: string) => string;
  compile_kadena_zk?: (source: string) => string;
  compileTarget?: (target: string, path: string, source: string) => unknown;
  compile?: (target: string, path: string, source: string) => unknown;
}

const ZK_WASM_SPECIFIERS = ["/zk-wasm/kda_pact_zk_wasm.js", "@pact-toolbox/zk-wasm"] as const;

let wasmProbePromise:
  | Promise<{ mod: OptionalZkWasmModule | null; reason?: string }>
  | undefined;

async function probeZkWasm(): Promise<{ mod: OptionalZkWasmModule | null; reason?: string }> {
  if (wasmProbePromise !== undefined) return wasmProbePromise;
  wasmProbePromise = (async () => {
    for (const specifier of ZK_WASM_SPECIFIERS) {
      try {
        const mod = (await import(/* @vite-ignore */ specifier)) as OptionalZkWasmModule;
        if (typeof mod.default === "function") {
          await mod.default();
        }
        if (
          typeof mod.compile_midnight === "function" ||
          typeof mod.compile_kadena_zk === "function" ||
          typeof mod.compileTarget === "function" ||
          typeof mod.compile === "function"
        ) {
          return { mod };
        }
      } catch {
        // Try next optional browser WASM bundle location.
      }
    }
    return {
      mod: null,
      reason:
        "Optional kda-pact-zk-wasm browser bundle is not built in this workspace. Run the CLI commands below to compile real artifacts locally.",
    };
  })();
  return wasmProbePromise;
}

function normalizeArtifact(raw: OptionalZkWasmArtifact): ZkCompileArtifact {
  const c = raw.content;
  if (typeof c === "string") {
    return {
      path: raw.path,
      kind: "text",
      size: new TextEncoder().encode(c).byteLength,
      preview: c.slice(0, 600),
    };
  }
  if (c instanceof Uint8Array) {
    return { path: raw.path, kind: "binary", size: c.byteLength };
  }
  if (c && typeof c === "object" && "kind" in c) {
    if (c.kind === "text") {
      return {
        path: raw.path,
        kind: "text",
        size: new TextEncoder().encode(c.data).byteLength,
        preview: c.data.slice(0, 600),
      };
    }
    return { path: raw.path, kind: "binary", size: c.data.length };
  }
  return { path: raw.path, kind: "binary", size: 0 };
}

async function runCompile(
  target: CompileTarget,
  path: string,
  source: string,
): Promise<ZkCompileResult> {
  const inspection = inspectPactZkSource(path, source, target);
  const cliCommands = TARGET_INFO[target].cliCommands;
  const probe = await probeZkWasm();

  if (probe.mod === null) {
    return {
      target,
      path,
      wasmAvailable: false,
      wasmUnavailableReason: probe.reason,
      inspection,
      artifacts: [],
      cliCommands,
    };
  }

  try {
    if (target === "midnight" && typeof probe.mod.compile_midnight === "function") {
      const jsonText = probe.mod.compile_midnight(source);
      const parsed = JSON.parse(jsonText) as {
        module_name?: string;
        runtime_ir_cbor_b64?: string;
        contract_info?: unknown;
        contract_manifest?: unknown;
      };
      const modName = parsed.module_name ?? "contract";
      const cborLen = parsed.runtime_ir_cbor_b64
        ? Math.floor((parsed.runtime_ir_cbor_b64.length * 3) / 4)
        : 0;
      const infoJson = JSON.stringify(parsed.contract_info ?? {}, null, 2);
      const manifestJson = JSON.stringify(parsed.contract_manifest ?? {}, null, 2);
      const list: ZkCompileArtifact[] = [
        { path: `midnight/${modName}/compiler/runtime-ir.cbor`, kind: "binary", size: cborLen },
        {
          path: `midnight/${modName}/compiler/contract-info.json`,
          kind: "text",
          size: new TextEncoder().encode(infoJson).byteLength,
          preview: infoJson.slice(0, 600),
        },
        {
          path: `midnight/${modName}/compiler/contract-manifest.json`,
          kind: "text",
          size: new TextEncoder().encode(manifestJson).byteLength,
          preview: manifestJson.slice(0, 600),
        },
      ];
      return {
        target,
        path,
        wasmAvailable: true,
        inspection,
        artifacts: list,
        cliCommands,
      };
    }

    if (target === "kadena-zk" && typeof probe.mod.compile_kadena_zk === "function") {
      const jsonText = probe.mod.compile_kadena_zk(source);
      const parsed = JSON.parse(jsonText) as {
        circuits?: Array<{
          name?: string;
          verifier_pact?: string;
          circuit_json?: string;
          acir_json?: string;
        }>;
      };
      const list: ZkCompileArtifact[] = [];
      for (const c of parsed.circuits ?? []) {
        const name = c.name ?? "circuit";
        if (c.verifier_pact) {
          list.push({
            path: `artifacts/${name}-verifier.pact`,
            kind: "text",
            size: new TextEncoder().encode(c.verifier_pact).byteLength,
            preview: c.verifier_pact.slice(0, 600),
          });
        }
        if (c.circuit_json) {
          list.push({
            path: `artifacts/${name}.circuit.json`,
            kind: "text",
            size: new TextEncoder().encode(c.circuit_json).byteLength,
            preview: c.circuit_json.slice(0, 600),
          });
        }
        if (c.acir_json) {
          list.push({
            path: `artifacts/${name}.acir.json`,
            kind: "text",
            size: new TextEncoder().encode(c.acir_json).byteLength,
            preview: c.acir_json.slice(0, 600),
          });
        }
      }
      return {
        target,
        path,
        wasmAvailable: true,
        inspection,
        artifacts: list,
        cliCommands,
      };
    }

    const fn = probe.mod.compileTarget ?? probe.mod.compile;
    const raw = await fn?.(target, path, source);
    const list = Array.isArray(raw)
      ? (raw as OptionalZkWasmArtifact[]).map(normalizeArtifact)
      : [];
    return {
      target,
      path,
      wasmAvailable: true,
      inspection,
      artifacts: list,
      cliCommands,
    };
  } catch (error) {
    return {
      target,
      path,
      wasmAvailable: true,
      inspection,
      artifacts: [],
      error: error instanceof Error ? error.message : String(error),
      cliCommands,
    };
  }
}

self.onmessage = (event: MessageEvent<ZkWorkerRequest>) => {
  const req = event.data;
  if (req.action === "inspect") {
    const response: ZkWorkerResponse = {
      id: req.id,
      kind: "inspect",
      result: inspectPactZkSource(req.path, req.source, req.target),
    };
    self.postMessage(response);
    return;
  }

  void runCompile(req.target, req.path, req.source)
    .then((result) => {
      const response: ZkWorkerResponse = { id: req.id, kind: "compile", result };
      self.postMessage(response);
    })
    .catch((error: unknown) => {
      const response: ZkWorkerResponse = {
        id: req.id,
        kind: "error",
        message: error instanceof Error ? error.message : String(error),
      };
      self.postMessage(response);
    });
};

export {};

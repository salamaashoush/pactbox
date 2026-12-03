/**
 * Compilation target profiles and persistence for the Pact playground.
 *
 * Kept strictly separate from `NetworkTarget` (where transactions execute or
 * read state) so switching compilation/analysis target never disrupts active
 * network or chain selection.
 */

export type CompileTarget = "kadena" | "kadena-zk" | "midnight";

export type TargetBadgeTone = "secondary" | "default" | "outline";

export interface CompileTargetInfo {
  readonly id: CompileTarget;
  readonly label: string;
  readonly shortLabel: string;
  readonly description: string;
  readonly badgeTone: TargetBadgeTone;
  readonly supportsZk: boolean;
  readonly curve: string;
  readonly storage: string;
  readonly taintAnalysis: string;
  readonly recursion: string;
  readonly verification: string;
  readonly proofSystem: string;
  readonly cliBuildCommand: string;
  readonly cliCommands: readonly { readonly label: string; readonly command: string }[];
}

export const DEFAULT_COMPILE_TARGET: CompileTarget = "kadena";

const COMPILE_TARGET_KEY = "pact-playground-compile-target";

export const TARGET_INFO: Readonly<Record<CompileTarget, CompileTargetInfo>> = {
  kadena: {
    id: "kadena",
    label: "Kadena",
    shortLabel: "Kadena",
    description: "Pact 5.4.1 — Standard Kadena L1",
    badgeTone: "secondary",
    supportsZk: false,
    curve: "Arbitrary precision",
    storage: "Relational tables",
    taintAnalysis: "Inactive",
    recursion: "Disabled",
    verification: "Complete symbolic",
    proofSystem: "None",
    cliBuildCommand: "pact check",
    cliCommands: [{ label: "Typecheck project", command: "pact check" }],
  },
  "kadena-zk": {
    id: "kadena-zk",
    label: "Kadena ZK",
    shortLabel: "Kadena ZK",
    description: "BN254 Groth16 + Shielded Pool",
    badgeTone: "default",
    supportsZk: true,
    curve: "BN254 (254-bit Fr)",
    storage: "Tables + Shielded Pool",
    taintAnalysis: "Active",
    recursion: "Disabled",
    verification: "Finite-field SMT (Picus)",
    proofSystem: "Groth16 (BN254)",
    cliBuildCommand: "pact build --target kadena-zk",
    cliCommands: [
      { label: "Compile circuits & Pact verifier", command: "pact build --target kadena-zk" },
      { label: "Generate Groth16 proving/verifying keys", command: "pact zk setup" },
      { label: "Run Picus SMT uniqueness audit", command: "pact zk audit" },
    ],
  },
  midnight: {
    id: "midnight",
    label: "Midnight",
    shortLabel: "Midnight",
    description: "Moonproof IR v3 + ZKIR v3.2",
    badgeTone: "outline",
    supportsZk: true,
    curve: "BLS12-381 (255-bit Fr)",
    storage: "Impact VM ADTs",
    taintAnalysis: "Active",
    recursion: "Disabled",
    verification: "Bounded unroll (64)",
    proofSystem: "Midnight PLONK / ZKIR v3.2",
    cliBuildCommand: "pact build --target midnight",
    cliCommands: [
      { label: "Compile to Moonproof IR v3", command: "pact build --target midnight" },
      { label: "Audit privacy & circuit bounds", command: "pact zk audit --target midnight" },
    ],
  },
};

export const COMPILE_TARGETS: readonly CompileTargetInfo[] = [
  TARGET_INFO.kadena,
  TARGET_INFO["kadena-zk"],
  TARGET_INFO.midnight,
];

export function isCompileTarget(value: unknown): value is CompileTarget {
  return value === "kadena" || value === "kadena-zk" || value === "midnight";
}

export function loadCompileTarget(): CompileTarget {
  try {
    const raw = localStorage.getItem(COMPILE_TARGET_KEY);
    return isCompileTarget(raw) ? raw : DEFAULT_COMPILE_TARGET;
  } catch {
    return DEFAULT_COMPILE_TARGET;
  }
}

export function saveCompileTarget(target: CompileTarget): void {
  try {
    localStorage.setItem(COMPILE_TARGET_KEY, target);
  } catch {
    // Ignore storage quota or private-browsing errors.
  }
}

/** Diagnostic codes surfaced by target-aware LSP analysis. */
export const ZK_DIAGNOSTIC_CODES: ReadonlySet<string> = new Set([
  "zk-taint-leak",
  "target-incompatible",
  "zk-unbounded",
  "zk-unsupported-builtin",
  "zk-meta-syntax",
]);

export interface LspTargetNotifier {
  notify(method: string, params: unknown): void;
}

/**
 * Syncs `compileTarget` into `kda-pact-lsp` via `workspace/didChangeConfiguration`,
 * immediately refreshing virtual `pact-std:///zk.pact`, live `zk-taint-leak` /
 * `target-incompatible` diagnostics, and `(zk.disclose ...)` quick-fixes.
 */
export function setLspTarget(
  client: LspTargetNotifier,
  target: CompileTarget,
  pactSettings: Record<string, unknown> = {},
): void {
  client.notify("workspace/didChangeConfiguration", {
    settings: {
      pact: {
        ...pactSettings,
        target,
      },
    },
  });
}

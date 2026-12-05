import type { CompileTarget } from "./target.ts";

/** What the reader chose to see from the language server. */
export const SETTINGS = {
  references: {
    group: "Editor",
    label: "Reference counts",
    description: "Over each definition, opening its references.",
    type: "boolean",
    default: true,
    commands: { on: "Show reference counts", off: "Hide reference counts" },
  },
  run: {
    group: "Editor",
    label: "Run lenses",
    description: "Over each transaction and test.",
    type: "boolean",
    default: true,
    commands: { on: "Show run lenses", off: "Hide run lenses" },
  },
  parameterNames: {
    group: "Editor",
    label: "Parameter names",
    description: "Before each argument of a call.",
    type: "boolean",
    default: true,
    commands: { on: "Show parameter names", off: "Hide parameter names" },
  },
  types: {
    group: "Editor",
    label: "Inferred types",
    description: "After each binding with no declared type.",
    type: "boolean",
    default: true,
    commands: { on: "Show inferred types", off: "Hide inferred types" },
  },
} as const;

/** The server's settings: a browser has no SMT solver, so no Verify lens. */
export function serverSettings(
  settings: { references: boolean; run: boolean; parameterNames: boolean; types: boolean },
  target: CompileTarget,
): Record<string, unknown> {
  return {
    target,
    codeLens: {
      verify: false,
      references: settings.references,
      run: settings.run,
    },
    inlayHints: {
      parameterNames: settings.parameterNames,
      types: settings.types,
    },
  };
}


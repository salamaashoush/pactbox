import { COMPILE_TARGETS, type CompileTarget, DEFAULT_COMPILE_TARGET } from "./target.ts";

/** What the reader chose to see from the language server, and the target it checks for. */
export const SETTINGS = {
  references: {
    label: "Reference counts",
    description: "Over each definition, opening its references.",
    type: "boolean",
    default: true,
    commands: { on: "Show reference counts", off: "Hide reference counts" },
  },
  run: {
    label: "Run lenses",
    description: "Over each transaction and test.",
    type: "boolean",
    default: true,
    commands: { on: "Show run lenses", off: "Hide run lenses" },
  },
  parameterNames: {
    label: "Parameter names",
    description: "Before each argument of a call.",
    type: "boolean",
    default: true,
    commands: { on: "Show parameter names", off: "Hide parameter names" },
  },
  types: {
    label: "Inferred types",
    description: "After each binding with no declared type.",
    type: "boolean",
    default: true,
    commands: { on: "Show inferred types", off: "Hide inferred types" },
  },
  target: {
    label: "Compilation target",
    description: "What the checker and the inspector compile for.",
    type: "choice",
    default: DEFAULT_COMPILE_TARGET,
    options: COMPILE_TARGETS.map((entry) => ({ value: entry.id, label: entry.label })),
  },
} as const;

/** The server's settings: a browser has no SMT solver, so no Verify lens. */
export function serverSettings(settings: {
  references: boolean;
  run: boolean;
  parameterNames: boolean;
  types: boolean;
  target: CompileTarget;
}): Record<string, unknown> {
  return {
    target: settings.target,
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


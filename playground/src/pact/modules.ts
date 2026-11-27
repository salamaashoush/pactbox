import type { SurfaceDef } from "./protocol.ts";

/** A module's namespace, `""` for the root. */
export function namespaceOf(name: string): string {
  const cut = name.lastIndexOf(".");
  return cut === -1 ? "" : name.slice(0, cut);
}

/** A module's name without its namespace. */
export function shortName(name: string): string {
  return name.slice(name.lastIndexOf(".") + 1);
}

export type DefGroup = "functions" | "capabilities" | "pacts" | "tables" | "schemas" | "constants";

export const GROUP_LABELS: Record<DefGroup, string> = {
  functions: "Functions",
  capabilities: "Capabilities",
  pacts: "Pacts",
  tables: "Tables",
  schemas: "Schemas",
  constants: "Constants",
};

export function groupOf(def: SurfaceDef): DefGroup {
  switch (def.kind) {
    case "defun":
      return "functions";
    case "defcap":
      return "capabilities";
    case "defpact":
      return "pacts";
    case "deftable":
      return "tables";
    case "defschema":
      return "schemas";
    case "defconst":
      return "constants";
  }
}

/** What a capability's `@managed` or `@event` says, in words. */
export function capabilityKind(def: SurfaceDef): string {
  const meta = def.meta ?? "";
  if (meta.startsWith("@event")) return "Event";
  if (meta.startsWith("@managed")) {
    const parts = meta.split(/\s+/);
    return parts.length > 2 ? `Managed: ${parts[1] ?? ""} by ${parts[2] ?? ""}` : "Managed, once";
  }
  return "Unmanaged";
}

/** A string as a Pact literal, for a read the page composes. */
export function literal(text: string): string {
  return JSON.stringify(text);
}

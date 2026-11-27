import type { InspectedValue } from "@barqjs/arc";
import type { RawInspected } from "./protocol.ts";

/** The engine's description of a value as the inspector takes it: integers as `bigint`. */
export function inspectedOf(raw: RawInspected): InspectedValue {
  switch (raw.kind) {
    case "integer":
      return { kind: "integer", value: BigInt(raw.value) };
    case "list":
      return { kind: "list", items: raw.items.map(inspectedOf) };
    case "object":
      return {
        kind: "object",
        tag: raw.tag,
        entries: raw.entries.map((e) => ({ key: e.key, value: inspectedOf(e.value) })),
      };
    default:
      return raw;
  }
}

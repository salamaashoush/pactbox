import type { InspectedValue } from "@barqjs/arc";
import type { RawInspected } from "@pact-toolbox/dev-wallet";

/** Converts Rust's `RawInspected` payload description into `@barqjs/arc`'s `InspectedValue` (`bigint` integers). */
export function inspectedOf(raw: RawInspected): InspectedValue {
  switch (raw.kind) {
    case "integer":
      return { kind: "integer", value: BigInt(raw.value) };
    case "string":
      return { kind: "string", value: raw.value };
    case "decimal":
      return { kind: "decimal", value: raw.value };
    case "time":
      return { kind: "time", value: raw.value };
    case "boolean":
      return { kind: "boolean", value: raw.value };
    case "null":
      return { kind: "null" };
    case "other":
      return raw.type !== undefined ? { kind: "other", text: raw.text, type: raw.type } : { kind: "other", text: raw.text };
    case "list":
      return { kind: "list", items: raw.items.map(inspectedOf) };
    case "object":
      return {
        kind: "object",
        tag: raw.tag,
        entries: raw.entries.map((e) => ({ key: e.key, value: inspectedOf(e.value) })),
      };
  }
}

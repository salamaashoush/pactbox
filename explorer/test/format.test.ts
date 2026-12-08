import { describe, expect, test } from "bun:test";

import { pactHashText } from "../src/lib/blake2b.ts";
import {
  formatBytes,
  looksLikeAccountParam,
  relativeTime,
  shortHash,
  txFeeKda,
  unwrapPactCode,
} from "../src/lib/format.ts";

describe("txFeeKda exact decimal math", () => {
  test("avoids floating point drift across fixed and scientific gas prices", () => {
    expect(txFeeKda(3, "1e-8")).toBe("0.00000003");
    expect(txFeeKda(1234, "0.00000001")).toBe("0.00001234");
    expect(txFeeKda(600, "1.5e-6")).toBe("0.0009");
    expect(txFeeKda(150000, "0.000001")).toBe("0.15");
    expect(txFeeKda(0, "1e-8")).toBe("0");
    expect(txFeeKda(100000000, "1e-8")).toBe("1");
  });
});

describe("formatting utilities", () => {
  test("shortHash truncates long hashes and keeps short strings intact", () => {
    expect(shortHash("short")).toBe("short");
    expect(shortHash("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcdefg", 6, 4)).toBe("ABCDEF…defg");
  });

  test("relativeTime formats deterministic deltas", () => {
    const base = Date.parse("2026-06-01T12:00:00.000Z");
    expect(relativeTime("2026-06-01T11:59:58.000Z", base)).toBe("just now");
    expect(relativeTime("2026-06-01T11:59:35.000Z", base)).toBe("25s ago");
    expect(relativeTime("2026-06-01T11:53:00.000Z", base)).toBe("7m ago");
    expect(relativeTime("2026-06-01T09:00:00.000Z", base)).toBe("3h ago");
    expect(relativeTime("2026-05-30T12:00:00.000Z", base)).toBe("2d ago");
  });

  test("unwrapPactCode unquotes JSON-wrapped code", () => {
    expect(unwrapPactCode('"(+ 1 2)"')).toBe("(+ 1 2)");
    expect(unwrapPactCode("(+ 1 2)")).toBe("(+ 1 2)");
  });

  test("detects account parameters and formats byte sizes", () => {
    expect(looksLikeAccountParam("k:5a2afbc4564b76b2c27ce5a644cab643")).toBe(true);
    expect(looksLikeAccountParam("sender00")).toBe(true);
    expect(looksLikeAccountParam("not-an-account")).toBe(false);
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2048)).toBe("2.0 KB");
  });

  test("blake2b256 pactHashText matches RFC 7693 empty vector", () => {
    // Blake2b-256("") = 0e5751c026e543b2e8ab2eb06099daa1d1e5df47778f7787faab45cdf12fe3a8
    // Base64url(unpadded) = DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g
    expect(pactHashText("")).toBe("DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g");
  });
});

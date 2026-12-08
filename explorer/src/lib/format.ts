/**
 * Formatting helpers for Chainweb Explorer.
 * Exact decimal arithmetic for gas fees uses BigInt so KDA amounts never drift.
 */

export function shortHash(value: string, head = 10, tail = 8): string {
  if (value.length <= head + tail + 3) return value;
  return `${value.slice(0, head)}…${value.slice(-tail)}`;
}

export function formatNumber(n: number | string): string {
  const num = typeof n === "number" ? n : Number(n);
  if (!Number.isFinite(num)) return String(n);
  return num.toLocaleString("en-US");
}

export function formatKda(value: number | string, maxFraction = 6): string {
  const raw = typeof value === "number" ? String(value) : value.trim();
  if (raw === "") return "0";
  const num = Number(raw);
  if (!Number.isFinite(num)) return raw;
  return num.toLocaleString("en-US", {
    minimumFractionDigits: 0,
    maximumFractionDigits: maxFraction,
  });
}

/**
 * Exact decimal multiplication `gas * gasPrice` without floating-point drift.
 * Handles integer, fixed decimal, and scientific notation (`1e-8`, `1.5e-6`).
 */
export function txFeeKda(gas: number, gasPrice: string): string {
  const price = /^(\d+)(?:\.(\d+))?(?:e([+-]?\d+))?$/i.exec(gasPrice.trim());
  if (price === null || !Number.isSafeInteger(gas) || gas < 0) return "0";
  const fraction = price[2] ?? "";
  const exp = Number(price[3] ?? 0);
  const scale = fraction.length - exp;
  const digits = `${price[1]}${fraction}${scale < 0 ? "0".repeat(-scale) : ""}`;
  const places = Math.max(scale, 0);
  const product = BigInt(gas) * BigInt(digits);
  if (product === 0n) return "0";
  const units = product.toString().padStart(places + 1, "0");
  const whole = units.slice(0, units.length - places);
  const rest = units.slice(units.length - places).replace(/0+$/, "");
  return rest === "" ? whole : `${whole}.${rest}`;
}

export function formatTimestamp(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString("en-US", {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

export function relativeTime(iso: string, nowMs: number = Date.now()): string {
  const ms = Date.parse(iso);
  if (Number.isNaN(ms)) return iso;
  const diffSec = Math.round((nowMs - ms) / 1000);
  if (diffSec < 5) return "just now";
  if (diffSec < 60) return `${diffSec}s ago`;
  const min = Math.floor(diffSec / 60);
  if (min < 60) return `${min}m ago`;
  const hr = Math.floor(min / 60);
  if (hr < 24) return `${hr}h ago`;
  const days = Math.floor(hr / 24);
  return `${days}d ago`;
}

export function unwrapPactCode(raw: string | null | undefined): string {
  if (!raw) return "";
  const trimmed = raw.trim();
  if (trimmed.startsWith('"') && trimmed.endsWith('"')) {
    try {
      const parsed: unknown = JSON.parse(trimmed);
      if (typeof parsed === "string") return parsed;
    } catch {
      // Fall through to raw string.
    }
  }
  return raw;
}

export function prettyJson(raw: string | null | undefined): string {
  if (!raw) return "";
  try {
    return JSON.stringify(JSON.parse(raw), null, 2);
  } catch {
    return raw;
  }
}

export function parseEventParams(raw: string): unknown[] {
  try {
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed : [parsed];
  } catch {
    return raw ? [raw] : [];
  }
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb.toFixed(1)} KB`;
  return `${(kb / 1024).toFixed(2)} MB`;
}

export function isHashLike(value: string): boolean {
  return /^[A-Za-z0-9_-]{42,44}$/.test(value);
}

export function isAccountLike(value: string): boolean {
  return /^([kwrctu]:|sender0\d$|coin-faucet$|miner)/i.test(value);
}

export function isPublicKeyLike(value: string): boolean {
  return /^[0-9a-fA-F]{64}$/.test(value);
}

export function looksLikeAccountParam(value: unknown): value is string {
  if (typeof value !== "string") return false;
  return /^([kwrctu]:[A-Za-z0-9_-]{16,}|sender0\d$|coin-faucet$)/.test(value);
}

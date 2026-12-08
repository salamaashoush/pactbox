import { createSignal } from "@barqjs/core";

export type Route =
  | { readonly kind: "overview" }
  | { readonly kind: "blocks"; readonly chain: string | null; readonly height: number | null }
  | { readonly kind: "block"; readonly hash: string }
  | { readonly kind: "txs"; readonly chain: string | null; readonly account: string | null; readonly q: string | null }
  | { readonly kind: "tx"; readonly requestKey: string }
  | {
      readonly kind: "events";
      readonly name: string | null;
      readonly module: string | null;
      readonly chain: string | null;
      readonly params: string | null;
    }
  | { readonly kind: "accounts"; readonly pubkey: string | null }
  | { readonly kind: "account"; readonly accountName: string }
  | { readonly kind: "modules"; readonly chain: string | null }
  | { readonly kind: "module"; readonly chain: string; readonly name: string }
  | { readonly kind: "graphql" };

const BASE = "/explorer";

function stripBase(pathname: string): string {
  if (pathname === BASE || pathname === `${BASE}/`) return "/";
  if (pathname.startsWith(`${BASE}/`)) return pathname.slice(BASE.length);
  return pathname || "/";
}

function safeDecode(segment: string): string {
  try {
    return decodeURIComponent(segment);
  } catch {
    return segment;
  }
}

export function parseLocation(
  loc: Pick<Location, "pathname" | "search"> = typeof window !== "undefined"
    ? window.location
    : { pathname: `${BASE}/`, search: "" },
): Route {
  const sub = stripBase(loc.pathname).replace(/\/+$/, "") || "/";
  const params = new URLSearchParams(loc.search);

  if (sub === "/") return { kind: "overview" };
  if (sub === "/blocks") {
    const hRaw = params.get("height");
    const height = hRaw !== null && /^\d+$/.test(hRaw) ? Number(hRaw) : null;
    return { kind: "blocks", chain: params.get("chain") || null, height };
  }
  if (sub.startsWith("/block/")) {
    return { kind: "block", hash: safeDecode(sub.slice("/block/".length)) };
  }
  if (sub === "/txs" || sub === "/transactions") {
    return {
      kind: "txs",
      chain: params.get("chain") || null,
      account: params.get("account") || null,
      q: params.get("q") || null,
    };
  }
  // Support both `/tx/:rk` and eckoWALLET's `/txdetail/:rk`
  if (sub.startsWith("/tx/")) {
    return { kind: "tx", requestKey: safeDecode(sub.slice("/tx/".length)) };
  }
  if (sub.startsWith("/txdetail/")) {
    return { kind: "tx", requestKey: safeDecode(sub.slice("/txdetail/".length)) };
  }
  if (sub === "/events") {
    return {
      kind: "events",
      name: params.get("name") || null,
      module: params.get("module") || null,
      chain: params.get("chain") || null,
      params: params.get("params") || null,
    };
  }
  if (sub === "/accounts") {
    return { kind: "accounts", pubkey: params.get("pubkey") || null };
  }
  if (sub.startsWith("/account/")) {
    return { kind: "account", accountName: safeDecode(sub.slice("/account/".length)) };
  }
  if (sub === "/modules") {
    return { kind: "modules", chain: params.get("chain") || null };
  }
  if (sub.startsWith("/module/")) {
    const rest = sub.slice("/module/".length);
    const slash = rest.indexOf("/");
    if (slash > 0) {
      return {
        kind: "module",
        chain: safeDecode(rest.slice(0, slash)),
        name: safeDecode(rest.slice(slash + 1)),
      };
    }
    return { kind: "module", chain: "0", name: safeDecode(rest) };
  }
  if (sub === "/graphql") {
    return { kind: "graphql" };
  }
  return { kind: "overview" };
}

export function routeHref(
  route: Route,
  currentSearch: string = typeof window !== "undefined" ? window.location.search : "",
): string {
  const preserveNode = new URLSearchParams(currentSearch).get("node");
  const qs = (entries: Record<string, string | number | null | undefined>): string => {
    const p = new URLSearchParams();
    if (preserveNode) p.set("node", preserveNode);
    for (const [k, v] of Object.entries(entries)) {
      if (v !== null && v !== undefined && String(v) !== "") p.set(k, String(v));
    }
    const s = p.toString();
    return s ? `?${s}` : "";
  };

  switch (route.kind) {
    case "overview":
      return `${BASE}/${qs({})}`;
    case "blocks":
      return `${BASE}/blocks${qs({ chain: route.chain, height: route.height })}`;
    case "block":
      return `${BASE}/block/${encodeURIComponent(route.hash)}${qs({})}`;
    case "txs":
      return `${BASE}/txs${qs({ chain: route.chain, account: route.account, q: route.q })}`;
    case "tx":
      return `${BASE}/tx/${encodeURIComponent(route.requestKey)}${qs({})}`;
    case "events":
      return `${BASE}/events${qs({
        name: route.name,
        module: route.module,
        chain: route.chain,
        params: route.params,
      })}`;
    case "accounts":
      return `${BASE}/accounts${qs({ pubkey: route.pubkey })}`;
    case "account":
      return `${BASE}/account/${encodeURIComponent(route.accountName)}${qs({})}`;
    case "modules":
      return `${BASE}/modules${qs({ chain: route.chain })}`;
    case "module":
      return `${BASE}/module/${encodeURIComponent(route.chain)}/${encodeURIComponent(route.name)}${qs({})}`;
    case "graphql":
      return `${BASE}/graphql${qs({})}`;
  }
}

const [currentRoute, setCurrentRoute] = createSignal<Route>(parseLocation());
export { currentRoute };

export function navigate(route: Route): void {
  if (typeof window === "undefined") {
    setCurrentRoute(route);
    return;
  }
  const href = routeHref(route);
  if (window.location.pathname + window.location.search !== href) {
    window.history.pushState(null, "", href);
  }
  setCurrentRoute(route);
  window.scrollTo({ top: 0, behavior: "instant" });
}

export function interceptLinks(doc: Document): void {
  doc.addEventListener("click", (event) => {
    if (event.defaultPrevented || event.button !== 0) return;
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const anchor = event.composedPath().find((n): n is HTMLAnchorElement => n instanceof HTMLAnchorElement);
    if (anchor === undefined || anchor.hasAttribute("download")) return;
    const target = anchor.getAttribute("target");
    if (target !== null && target !== "_self") return;
    const url = new URL(anchor.href, window.location.href);
    if (url.origin !== window.location.origin || stripBase(url.pathname) === url.pathname) return;
    event.preventDefault();
    navigate(parseLocation(url));
  });
}

if (typeof window !== "undefined") {
  window.addEventListener("popstate", () => {
    setCurrentRoute(parseLocation());
  });
}

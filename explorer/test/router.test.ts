import { describe, expect, test } from "bun:test";

import { parseLocation, routeHref } from "../src/router.ts";

describe("router parseLocation", () => {
  test("parses overview and list routes", () => {
    expect(parseLocation({ pathname: "/explorer/", search: "" })).toEqual({ kind: "overview" });
    expect(parseLocation({ pathname: "/explorer", search: "" })).toEqual({ kind: "overview" });
    expect(parseLocation({ pathname: "/explorer/blocks", search: "?chain=3&height=42" })).toEqual({
      kind: "blocks",
      chain: "3",
      height: 42,
    });
    expect(parseLocation({ pathname: "/explorer/transactions", search: "?chain=0&q=transfer" })).toEqual({
      kind: "txs",
      chain: "0",
      account: null,
      q: "transfer",
    });
    expect(parseLocation({ pathname: "/explorer/events", search: "?name=coin.TRANSFER&chain=1" })).toEqual({
      kind: "events",
      name: "coin.TRANSFER",
      module: null,
      chain: "1",
      params: null,
    });
    expect(parseLocation({ pathname: "/explorer/accounts", search: "?pubkey=abcd" })).toEqual({
      kind: "accounts",
      pubkey: "abcd",
    });
    expect(parseLocation({ pathname: "/explorer/modules", search: "?chain=2" })).toEqual({
      kind: "modules",
      chain: "2",
    });
    expect(parseLocation({ pathname: "/explorer/graphql", search: "" })).toEqual({
      kind: "graphql",
    });
  });

  test("parses detail routes including /txdetail/:rk alias", () => {
    expect(parseLocation({ pathname: "/explorer/block/abc_123", search: "" })).toEqual({
      kind: "block",
      hash: "abc_123",
    });
    expect(parseLocation({ pathname: "/explorer/tx/rk_primary", search: "" })).toEqual({
      kind: "tx",
      requestKey: "rk_primary",
    });
    expect(parseLocation({ pathname: "/explorer/txdetail/rk_wallet_alias", search: "" })).toEqual({
      kind: "tx",
      requestKey: "rk_wallet_alias",
    });
    expect(parseLocation({ pathname: "/explorer/account/k%3Aabcdef", search: "" })).toEqual({
      kind: "account",
      accountName: "k:abcdef",
    });
    expect(parseLocation({ pathname: "/explorer/module/0/free.vault", search: "" })).toEqual({
      kind: "module",
      chain: "0",
      name: "free.vault",
    });
  });
});

describe("router routeHref", () => {
  test("preserves ?node= override across all generated links", () => {
    const search = "?node=http%3A%2F%2F127.0.0.1%3A1848";
    expect(routeHref({ kind: "overview" }, search)).toBe(
      "/explorer/?node=http%3A%2F%2F127.0.0.1%3A1848",
    );
    expect(routeHref({ kind: "blocks", chain: "4", height: 100 }, search)).toBe(
      "/explorer/blocks?node=http%3A%2F%2F127.0.0.1%3A1848&chain=4&height=100",
    );
    expect(routeHref({ kind: "tx", requestKey: "rk_123" }, search)).toBe(
      "/explorer/tx/rk_123?node=http%3A%2F%2F127.0.0.1%3A1848",
    );
    expect(routeHref({ kind: "module", chain: "0", name: "coin" }, search)).toBe(
      "/explorer/module/0/coin?node=http%3A%2F%2F127.0.0.1%3A1848",
    );
    expect(routeHref({ kind: "graphql" }, "")).toBe("/explorer/graphql");
  });
});

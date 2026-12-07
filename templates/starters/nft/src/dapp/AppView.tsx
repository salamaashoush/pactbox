import { type FormEvent, useCallback, useMemo, useState } from "react";
import { useAccount, useLocalRead, usePact, useSendTransaction } from "@pact-toolbox/react";
import {
  type Capability,
  type Guard,
  type Transaction,
  compareDecimal,
  decimal,
  formatDecimal,
  keyset,
  shortenAccount,
} from "@pact-toolbox/wasm";

import {
  type CollectionRecord,
  type NftRecord,
  coin,
  collectionPolicyV1,
  ledger,
  {{camel_name}},
} from "../pact/index.js";
import { DappShell, StatCard, Tabs, type TxStatus, formatTxError, formatTxOutcome, ui } from "./ui.js";

type ActiveTab = "gallery" | "mint" | "collections";
type GalleryFilter = "all" | "listed" | "mine";

interface ArtPreset {
  readonly id: string;
  readonly label: string;
  readonly uri: string;
}

function svgDataUri(svg: string): string {
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

const ART_PRESETS: readonly ArtPreset[] = [
  {
    id: "prism",
    label: "Prism Orb",
    uri: svgDataUri(
      `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 240"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#1e1b4b"/><stop offset="100%" stop-color="#312e81"/></linearGradient><radialGradient id="o" cx="40%" cy="35%" r="55%"><stop offset="0%" stop-color="#38bdf8"/><stop offset="55%" stop-color="#818cf8"/><stop offset="100%" stop-color="#c084fc" stop-opacity="0.2"/></radialGradient></defs><rect width="320" height="240" fill="url(#g)"/><circle cx="160" cy="120" r="76" fill="url(#o)"/><circle cx="160" cy="120" r="96" fill="none" stroke="#93c5fd" stroke-opacity="0.35" stroke-width="2" stroke-dasharray="6 6"/></svg>`,
    ),
  },
  {
    id: "solar",
    label: "Solar Grid",
    uri: svgDataUri(
      `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 240"><defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#451a03"/><stop offset="100%" stop-color="#18181b"/></linearGradient><linearGradient id="s" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#fde047"/><stop offset="100%" stop-color="#f97316"/></linearGradient></defs><rect width="320" height="240" fill="url(#g)"/><circle cx="160" cy="108" r="56" fill="url(#s)"/><path d="M0 165 H320 M0 190 H320 M0 218 H320 M40 165 L0 240 M100 165 L75 240 M160 165 L160 240 M220 165 L245 240 M280 165 L320 240" stroke="#fb923c" stroke-opacity="0.5" stroke-width="1.5"/></svg>`,
    ),
  },
  {
    id: "nebula",
    label: "Nebula Wave",
    uri: svgDataUri(
      `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 240"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#042f2e"/><stop offset="100%" stop-color="#0f172a"/></linearGradient></defs><rect width="320" height="240" fill="url(#g)"/><path d="M0 150 Q80 80 160 130 T320 110 L320 240 L0 240 Z" fill="#14b8a6" fill-opacity="0.35"/><path d="M0 175 Q90 120 180 165 T320 145 L320 240 L0 240 Z" fill="#38bdf8" fill-opacity="0.3"/><circle cx="242" cy="64" r="24" fill="#5eead4" fill-opacity="0.8"/></svg>`,
    ),
  },
  {
    id: "obsidian",
    label: "Obsidian Cube",
    uri: svgDataUri(
      `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 240"><rect width="320" height="240" fill="#09090b"/><polygon points="160,36 244,84 160,132 76,84" fill="#6366f1"/><polygon points="76,84 160,132 160,208 76,160" fill="#4338ca"/><polygon points="244,84 160,132 160,208 244,160" fill="#312e81"/></svg>`,
    ),
  },
];

function hashSeed(input: string): number {
  let h = 2166136261;
  for (let i = 0; i < input.length; i++) {
    h ^= input.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

function GenerativeArtwork({ seed, label }: { readonly seed: string; readonly label: string }) {
  const h = hashSeed(seed);
  const hue1 = h % 360;
  const hue2 = (hue1 + 52 + ((h >>> 8) % 80)) % 360;
  const hue3 = (hue2 + 68) % 360;
  const cx1 = 70 + ((h >>> 4) % 180);
  const cy1 = 50 + ((h >>> 12) % 120);
  const r1 = 44 + ((h >>> 16) % 42);
  const cx2 = 60 + ((h >>> 20) % 200);
  const cy2 = 60 + ((h >>> 24) % 110);
  const gradId = `g-${h}`;

  return (
    <svg
      viewBox="0 0 320 210"
      role="img"
      aria-label={label}
      style={{ width: "100%", height: 180, display: "block", borderRadius: 10 }}
    >
      <defs>
        <linearGradient id={gradId} x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stopColor={`hsl(${hue1} 55% 16%)`} />
          <stop offset="100%" stopColor={`hsl(${hue2} 55% 11%)`} />
        </linearGradient>
      </defs>
      <rect width="320" height="210" fill={`url(#${gradId})`} />
      <circle cx={cx1} cy={cy1} r={r1} fill={`hsl(${hue2} 80% 62% / 0.55)`} />
      <circle cx={cx2} cy={cy2} r={r1 * 0.65} fill={`hsl(${hue3} 85% 65% / 0.45)`} />
      <rect
        x="20"
        y="20"
        width="280"
        height="170"
        rx="14"
        fill="none"
        stroke={`hsl(${hue1} 85% 75% / 0.25)`}
        strokeWidth="1.5"
      />
    </svg>
  );
}

function NftArtwork({ uri, tokenId, name }: { readonly uri: string; readonly tokenId: string; readonly name: string }) {
  const isRenderable = uri.startsWith("https://") || uri.startsWith("data:image/");
  if (isRenderable) {
    return (
      <img
        src={uri}
        alt={name}
        style={{
          width: "100%",
          height: 180,
          objectFit: "cover",
          borderRadius: 10,
          display: "block",
          background: "#09090b",
        }}
      />
    );
  }
  return <GenerativeArtwork seed={`${tokenId}:${uri}`} label={name} />;
}

function formatRoyaltyPct(rate: string): string {
  const num = Number(rate);
  if (!Number.isFinite(num) || num <= 0) return "0%";
  const pct = num * 100;
  return `${Number.isInteger(pct) ? pct.toFixed(0) : pct.toFixed(1)}%`;
}

export function AppView() {
  const { client, network, chainId } = usePact();
  const { address, publicKey, isConnected } = useAccount();
  const { send, isPending } = useSendTransaction();

  const [connectOpen, setConnectOpen] = useState(false);
  const [status, setStatus] = useState<TxStatus | null>(null);
  const [tab, setTab] = useState<ActiveTab>("gallery");
  const [galleryFilter, setGalleryFilter] = useState<GalleryFilter>("all");

  // Create collection state
  const [colName, setColName] = useState("");
  const [colSize, setColSize] = useState("100");

  // Mint NFT state
  const [selectedColId, setSelectedColId] = useState("");
  const [nftName, setNftName] = useState("");
  const [presetId, setPresetId] = useState<string>(ART_PRESETS[0]!.id);
  const [customUri, setCustomUri] = useState("");
  const [royaltyPct, setRoyaltyPct] = useState(5);

  // Per-card inline marketplace inputs
  const [activeAction, setActiveAction] = useState<{
    readonly tokenId: string;
    readonly mode: "list" | "transfer";
  } | null>(null);
  const [listPrice, setListPrice] = useState("10");
  const [transferTo, setTransferTo] = useState("");

  const collectionsRead = useLocalRead<readonly CollectionRecord[]>(
    () => {{camel_name}}.getCollections(),
    [],
  );
  const nftsRead = useLocalRead<readonly NftRecord[]>(
    () => {{camel_name}}.getNfts(),
    [],
  );

  const collections = collectionsRead.data ?? [];
  const nfts = nftsRead.data ?? [];

  const collectionNames = useMemo(() => {
    const map = new Map<string, string>();
    for (const c of collections) {
      map.set(c.id, c.name);
    }
    return map;
  }, [collections]);

  const activeCollectionId =
    selectedColId.length > 0 && collections.some((c) => c.id === selectedColId)
      ? selectedColId
      : (collections[0]?.id ?? "");

  const listedCount = useMemo(() => nfts.filter((n) => n.listed).length, [nfts]);
  const myNftsCount = useMemo(
    () => (address === null ? 0 : nfts.filter((n) => n.owner === address).length),
    [nfts, address],
  );

  const visibleNfts = useMemo(() => {
    return nfts.filter((nft) => {
      if (galleryFilter === "listed") return nft.listed;
      if (galleryFilter === "mine") return address !== null && nft.owner === address;
      return true;
    });
  }, [nfts, galleryFilter, address]);

  const localQuery = useCallback(
    async <R,>(tx: Transaction<R>): Promise<R> => {
      const cmd = tx
        .meta({ chainId, sender: address ?? "sender00", gasLimit: 150_000 })
        .build(network);
      const res = await client.local<R>(cmd, { preflight: false, signatureVerification: false });
      if (res.result.status !== "success") {
        throw new Error(res.result.error.message);
      }
      return res.result.data;
    },
    [client, network, chainId, address],
  );

  const requireWallet = useCallback((): { readonly account: string; readonly key: string } | null => {
    if (!isConnected || address === null || publicKey === null) {
      setConnectOpen(true);
      return null;
    }
    return { account: address, key: publicKey };
  }, [isConnected, address, publicKey]);

  const resolvedMintUri = useMemo(() => {
    if (presetId === "custom") return customUri.trim();
    return ART_PRESETS.find((p) => p.id === presetId)?.uri ?? ART_PRESETS[0]!.uri;
  }, [presetId, customUri]);

  async function handleCreateCollection(e: FormEvent) {
    e.preventDefault();
    const wallet = requireWallet();
    if (wallet === null) return;

    const trimmed = colName.trim();
    if (trimmed.length === 0) {
      setStatus({ tone: "err", text: "Enter a collection name." });
      return;
    }
    const parsedSize = colSize.trim() === "" ? 0n : BigInt(Math.max(0, Math.floor(Number(colSize))));
    const guard = keyset([wallet.key]);

    try {
      setStatus({ tone: "info", text: `Preparing Marmalade v2 collection "${trimmed}"…` });
      const collectionId = await localQuery({{camel_name}}.previewCollectionId(trimmed, guard));
      const tx = {{camel_name}}
        .createCollection(trimmed, parsedSize, wallet.account, guard)
        .signer(wallet.key, [
          coin.cap.GAS(),
          collectionPolicyV1.cap.COLLECTION(collectionId, trimmed, parsedSize, guard),
        ]);
      const outcome = await send(tx, { estimateGas: true });
      setStatus(formatTxOutcome(`Created collection "${trimmed}"`, outcome));
      setColName("");
      setSelectedColId(collectionId);
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  async function handleMintNft(e: FormEvent) {
    e.preventDefault();
    const wallet = requireWallet();
    if (wallet === null) return;

    if (activeCollectionId === "") {
      setStatus({ tone: "err", text: "Create a collection first before minting." });
      return;
    }
    const trimmedName = nftName.trim();
    if (trimmedName.length === 0) {
      setStatus({ tone: "err", text: "Enter an NFT name." });
      return;
    }
    if (resolvedMintUri.length === 0) {
      setStatus({ tone: "err", text: "Provide an artwork preset or custom URI." });
      return;
    }

    const guard = keyset([wallet.key]);
    const royaltyDec = decimal((royaltyPct / 100).toFixed(4));
    // Marmalade v2 derives token-id from (uri, precision, policies, chain-id, guard),
    // so append a unique SVG comment to preset data URIs to allow minting multiple editions.
    const mintUri =
      presetId === "custom"
        ? resolvedMintUri
        : `${resolvedMintUri}${encodeURIComponent(`<!-- ${trimmedName}:${Date.now()} -->`)}`;

    try {
      setStatus({ tone: "info", text: `Minting "${trimmedName}" on Marmalade v2…` });
      const tokenId = await localQuery({{camel_name}}.previewTokenId(mintUri, guard));
      const tx = {{camel_name}}
        .mintNft(activeCollectionId, trimmedName, mintUri, wallet.account, guard, royaltyDec)
        .data("collection_id", activeCollectionId)
        .signer(wallet.key, [
          coin.cap.GAS(),
          collectionPolicyV1.cap.TOKEN_COLLECTION(activeCollectionId, tokenId),
          ledger.cap.CREATE_TOKEN(tokenId, guard),
          ledger.cap.MINT(tokenId, wallet.account, decimal("1.0")),
        ]);
      const outcome = await send(tx, { estimateGas: true });
      setStatus(formatTxOutcome(`Minted "${trimmedName}"`, outcome));
      setNftName("");
      if (presetId === "custom") setCustomUri("");
      setTab("gallery");
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  async function handleListNft(item: NftRecord) {
    const wallet = requireWallet();
    if (wallet === null) return;

    const trimmedPrice = listPrice.trim();
    if (trimmedPrice.length === 0 || Number(trimmedPrice) <= 0) {
      setStatus({ tone: "err", text: "Enter a positive KDA price." });
      return;
    }

    try {
      const priceDec = decimal(trimmedPrice);
      const tokenId = item["token-id"];
      setStatus({ tone: "info", text: `Listing "${item.name}" for ${trimmedPrice} KDA…` });
      const escrow = await localQuery({{camel_name}}.escrowAccount(tokenId));
      const tx = {{camel_name}}
        .listNft(tokenId, wallet.account, priceDec)
        .signer(wallet.key, [
          coin.cap.GAS(),
          ledger.cap.TRANSFER(tokenId, wallet.account, escrow, decimal("1.0")),
        ]);
      const outcome = await send(tx, { estimateGas: true });
      setStatus(formatTxOutcome(`Listed "${item.name}" for ${trimmedPrice} KDA`, outcome));
      setActiveAction(null);
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  async function handleCancelListing(item: NftRecord) {
    const wallet = requireWallet();
    if (wallet === null) return;

    try {
      const tokenId = item["token-id"];
      setStatus({ tone: "info", text: `Cancelling listing for "${item.name}"…` });
      const tx = {{camel_name}}
        .cancelListing(tokenId, wallet.account)
        .signer(wallet.key, [coin.cap.GAS(), {{camel_name}}.cap.SELLER(tokenId, wallet.account)]);
      const outcome = await send(tx, { estimateGas: true });
      setStatus(formatTxOutcome(`Cancelled listing for "${item.name}"`, outcome));
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  async function handleBuyNft(item: NftRecord) {
    const wallet = requireWallet();
    if (wallet === null) return;

    try {
      const tokenId = item["token-id"];
      setStatus({ tone: "info", text: `Purchasing "${item.name}"…` });
      const quote = await localQuery({{camel_name}}.quoteBuy(tokenId, wallet.account));
      const caps: Capability[] = [
        coin.cap.GAS(),
        coin.cap.TRANSFER(wallet.account, quote.seller, quote["seller-payout"]),
      ];
      if (compareDecimal(quote.royalty, "0") > 0) {
        caps.push(coin.cap.TRANSFER(wallet.account, quote.creator, quote.royalty));
      }
      const guard = keyset([wallet.key]);
      const tx = {{camel_name}}
        .buyNft(tokenId, wallet.account, guard)
        .signer(wallet.key, caps);
      const outcome = await send(tx, { estimateGas: true });
      setStatus(
        formatTxOutcome(
          `Bought "${item.name}" for ${formatDecimal(quote.price, { maxDecimals: 4 })} KDA`,
          outcome,
        ),
      );
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  async function handleTransferNft(item: NftRecord) {
    const wallet = requireWallet();
    if (wallet === null) return;

    const recipient = transferTo.trim();
    if (recipient.length === 0) {
      setStatus({ tone: "err", text: "Enter a recipient account (e.g. k:...)." });
      return;
    }

    try {
      const tokenId = item["token-id"];
      setStatus({ tone: "info", text: `Transferring "${item.name}" to ${shortenAccount(recipient)}…` });
      let recipientGuard: Guard;
      try {
        const details = await localQuery(coin.details(recipient));
        recipientGuard = details.guard;
      } catch {
        if (recipient.startsWith("k:") && recipient.length > 2) {
          recipientGuard = keyset([recipient.slice(2)]);
        } else {
          throw new Error(`Could not resolve on-chain guard for "${recipient}"`);
        }
      }
      const tx = {{camel_name}}
        .transferNft(tokenId, wallet.account, recipient, recipientGuard)
        .signer(wallet.key, [
          coin.cap.GAS(),
          ledger.cap.TRANSFER(tokenId, wallet.account, recipient, decimal("1.0")),
        ]);
      const outcome = await send(tx, { estimateGas: true });
      setStatus(formatTxOutcome(`Transferred "${item.name}" to ${shortenAccount(recipient)}`, outcome));
      setTransferTo("");
      setActiveAction(null);
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  const refreshAll = useCallback(() => {
    void collectionsRead.refetch();
    void nftsRead.refetch();
  }, [collectionsRead, nftsRead]);

  return (
    <DappShell
      badge="Marmalade v2"
      icon="◆"
      subtitle="Mint 1-of-1 Marmalade v2 NFTs, manage collections, and trade atomically for KDA."
      connectOpen={connectOpen}
      onConnectOpenChange={setConnectOpen}
      status={status}
      onDismissStatus={() => setStatus(null)}
    >
      <section style={ui.statGrid} aria-label="Marketplace overview">
        <StatCard label="Collections" value={collections.length} sub="Marmalade v2 collections" />
        <StatCard label="Minted NFTs" value={nfts.length} sub="1-of-1 ledger tokens" />
        <StatCard label="Active Listings" value={listedCount} sub="Escrowed for KDA" />
        <StatCard
          label="Your NFTs"
          value={isConnected ? myNftsCount : "—"}
          sub={isConnected ? "Owned by connected wallet" : "Connect wallet"}
        />
      </section>

      <div style={ui.between}>
        <Tabs<ActiveTab>
          active={tab}
          onChange={setTab}
          items={[
            { id: "gallery", label: `Gallery & Market (${nfts.length})` },
            { id: "mint", label: "Mint NFT" },
            { id: "collections", label: `Collections (${collections.length})` },
          ]}
        />
        <button
          type="button"
          onClick={refreshAll}
          disabled={collectionsRead.isLoading || nftsRead.isLoading}
          style={ui.ghostBtn}
        >
          {collectionsRead.isLoading || nftsRead.isLoading ? "Refreshing…" : "Refresh"}
        </button>
      </div>

      {tab === "gallery" && (
        <section style={ui.card}>
          <div style={ui.cardHead}>
            <h2 style={ui.cardTitle}>NFT Gallery & Marketplace</h2>
            <Tabs<GalleryFilter>
              active={galleryFilter}
              onChange={setGalleryFilter}
              items={[
                { id: "all", label: `All (${nfts.length})` },
                { id: "listed", label: `For Sale (${listedCount})` },
                { id: "mine", label: `Owned by Me (${myNftsCount})` },
              ]}
            />
          </div>

          {nftsRead.error !== null ? (
            <div style={{ ...ui.empty, color: "#f87171", border: "1px dashed rgba(239, 68, 68, 0.35)" }}>
              {nftsRead.error.message}
            </div>
          ) : visibleNfts.length === 0 ? (
            <div style={ui.empty}>
              {nfts.length === 0
                ? "No NFTs minted yet. Create a collection and mint your first Marmalade v2 NFT."
                : "No NFTs match this filter."}
            </div>
          ) : (
            <div style={ui.grid2}>
              {visibleNfts.map((nft) => {
                const tokenId = nft["token-id"];
                const isOwner = address !== null && nft.owner === address;
                const colTitle = collectionNames.get(nft["collection-id"]) ?? "Collection";
                const isListingHere =
                  activeAction?.tokenId === tokenId && activeAction.mode === "list";
                const isTransferringHere =
                  activeAction?.tokenId === tokenId && activeAction.mode === "transfer";

                return (
                  <article key={tokenId} style={ui.item}>
                    <NftArtwork uri={nft.uri} tokenId={tokenId} name={nft.name} />
                    <div style={ui.between}>
                      <strong style={{ fontSize: 15 }}>{nft.name}</strong>
                      {nft.listed ? (
                        <span style={{ ...ui.badge, ...ui.badgeOk }}>
                          {formatDecimal(nft["listed-price"], { maxDecimals: 4 })} KDA
                        </span>
                      ) : (
                        <span style={ui.badge}>Unlisted</span>
                      )}
                    </div>

                    <div style={ui.row}>
                      <span style={{ ...ui.badge, ...ui.badgeAccent }}>{colTitle}</span>
                      <span style={ui.badge}>Royalty {formatRoyaltyPct(nft["royalty-rate"])}</span>
                      <span style={ui.badge}>
                        {isOwner ? "You own" : `Owner ${shortenAccount(nft.owner)}`}
                      </span>
                    </div>

                    <div style={{ ...ui.mono, color: "var(--dapp-muted, #a1a1aa)", fontSize: 11 }}>
                      {tokenId.slice(0, 26)}…
                    </div>

                    {isOwner && !nft.listed && (
                      <div style={ui.row}>
                        <button
                          type="button"
                          disabled={isPending}
                          onClick={() => {
                            setActiveAction(isListingHere ? null : { tokenId, mode: "list" });
                            setListPrice("10");
                          }}
                          style={ui.primaryBtn}
                        >
                          List for KDA
                        </button>
                        <button
                          type="button"
                          disabled={isPending}
                          onClick={() => {
                            setActiveAction(isTransferringHere ? null : { tokenId, mode: "transfer" });
                            setTransferTo("");
                          }}
                          style={ui.ghostBtn}
                        >
                          Transfer
                        </button>
                      </div>
                    )}

                    {isOwner && nft.listed && (
                      <div style={ui.row}>
                        <button
                          type="button"
                          disabled={isPending}
                          onClick={() => void handleCancelListing(nft)}
                          style={ui.dangerBtn}
                        >
                          Cancel Listing
                        </button>
                      </div>
                    )}

                    {!isOwner && nft.listed && (
                      <div style={ui.row}>
                        <button
                          type="button"
                          disabled={isPending}
                          onClick={() => void handleBuyNft(nft)}
                          style={ui.successBtn}
                        >
                          {isConnected
                            ? `Buy for ${formatDecimal(nft["listed-price"], { maxDecimals: 4 })} KDA`
                            : "Connect to Buy"}
                        </button>
                      </div>
                    )}

                    {isListingHere && (
                      <div style={{ ...ui.row, marginTop: 4 }}>
                        <input
                          type="number"
                          min="0.01"
                          step="0.1"
                          value={listPrice}
                          onChange={(e) => setListPrice(e.target.value)}
                          placeholder="Price in KDA"
                          aria-label={`Listing price for ${nft.name}`}
                          style={{ ...ui.input, flex: 1 }}
                        />
                        <button
                          type="button"
                          disabled={isPending}
                          onClick={() => void handleListNft(nft)}
                          style={ui.successBtn}
                        >
                          Confirm List
                        </button>
                      </div>
                    )}

                    {isTransferringHere && (
                      <div style={{ ...ui.row, marginTop: 4 }}>
                        <input
                          value={transferTo}
                          onChange={(e) => setTransferTo(e.target.value)}
                          placeholder="Recipient k:..."
                          aria-label={`Transfer recipient for ${nft.name}`}
                          style={{ ...ui.input, flex: 1 }}
                        />
                        <button
                          type="button"
                          disabled={isPending}
                          onClick={() => void handleTransferNft(nft)}
                          style={ui.primaryBtn}
                        >
                          Send NFT
                        </button>
                      </div>
                    )}
                  </article>
                );
              })}
            </div>
          )}
        </section>
      )}

      {tab === "mint" && (
        <section style={ui.card}>
          <div style={ui.cardHead}>
            <h2 style={ui.cardTitle}>Mint a 1-of-1 Marmalade v2 NFT</h2>
            <span style={{ ...ui.badge, ...ui.badgeAccent }}>Precision 0 · Non-Fungible</span>
          </div>

          {collections.length === 0 ? (
            <div style={ui.empty}>
              <p style={{ margin: "0 0 10px" }}>
                Create a Marmalade v2 collection first so your NFT can be bound to it.
              </p>
              <button type="button" onClick={() => setTab("collections")} style={ui.primaryBtn}>
                Go to Collections
              </button>
            </div>
          ) : (
            <form onSubmit={(e) => void handleMintNft(e)} style={ui.stack}>
              <div style={ui.grid2}>
                <div style={ui.fieldGroup}>
                  <label htmlFor="mint-collection" style={ui.label}>
                    Collection
                  </label>
                  <select
                    id="mint-collection"
                    value={activeCollectionId}
                    onChange={(e) => setSelectedColId(e.target.value)}
                    style={ui.input}
                  >
                    {collections.map((c) => (
                      <option key={c.id} value={c.id}>
                        {c.name} ({c.minted.toString()}/{c.size === 0n ? "∞" : c.size.toString()})
                      </option>
                    ))}
                  </select>
                </div>

                <div style={ui.fieldGroup}>
                  <label htmlFor="mint-name" style={ui.label}>
                    NFT Name
                  </label>
                  <input
                    id="mint-name"
                    value={nftName}
                    onChange={(e) => setNftName(e.target.value)}
                    placeholder="e.g. Prism Orb #01"
                    style={ui.input}
                  />
                </div>
              </div>

              <div style={ui.fieldGroup}>
                <span style={ui.label}>Artwork Preset or Custom URI</span>
                <div style={ui.row}>
                  {ART_PRESETS.map((preset) => (
                    <button
                      key={preset.id}
                      type="button"
                      onClick={() => setPresetId(preset.id)}
                      style={presetId === preset.id ? ui.primaryBtn : ui.ghostBtn}
                    >
                      {preset.label}
                    </button>
                  ))}
                  <button
                    type="button"
                    onClick={() => setPresetId("custom")}
                    style={presetId === "custom" ? ui.primaryBtn : ui.ghostBtn}
                  >
                    Custom URI
                  </button>
                </div>
                {presetId === "custom" && (
                  <input
                    value={customUri}
                    onChange={(e) => setCustomUri(e.target.value)}
                    placeholder="https://… or ipfs://… or data:image/svg+xml,…"
                    aria-label="Custom artwork URI"
                    style={{ ...ui.input, marginTop: 6 }}
                  />
                )}
              </div>

              <div style={ui.grid2}>
                <div style={ui.fieldGroup}>
                  <label htmlFor="mint-royalty" style={ui.label}>
                    Secondary Sale Royalty: <strong>{royaltyPct}%</strong>
                  </label>
                  <input
                    id="mint-royalty"
                    type="range"
                    min={0}
                    max={20}
                    step={1}
                    value={royaltyPct}
                    onChange={(e) => setRoyaltyPct(Number(e.target.value))}
                    style={{ width: "100%", accentColor: "var(--dapp-accent, #2563eb)" }}
                  />
                  <span style={ui.statSub}>
                    Paid automatically in KDA to the creator on every marketplace resale.
                  </span>
                </div>

                <div>
                  <NftArtwork
                    uri={resolvedMintUri}
                    tokenId={nftName || "preview"}
                    name={nftName || "Artwork preview"}
                  />
                </div>
              </div>

              <div style={ui.row}>
                <button type="submit" disabled={isPending} style={ui.primaryBtn}>
                  {isConnected ? (isPending ? "Signing…" : "Mint NFT") : "Connect & Mint"}
                </button>
              </div>
            </form>
          )}
        </section>
      )}

      {tab === "collections" && (
        <div style={ui.stack}>
          <section style={ui.card}>
            <div style={ui.cardHead}>
              <h2 style={ui.cardTitle}>Create Collection</h2>
              <span style={ui.badge}>marmalade-v2.collection-policy-v1</span>
            </div>
            <form onSubmit={(e) => void handleCreateCollection(e)} style={ui.row}>
              <div style={ui.fieldGroup}>
                <label htmlFor="col-name" style={ui.label}>
                  Collection Name
                </label>
                <input
                  id="col-name"
                  value={colName}
                  onChange={(e) => setColName(e.target.value)}
                  placeholder="e.g. Genesis Orbs"
                  style={ui.input}
                />
              </div>
              <div style={{ ...ui.fieldGroup, maxWidth: 160 }}>
                <label htmlFor="col-size" style={ui.label}>
                  Max Supply (0 = ∞)
                </label>
                <input
                  id="col-size"
                  type="number"
                  min="0"
                  step="1"
                  value={colSize}
                  onChange={(e) => setColSize(e.target.value)}
                  style={ui.input}
                />
              </div>
              <button
                type="submit"
                disabled={isPending}
                style={{ ...ui.primaryBtn, alignSelf: "flex-end" }}
              >
                {isConnected ? (isPending ? "Signing…" : "Create Collection") : "Connect & Create"}
              </button>
            </form>
          </section>

          <section style={ui.card}>
            <div style={ui.cardHead}>
              <h2 style={ui.cardTitle}>Registered Collections</h2>
              <span style={ui.badge}>{collections.length} total</span>
            </div>

            {collections.length === 0 ? (
              <div style={ui.empty}>No collections yet. Create your first collection above.</div>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                {collections.map((col) => (
                  <div
                    key={col.id}
                    style={{
                      ...ui.item,
                      flexDirection: "row",
                      alignItems: "center",
                      justifyContent: "space-between",
                      flexWrap: "wrap",
                    }}
                  >
                    <div>
                      <div style={{ fontWeight: 700, fontSize: 14 }}>{col.name}</div>
                      <div style={{ ...ui.mono, color: "var(--dapp-muted, #a1a1aa)", marginTop: 2 }}>
                        {col.id.slice(0, 32)}… · by {shortenAccount(col.creator)}
                      </div>
                    </div>
                    <div style={ui.row}>
                      <span style={{ ...ui.badge, ...ui.badgeAccent }}>
                        {col.minted.toString()} / {col.size === 0n ? "∞" : col.size.toString()} minted
                      </span>
                      <button
                        type="button"
                        onClick={() => {
                          setSelectedColId(col.id);
                          setTab("mint");
                        }}
                        style={ui.ghostBtn}
                      >
                        Mint Here
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </section>
        </div>
      )}
    </DappShell>
  );
}

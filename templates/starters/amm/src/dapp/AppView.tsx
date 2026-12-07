import { type FormEvent, useMemo, useState } from "react";
import {
  useAccount,
  useBalance,
  useLocalRead,
  useSendTransaction,
} from "@pact-toolbox/react";
import {
  type PactDecimal,
  compareDecimal,
  decimal,
  formatDecimal,
  keyset,
  shortenAccount,
} from "@pact-toolbox/wasm";

import { type Pool, type RemoveResult, coin, {{camel_name}} } from "../pact/index.js";
import { DappShell, StatCard, Tabs, type TxStatus, formatTxError, formatTxOutcome, ui } from "./ui.js";

type ActiveTab = "swap" | "liquidity";
type SwapDirection = "KDA_TO_TOKEN" | "TOKEN_TO_KDA";

const SLIPPAGE_PRESETS = [
  { label: "0.5%", bps: 50 },
  { label: "1%", bps: 100 },
  { label: "3%", bps: 300 },
] as const;

function parsePositiveDecimal(raw: string): string | null {
  const trimmed = raw.trim();
  if (!/^\d+(?:\.\d{1,12})?$/.test(trimmed)) return null;
  if (Number(trimmed) <= 0) return null;
  return trimmed.includes(".") ? trimmed : `${trimmed}.0`;
}

/** Applies a basis-points floor (`value * (10000 - bps) / 10000`) to at most 12 decimal places. */
function applySlippageFloor(rawDecimal: string, bps: number): string {
  const [intPart = "0", fracRaw = ""] = rawDecimal.trim().split(".");
  const scaled = BigInt(intPart + fracRaw.slice(0, 12).padEnd(12, "0"));
  const reduced = (scaled * BigInt(10_000 - bps)) / 10_000n;
  const digits = reduced.toString().padStart(13, "0");
  const whole = digits.slice(0, digits.length - 12);
  const frac = digits.slice(digits.length - 12).replace(/0+$/, "");
  return frac.length > 0 ? `${whole}.${frac}` : `${whole}.0`;
}

/** Multiplies a positive decimal string by `pct / 100`, floored to 12 decimals. */
function scalePercentFloor(rawDecimal: string, pct: number): string {
  const [intPart = "0", fracRaw = ""] = rawDecimal.trim().split(".");
  const scaled = BigInt(intPart + fracRaw.slice(0, 12).padEnd(12, "0"));
  const part = (scaled * BigInt(pct)) / 100n;
  const digits = part.toString().padStart(13, "0");
  const whole = digits.slice(0, digits.length - 12);
  const frac = digits.slice(digits.length - 12).replace(/0+$/, "");
  return frac.length > 0 ? `${whole}.${frac}` : `${whole}.0`;
}

export function AppView() {
  const { address, publicKey, isConnected } = useAccount();
  const { balance: kdaBalance } = useBalance();
  const { send, isPending } = useSendTransaction();

  const [connectOpen, setConnectOpen] = useState(false);
  const [activeTab, setActiveTab] = useState<ActiveTab>("swap");
  const [status, setStatus] = useState<TxStatus | null>(null);

  // Swap state
  const [direction, setDirection] = useState<SwapDirection>("KDA_TO_TOKEN");
  const [swapInput, setSwapInput] = useState("10");
  const [slippageBps, setSlippageBps] = useState<number>(100);

  // Liquidity state
  const [addKda, setAddKda] = useState("100");
  const [addToken, setAddToken] = useState("500");
  const [removeShares, setRemoveShares] = useState("");

  const symbol = {{camel_name}}.constants.TOKEN_SYMBOL;

  const poolRead = useLocalRead<Pool>(() => {{camel_name}}.poolStats(), []);
  const vaultAcctRead = useLocalRead<string>(() => {{camel_name}}.vaultAccount(), []);
  const tokenBalRead = useLocalRead<PactDecimal>(
    () => (address ? {{camel_name}}.tokenBalance(address) : null),
    [address],
  );
  const lpBalRead = useLocalRead<PactDecimal>(
    () => (address ? {{camel_name}}.lpBalance(address) : null),
    [address],
  );

  const pool = poolRead.data;
  const reserveKda = pool?.["reserve-kda"] ?? "0";
  const reserveToken = pool?.["reserve-token"] ?? "0";
  const totalLp = pool?.["total-lp"] ?? "0";
  const volumeKda = pool?.["volume-kda"] ?? "0";
  const swapCount = pool?.["swap-count"] ?? 0n;
  const hasLiquidity = compareDecimal(reserveKda, "0") === 1 && compareDecimal(reserveToken, "0") === 1;

  const parsedSwapIn = parsePositiveDecimal(swapInput);
  const quoteRead = useLocalRead<PactDecimal>(
    () => {
      if (!hasLiquidity || parsedSwapIn === null) return null;
      return direction === "KDA_TO_TOKEN"
        ? {{camel_name}}.quoteKdaToToken(decimal(parsedSwapIn))
        : {{camel_name}}.quoteTokenToKda(decimal(parsedSwapIn));
    },
    [hasLiquidity, parsedSwapIn, direction, reserveKda, reserveToken],
  );

  const quotedOut = quoteRead.data;
  const minOut = quotedOut !== null ? applySlippageFloor(quotedOut, slippageBps) : null;

  const spotPrice = useMemo(() => {
    const rk = Number(reserveKda);
    const rt = Number(reserveToken);
    if (!Number.isFinite(rk) || !Number.isFinite(rt) || rk <= 0 || rt <= 0) return null;
    return rt / rk;
  }, [reserveKda, reserveToken]);

  const priceImpactPct = useMemo(() => {
    if (!hasLiquidity || parsedSwapIn === null || quotedOut === null) return null;
    const rk = Number(reserveKda);
    const rt = Number(reserveToken);
    const dx = Number(parsedSwapIn);
    const dy = Number(quotedOut);
    if (rk <= 0 || rt <= 0 || dx <= 0 || dy <= 0) return null;
    const midOut = direction === "KDA_TO_TOKEN" ? dx * (rt / rk) : dx * (rk / rt);
    if (midOut <= 0) return null;
    return Math.max(0, ((midOut - dy) / midOut) * 100);
  }, [hasLiquidity, parsedSwapIn, quotedOut, reserveKda, reserveToken, direction]);

  const userTokenBal = tokenBalRead.data ?? "0";
  const userLpBal = lpBalRead.data ?? "0";
  const lowTokens = isConnected && compareDecimal(userTokenBal, "100") < 0;

  const removePreview = useMemo(() => {
    const parsed = parsePositiveDecimal(removeShares);
    const tlp = Number(totalLp);
    if (parsed === null || tlp <= 0) return null;
    const s = Number(parsed);
    const ratio = Math.min(1, s / tlp);
    return {
      kda: (Number(reserveKda) * ratio).toFixed(4),
      token: (Number(reserveToken) * ratio).toFixed(4),
    };
  }, [removeShares, totalLp, reserveKda, reserveToken]);

  function requireWallet(): { account: string; pubKey: string } | null {
    if (!isConnected || address === null || publicKey === null) {
      setConnectOpen(true);
      return null;
    }
    return { account: address, pubKey: publicKey };
  }

  async function handleFaucet() {
    const signer = requireWallet();
    if (!signer) return;
    setStatus({ tone: "info", text: `Minting 1,000 ${symbol} test tokens…` });
    try {
      const outcome = await send(
        {{camel_name}}
          .faucet(signer.account, keyset([signer.pubKey]), decimal("1000.0"))
          .signer(signer.pubKey, [coin.cap.GAS()]),
        { estimateGas: true },
      );
      setStatus(formatTxOutcome(`Minted 1,000 ${symbol} to your wallet`, outcome));
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  async function handleSwap(e: FormEvent) {
    e.preventDefault();
    const signer = requireWallet();
    if (!signer || !vaultAcctRead.data) return;
    if (!hasLiquidity) {
      setStatus({ tone: "err", text: "Pool has no liquidity yet. Seed reserves in the Liquidity tab first." });
      return;
    }
    if (parsedSwapIn === null || minOut === null) {
      setStatus({ tone: "err", text: "Enter a valid positive amount to swap." });
      return;
    }

    const inDec = decimal(parsedSwapIn);
    const minOutDec = decimal(minOut);
    const guard = keyset([signer.pubKey]);
    const isKdaIn = direction === "KDA_TO_TOKEN";

    setStatus({
      tone: "info",
      text: `Swapping ${formatDecimal(parsedSwapIn)} ${isKdaIn ? "KDA" : symbol}…`,
    });
    try {
      const tx = isKdaIn
        ? {{camel_name}}
            .swapKdaForToken(signer.account, guard, inDec, minOutDec)
            .signer(signer.pubKey, [coin.cap.GAS(), coin.cap.TRANSFER(signer.account, vaultAcctRead.data, inDec)])
        : {{camel_name}}
            .swapTokenForKda(signer.account, guard, inDec, minOutDec)
            .signer(signer.pubKey, [coin.cap.GAS(), {{camel_name}}.cap.USER_AUTH(signer.account)]);

      const outcome = await send<PactDecimal>(tx, { estimateGas: true });
      setStatus(
        formatTxOutcome(
          `Swapped ${formatDecimal(parsedSwapIn)} ${isKdaIn ? "KDA" : symbol} → ${formatDecimal(outcome.data, { maxDecimals: 4 })} ${isKdaIn ? symbol : "KDA"}`,
          outcome,
        ),
      );
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  async function handleAddLiquidity(e: FormEvent) {
    e.preventDefault();
    const signer = requireWallet();
    if (!signer || !vaultAcctRead.data) return;
    const kdaAmt = parsePositiveDecimal(addKda);
    const tokAmt = parsePositiveDecimal(addToken);
    if (kdaAmt === null || tokAmt === null) {
      setStatus({ tone: "err", text: "Enter positive KDA and token amounts." });
      return;
    }
    const kdaDec = decimal(kdaAmt);
    const tokDec = decimal(tokAmt);
    setStatus({ tone: "info", text: `Adding ${kdaAmt} KDA + ${tokAmt} ${symbol} liquidity…` });
    try {
      const outcome = await send<PactDecimal>(
        {{camel_name}}
          .addLiquidity(signer.account, keyset([signer.pubKey]), kdaDec, tokDec)
          .signer(signer.pubKey, [
            coin.cap.GAS(),
            coin.cap.TRANSFER(signer.account, vaultAcctRead.data, kdaDec),
            {{camel_name}}.cap.USER_AUTH(signer.account),
          ]),
        { estimateGas: true },
      );
      setStatus(
        formatTxOutcome(
          `Added liquidity (+${formatDecimal(outcome.data, { maxDecimals: 4 })} LP shares)`,
          outcome,
        ),
      );
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  async function handleRemoveLiquidity(e: FormEvent) {
    e.preventDefault();
    const signer = requireWallet();
    if (!signer) return;
    const sharesAmt = parsePositiveDecimal(removeShares);
    if (sharesAmt === null) {
      setStatus({ tone: "err", text: "Enter a positive LP share amount to burn." });
      return;
    }
    setStatus({ tone: "info", text: `Removing ${sharesAmt} LP shares…` });
    try {
      const outcome = await send<RemoveResult>(
        {{camel_name}}
          .removeLiquidity(signer.account, decimal(sharesAmt))
          .signer(signer.pubKey, [coin.cap.GAS(), {{camel_name}}.cap.USER_AUTH(signer.account)]),
        { estimateGas: true },
      );
      setRemoveShares("");
      setStatus(
        formatTxOutcome(
          `Withdrew ${formatDecimal(outcome.data["kda-out"], { maxDecimals: 4 })} KDA + ${formatDecimal(outcome.data["token-out"], { maxDecimals: 4 })} ${symbol}`,
          outcome,
        ),
      );
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  function matchRatioFromKda() {
    if (spotPrice === null) return;
    const k = Number(addKda);
    if (!Number.isFinite(k) || k <= 0) return;
    setAddToken((k * spotPrice).toFixed(4));
  }

  const inSymbol = direction === "KDA_TO_TOKEN" ? "KDA" : symbol;
  const outSymbol = direction === "KDA_TO_TOKEN" ? symbol : "KDA";

  return (
    <DappShell
      icon="XY"
      badge="x·y = k DEX"
      subtitle={`Constant-product KDA / ${symbol} automated market maker with 0.3% LP fee and slippage protection.`}
      connectOpen={connectOpen}
      onConnectOpenChange={setConnectOpen}
      status={status}
      onDismissStatus={() => setStatus(null)}
    >
      <div style={ui.statGrid}>
        <StatCard
          label="KDA Reserve"
          value={`${formatDecimal(reserveKda, { maxDecimals: 4 })} KDA`}
          sub={vaultAcctRead.data ? `Vault ${shortenAccount(vaultAcctRead.data)}` : "Pool vault"}
        />
        <StatCard
          label={`${symbol} Reserve`}
          value={`${formatDecimal(reserveToken, { maxDecimals: 4 })} ${symbol}`}
          sub="Paired demo token"
        />
        <StatCard
          label="Spot Price"
          value={spotPrice !== null ? `${spotPrice.toFixed(4)} ${symbol}` : "No liquidity"}
          sub={spotPrice !== null ? "per 1 KDA" : "Seed pool in Liquidity"}
        />
        <StatCard
          label="Total LP / Volume"
          value={`${formatDecimal(totalLp, { maxDecimals: 2 })} LP`}
          sub={`${formatDecimal(volumeKda, { maxDecimals: 2 })} KDA vol · ${swapCount.toString()} swaps`}
        />
      </div>

      <div style={ui.card}>
        <div style={ui.between}>
          <div style={ui.row}>
            <span style={ui.cardTitle}>Your Balances</span>
            <span style={ui.badge}>
              {kdaBalance !== null ? `${formatDecimal(kdaBalance, { maxDecimals: 4 })} KDA` : "— KDA"}
            </span>
            <span style={{ ...ui.badge, ...(lowTokens ? ui.badgeWarn : ui.badgeOk) }}>
              {isConnected ? `${formatDecimal(userTokenBal, { maxDecimals: 4 })} ${symbol}` : `— ${symbol}`}
            </span>
            <span style={{ ...ui.badge, ...ui.badgeAccent }}>
              {isConnected ? `${formatDecimal(userLpBal, { maxDecimals: 4 })} LP` : "— LP"}
            </span>
          </div>
          <button
            type="button"
            style={lowTokens || !isConnected ? ui.primaryBtn : ui.ghostBtn}
            disabled={isPending}
            onClick={() => void handleFaucet()}
          >
            {isPending ? "Minting…" : `Mint 1,000 ${symbol} (Faucet)`}
          </button>
        </div>
      </div>

      <div style={ui.between}>
        <Tabs<ActiveTab>
          active={activeTab}
          onChange={setActiveTab}
          items={[
            { id: "swap", label: "Swap" },
            { id: "liquidity", label: "Liquidity" },
          ]}
        />
        <span style={ui.muted}>0.3% fee stays in reserves for LPs</span>
      </div>

      {activeTab === "swap" && (
        <form onSubmit={handleSwap} style={ui.card}>
          <div style={ui.cardHead}>
            <h2 style={ui.cardTitle}>
              Swap {inSymbol} → {outSymbol}
            </h2>
            <button
              type="button"
              style={ui.ghostBtn}
              onClick={() =>
                setDirection((d) => (d === "KDA_TO_TOKEN" ? "TOKEN_TO_KDA" : "KDA_TO_TOKEN"))
              }
            >
              ⇅ Flip Direction
            </button>
          </div>

          {!hasLiquidity && (
            <div style={{ ...ui.status, ...ui.statusInfo }}>
              <span>
                The pool is empty. Mint test {symbol} above and seed initial reserves in the{" "}
                <strong>Liquidity</strong> tab to enable swaps.
              </span>
              <button type="button" style={ui.ghostBtn} onClick={() => setActiveTab("liquidity")}>
                Go to Liquidity
              </button>
            </div>
          )}

          <div style={ui.grid2}>
            <label style={ui.fieldGroup}>
              <span style={ui.label}>You Pay ({inSymbol})</span>
              <input
                style={ui.input}
                value={swapInput}
                onChange={(e) => setSwapInput(e.target.value)}
                placeholder="10.0"
              />
            </label>
            <div style={ui.fieldGroup}>
              <span style={ui.label}>Estimated Output ({outSymbol})</span>
              <div style={{ ...ui.input, display: "flex", alignItems: "center", justifyContent: "space-between" }}>
                <strong>
                  {quotedOut !== null
                    ? `${formatDecimal(quotedOut, { maxDecimals: 6 })} ${outSymbol}`
                    : quoteRead.isLoading
                      ? "Quoting…"
                      : "—"}
                </strong>
                {priceImpactPct !== null && (
                  <span
                    style={{
                      ...ui.badge,
                      ...(priceImpactPct > 5
                        ? ui.badgeErr
                        : priceImpactPct > 1.5
                          ? ui.badgeWarn
                          : ui.badgeOk),
                    }}
                  >
                    {priceImpactPct.toFixed(2)}% impact
                  </span>
                )}
              </div>
            </div>
          </div>

          <div style={ui.between}>
            <div style={ui.row}>
              <span style={ui.label}>Slippage Tolerance:</span>
              {SLIPPAGE_PRESETS.map((preset) => (
                <button
                  key={preset.bps}
                  type="button"
                  style={slippageBps === preset.bps ? ui.primaryBtn : ui.ghostBtn}
                  onClick={() => setSlippageBps(preset.bps)}
                >
                  {preset.label}
                </button>
              ))}
            </div>
            {minOut !== null && (
              <span style={ui.muted}>
                Min received: <strong>{formatDecimal(minOut, { maxDecimals: 6 })} {outSymbol}</strong>
              </span>
            )}
          </div>

          <div style={ui.between}>
            <span style={ui.muted}>
              Constant-product formula guarantees <span style={ui.mono}>x · y ≥ k</span> on every trade.
            </span>
            <button
              type="submit"
              style={ui.primaryBtn}
              disabled={isPending || !hasLiquidity || quotedOut === null}
            >
              {isPending ? "Swapping…" : `Swap ${inSymbol} for ${outSymbol}`}
            </button>
          </div>
        </form>
      )}

      {activeTab === "liquidity" && (
        <div style={ui.grid2}>
          <form onSubmit={handleAddLiquidity} style={ui.card}>
            <div style={ui.cardHead}>
              <h2 style={ui.cardTitle}>Add Liquidity</h2>
              {spotPrice !== null && (
                <button type="button" style={ui.ghostBtn} onClick={matchRatioFromKda}>
                  Match Ratio
                </button>
              )}
            </div>
            <p style={ui.muted}>
              {spotPrice !== null
                ? `Current pool ratio: 1 KDA ≈ ${spotPrice.toFixed(4)} ${symbol}.`
                : `You are seeding the initial price ratio for KDA / ${symbol}.`}
            </p>
            <label style={ui.fieldGroup}>
              <span style={ui.label}>KDA Amount</span>
              <input
                style={ui.input}
                value={addKda}
                onChange={(e) => setAddKda(e.target.value)}
                placeholder="100.0"
              />
            </label>
            <label style={ui.fieldGroup}>
              <span style={ui.label}>{symbol} Amount</span>
              <input
                style={ui.input}
                value={addToken}
                onChange={(e) => setAddToken(e.target.value)}
                placeholder="500.0"
              />
            </label>
            <button type="submit" style={ui.primaryBtn} disabled={isPending}>
              {isPending ? "Adding…" : "Add Liquidity"}
            </button>
          </form>

          <form onSubmit={handleRemoveLiquidity} style={ui.card}>
            <div style={ui.cardHead}>
              <h2 style={ui.cardTitle}>Remove Liquidity</h2>
              <span style={ui.badge}>
                {formatDecimal(userLpBal, { maxDecimals: 4 })} LP
              </span>
            </div>
            <p style={ui.muted}>
              Burn LP shares to withdraw your proportional share of KDA and {symbol} reserves.
            </p>
            <div style={ui.row}>
              {[25, 50, 100].map((pct) => (
                <button
                  key={pct}
                  type="button"
                  style={ui.ghostBtn}
                  disabled={compareDecimal(userLpBal, "0") <= 0}
                  onClick={() => setRemoveShares(scalePercentFloor(userLpBal, pct))}
                >
                  {pct}%
                </button>
              ))}
            </div>
            <label style={ui.fieldGroup}>
              <span style={ui.label}>LP Shares to Burn</span>
              <input
                style={ui.input}
                value={removeShares}
                onChange={(e) => setRemoveShares(e.target.value)}
                placeholder="0.0"
              />
            </label>
            {removePreview && (
              <span style={ui.muted}>
                Est. return: <strong>{removePreview.kda} KDA</strong> +{" "}
                <strong>{removePreview.token} {symbol}</strong>
              </span>
            )}
            <button
              type="submit"
              style={ui.dangerBtn}
              disabled={isPending || compareDecimal(userLpBal, "0") <= 0}
            >
              {isPending ? "Removing…" : "Remove Liquidity"}
            </button>
          </form>
        </div>
      )}
    </DappShell>
  );
}

import { type FormEvent, useEffect, useMemo, useState } from "react";
import { useAccount, useLocalRead, useSendTransaction } from "@pact-toolbox/react";
import { decimal, formatDecimal, keyset, parseTime, shortenAccount, timeFromNow } from "@pact-toolbox/wasm";

import { coin, {{camel_name}}, type EscrowRecord } from "../pact/index.js";
import { DappShell, StatCard, Tabs, type TxStatus, formatTxError, formatTxOutcome, ui } from "./ui.js";

type ViewTab = "escrows" | "create";
type FilterKind = "all" | "open" | "mine" | "settled";

const DEADLINE_OPTIONS: readonly { readonly label: string; readonly seconds: number }[] = [
  { label: "1 min", seconds: 60 },
  { label: "10 min", seconds: 600 },
  { label: "1 hour", seconds: 3_600 },
  { label: "24 hours", seconds: 86_400 },
];

function sumDecimalsExact(values: readonly string[]): string {
  if (values.length === 0) return "0";
  let maxScale = 0;
  const parsed: { readonly int: string; readonly frac: string }[] = [];
  for (const raw of values) {
    const match = /^(\d+)(?:\.(\d+))?$/.exec(raw.trim());
    if (!match) continue;
    const frac = (match[2] ?? "").replace(/0+$/, "");
    if (frac.length > maxScale) maxScale = frac.length;
    parsed.push({ int: match[1] ?? "0", frac });
  }
  if (parsed.length === 0) return "0";
  let total = 0n;
  for (const item of parsed) {
    total += BigInt(item.int + item.frac.padEnd(maxScale, "0"));
  }
  if (total === 0n) return "0";
  const digits = total.toString().padStart(maxScale + 1, "0");
  if (maxScale === 0) return digits;
  const intPart = digits.slice(0, digits.length - maxScale);
  const fracPart = digits.slice(digits.length - maxScale).replace(/0+$/, "");
  return fracPart.length > 0 ? `${intPart}.${fracPart}` : intPart;
}

function formatCountdown(deadlineMs: number, nowMs: number): string {
  const diffSec = Math.floor((deadlineMs - nowMs) / 1000);
  if (diffSec <= 0) return "Deadline passed";
  const hours = Math.floor(diffSec / 3600);
  const mins = Math.floor((diffSec % 3600) / 60);
  const secs = diffSec % 60;
  if (hours > 0) return `${hours}h ${mins}m left`;
  if (mins > 0) return `${mins}m ${secs}s left`;
  return `${secs}s left`;
}

function parseKAccountKey(account: string): string | null {
  const trimmed = account.trim();
  if (/^k:[0-9a-fA-F]{64}$/.test(trimmed)) {
    return trimmed.slice(2);
  }
  return null;
}

function statusBadgeStyle(status: string) {
  if (status === "released") return { ...ui.badge, ...ui.badgeOk };
  if (status === "refunded") return { ...ui.badge, ...ui.badgeErr };
  return { ...ui.badge, ...ui.badgeWarn };
}

export function AppView() {
  const { address, publicKey, isConnected } = useAccount();
  const { send, isPending } = useSendTransaction();

  const [tab, setTab] = useState<ViewTab>("escrows");
  const [filter, setFilter] = useState<FilterKind>("all");
  const [connectOpen, setConnectOpen] = useState(false);
  const [status, setStatus] = useState<TxStatus | null>(null);
  const [activePactId, setActivePactId] = useState<string | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const [seller, setSeller] = useState("");
  const [amount, setAmount] = useState("10");
  const [memo, setMemo] = useState("");
  const [durationSec, setDurationSec] = useState(600);

  useEffect(() => {
    const timer = setInterval(() => setNowMs(Date.now()), 1_000);
    return () => clearInterval(timer);
  }, []);

  const vaultRead = useLocalRead(() => {{camel_name}}.vaultAccount(), []);
  const escrowsRead = useLocalRead(() => {{camel_name}}.listEscrows(), [], { keepPreviousData: true });

  const escrows: readonly EscrowRecord[] = escrowsRead.data ?? [];
  const vaultAccount = vaultRead.data;

  const stats = useMemo(() => {
    const open = escrows.filter((e) => e.status === "open");
    const completed = escrows.filter((e) => e.status === "released");
    const lockedKda = sumDecimalsExact(open.map((e) => e.amount));
    const isBuyer = address !== null && escrows.some((e) => e.buyer === address);
    const isSeller = address !== null && escrows.some((e) => e.seller === address);
    const mineCount =
      address !== null ? escrows.filter((e) => e.buyer === address || e.seller === address).length : 0;
    const role = !isConnected
      ? "Disconnected"
      : isBuyer && isSeller
        ? "Buyer & Seller"
        : isBuyer
          ? "Buyer"
          : isSeller
            ? "Seller"
            : "Observer";
    return { openCount: open.length, lockedKda, completedCount: completed.length, role, mineCount };
  }, [escrows, address, isConnected]);

  const visibleEscrows = useMemo(() => {
    const filtered = escrows.filter((e) => {
      if (filter === "open") return e.status === "open";
      if (filter === "settled") return e.status !== "open";
      if (filter === "mine") return address !== null && (e.buyer === address || e.seller === address);
      return true;
    });
    return [...filtered].sort((a, b) => {
      if (a.status === "open" && b.status !== "open") return -1;
      if (a.status !== "open" && b.status === "open") return 1;
      return parseTime(b.deadline).getTime() - parseTime(a.deadline).getTime();
    });
  }, [escrows, filter, address]);

  const handleCreate = async (event: FormEvent) => {
    event.preventDefault();
    if (!address || !publicKey) {
      setConnectOpen(true);
      return;
    }
    if (!vaultAccount) {
      setStatus({ tone: "err", text: "Escrow vault address is not loaded yet." });
      return;
    }
    const sellerAcct = seller.trim();
    const sellerKey = parseKAccountKey(sellerAcct);
    if (sellerKey === null) {
      setStatus({ tone: "err", text: "Enter a valid k:<64-hex> seller account." });
      return;
    }
    if (sellerAcct === address) {
      setStatus({ tone: "err", text: "Buyer and seller must be different accounts." });
      return;
    }
    let parsedAmount;
    try {
      parsedAmount = decimal(amount.trim());
    } catch {
      setStatus({ tone: "err", text: "Enter a valid positive KDA amount." });
      return;
    }
    if (Number(parsedAmount) <= 0) {
      setStatus({ tone: "err", text: "Escrow amount must be greater than zero." });
      return;
    }
    const maxMemo = Number({{camel_name}}.constants.MAX_MEMO_LENGTH);
    if ([...memo.trim()].length > maxMemo) {
      setStatus({ tone: "err", text: `Memo must be at most ${maxMemo} characters.` });
      return;
    }

    setStatus({ tone: "info", text: "Locking KDA in escrow vault…" });
    try {
      const deadline = timeFromNow(durationSec);
      const tx = {{camel_name}}.pact
        .trade(
          address,
          keyset([publicKey]),
          sellerAcct,
          keyset([sellerKey]),
          parsedAmount,
          memo.trim() || "OTC KDA Escrow",
          deadline,
        )
        .signer(publicKey, [coin.cap.GAS(), coin.cap.TRANSFER(address, vaultAccount, parsedAmount)]);
      const outcome = await send(tx, { estimateGas: true });
      setStatus(formatTxOutcome(`Locked ${formatDecimal(parsedAmount, { minDecimals: 2, maxDecimals: 4 })} KDA in escrow`, outcome));
      setSeller("");
      setAmount("10");
      setMemo("");
      setTab("escrows");
    } catch (err) {
      setStatus(formatTxError(err));
    }
  };

  const handleRelease = async (record: EscrowRecord) => {
    if (!address || !publicKey) {
      setConnectOpen(true);
      return;
    }
    const pactId = record["pact-id"];
    setActivePactId(pactId);
    setStatus({ tone: "info", text: "Releasing escrowed KDA to seller…" });
    try {
      const tx = {{camel_name}}.pact.trade
        .continue(pactId, 1)
        .signer(publicKey, [coin.cap.GAS(), {{camel_name}}.cap.BUYER_AUTH(pactId)]);
      const outcome = await send(tx, { estimateGas: true });
      setStatus(
        formatTxOutcome(
          `Released ${formatDecimal(record.amount, { minDecimals: 2, maxDecimals: 4 })} KDA to ${shortenAccount(record.seller)}`,
          outcome,
        ),
      );
    } catch (err) {
      setStatus(formatTxError(err));
    } finally {
      setActivePactId(null);
    }
  };

  const handleRefund = async (record: EscrowRecord) => {
    if (!address || !publicKey) {
      setConnectOpen(true);
      return;
    }
    const pactId = record["pact-id"];
    setActivePactId(pactId);
    setStatus({ tone: "info", text: "Rolling back expired escrow to refund KDA…" });
    try {
      const tx = {{camel_name}}.pact.trade
        .rollback(pactId, 0)
        .signer(publicKey, [coin.cap.GAS(), {{camel_name}}.cap.BUYER_AUTH(pactId)]);
      const outcome = await send(tx, { estimateGas: true });
      setStatus(
        formatTxOutcome(
          `Refunded ${formatDecimal(record.amount, { minDecimals: 2, maxDecimals: 4 })} KDA back to buyer`,
          outcome,
        ),
      );
    } catch (err) {
      setStatus(formatTxError(err));
    } finally {
      setActivePactId(null);
    }
  };

  return (
    <DappShell
      badge="Defpact Escrow"
      icon="ES"
      subtitle="Two-step KDA OTC escrow backed by a Pact capability-guarded vault"
      connectOpen={connectOpen}
      onConnectOpenChange={setConnectOpen}
      status={status}
      onDismissStatus={() => setStatus(null)}
    >
      <section style={ui.statGrid} aria-label="Escrow overview">
        <StatCard
          label="Active Escrows"
          value={stats.openCount}
          sub={`${escrows.length} total trades`}
        />
        <StatCard
          label="Total KDA Locked"
          value={`${formatDecimal(stats.lockedKda, { minDecimals: 2, maxDecimals: 4 })} KDA`}
          sub={vaultAccount ? `Vault ${shortenAccount(vaultAccount)}` : "Loading vault…"}
        />
        <StatCard
          label="Completed Trades"
          value={stats.completedCount}
          sub="Released to sellers"
        />
        <StatCard
          label="Your Role"
          value={stats.role}
          sub={isConnected ? `${stats.mineCount} involving you` : "Connect a wallet"}
        />
      </section>

      <div style={ui.between}>
        <Tabs
          items={[
            { id: "escrows", label: `Escrows (${escrows.length})` },
            { id: "create", label: "New Escrow" },
          ]}
          active={tab}
          onChange={setTab}
        />
        {tab === "escrows" && (
          <div style={ui.row}>
            {(["all", "open", "mine", "settled"] as const).map((kind) => (
              <button
                key={kind}
                type="button"
                onClick={() => setFilter(kind)}
                style={{
                  ...ui.ghostBtn,
                  ...(filter === kind ? { border: "1px solid var(--dapp-accent, #2563eb)", color: "#60a5fa" } : {}),
                }}
              >
                {kind === "all" ? "All" : kind === "open" ? "Open" : kind === "mine" ? "Mine" : "Settled"}
              </button>
            ))}
          </div>
        )}
      </div>

      {tab === "create" ? (
        <form style={ui.card} onSubmit={(e) => void handleCreate(e)}>
          <div style={ui.cardHead}>
            <h2 style={ui.cardTitle}>Open a Two-Step KDA Escrow</h2>
            {vaultAccount && <span style={{ ...ui.badge, ...ui.mono }}>Vault: {shortenAccount(vaultAccount)}</span>}
          </div>
          <p style={ui.muted}>
            Step 0 locks your KDA inside this module&apos;s capability-guarded vault. Release step 1 once the seller
            delivers, or roll back step 0 after the deadline to reclaim your KDA.
          </p>

          <div style={ui.fieldGroup}>
            <label htmlFor="escrow-seller" style={ui.label}>
              Seller account (k:…)
            </label>
            <input
              id="escrow-seller"
              type="text"
              value={seller}
              onChange={(e) => setSeller(e.target.value)}
              placeholder="k:6be2f485a7af75fedb4b7f153a903f7e6000ca4aa501179c91a2450b777bd2a7"
              style={{ ...ui.input, ...ui.mono }}
              required
            />
          </div>

          <div style={ui.grid2}>
            <div style={ui.fieldGroup}>
              <label htmlFor="escrow-amount" style={ui.label}>
                Amount (KDA)
              </label>
              <input
                id="escrow-amount"
                type="text"
                inputMode="decimal"
                value={amount}
                onChange={(e) => setAmount(e.target.value)}
                placeholder="10.0"
                style={ui.input}
                required
              />
            </div>

            <div style={ui.fieldGroup}>
              <span style={ui.label}>Refund timeout deadline</span>
              <div style={ui.row}>
                {DEADLINE_OPTIONS.map((opt) => (
                  <button
                    key={opt.seconds}
                    type="button"
                    onClick={() => setDurationSec(opt.seconds)}
                    style={{
                      ...ui.ghostBtn,
                      ...(durationSec === opt.seconds
                        ? { border: "1px solid var(--dapp-accent, #2563eb)", color: "#60a5fa" }
                        : {}),
                    }}
                  >
                    {opt.label}
                  </button>
                ))}
              </div>
            </div>
          </div>

          <div style={ui.fieldGroup}>
            <label htmlFor="escrow-memo" style={ui.label}>
              Trade memo
            </label>
            <input
              id="escrow-memo"
              type="text"
              value={memo}
              onChange={(e) => setMemo(e.target.value)}
              placeholder="e.g. Hardware wallet OTC delivery"
              maxLength={160}
              style={ui.input}
            />
          </div>

          <div style={ui.between}>
            <span style={ui.muted}>
              {isConnected ? `Funding from ${shortenAccount(address ?? "")}` : "Connect a wallet to fund this escrow"}
            </span>
            <button type="submit" disabled={isPending} style={ui.primaryBtn}>
              {isPending ? "Signing…" : isConnected ? "Lock KDA in Escrow" : "Connect Wallet"}
            </button>
          </div>
        </form>
      ) : (
        <section style={ui.card} aria-label="Escrow trades">
          <div style={ui.cardHead}>
            <h2 style={ui.cardTitle}>Escrow Trades</h2>
            <button
              type="button"
              onClick={() => void escrowsRead.refetch()}
              disabled={escrowsRead.isLoading}
              style={ui.ghostBtn}
            >
              {escrowsRead.isLoading ? "Refreshing…" : "Refresh"}
            </button>
          </div>

          {escrowsRead.error !== null && (
            <p style={{ ...ui.muted, color: "#f87171" }}>Failed to load escrows: {escrowsRead.error.message}</p>
          )}

          {visibleEscrows.length === 0 ? (
            <div style={ui.empty}>
              <p style={{ margin: "0 0 10px" }}>No escrows match this view yet.</p>
              <button type="button" onClick={() => setTab("create")} style={ui.primaryBtn}>
                Open First Escrow
              </button>
            </div>
          ) : (
            visibleEscrows.map((record) => {
              const pactId = record["pact-id"];
              const deadlineMs = parseTime(record.deadline).getTime();
              const isExpired = nowMs >= deadlineMs;
              const isBuyer = address !== null && record.buyer === address;
              const isSeller = address !== null && record.seller === address;
              const busy = isPending && activePactId === pactId;

              return (
                <article key={pactId} style={ui.item}>
                  <div style={ui.between}>
                    <div style={ui.row}>
                      <strong style={{ fontSize: 14 }}>{record.memo || "OTC Escrow"}</strong>
                      <span style={statusBadgeStyle(record.status)}>{record.status}</span>
                      {isBuyer && <span style={{ ...ui.badge, ...ui.badgeAccent }}>You: Buyer</span>}
                      {isSeller && <span style={{ ...ui.badge, ...ui.badgeAccent }}>You: Seller</span>}
                    </div>
                    <strong style={{ fontSize: 15, fontVariantNumeric: "tabular-nums" }}>
                      {formatDecimal(record.amount, { minDecimals: 2, maxDecimals: 4 })} KDA
                    </strong>
                  </div>

                  <div style={{ ...ui.between, fontSize: 12, color: "var(--dapp-muted, #a1a1aa)" }}>
                    <span style={ui.mono}>
                      Buyer {shortenAccount(record.buyer)} → Seller {shortenAccount(record.seller)}
                    </span>
                    <span>
                      {record.status === "open"
                        ? formatCountdown(deadlineMs, nowMs)
                        : `Deadline ${parseTime(record.deadline).toLocaleString()}`}
                    </span>
                  </div>

                  <div style={ui.between}>
                    <span style={{ ...ui.mono, color: "var(--dapp-muted, #a1a1aa)" }}>
                      Pact {pactId.slice(0, 14)}…
                    </span>
                    {record.status === "open" && (
                      <div style={ui.row}>
                        {isBuyer ? (
                          <>
                            <button
                              type="button"
                              disabled={isPending}
                              onClick={() => void handleRelease(record)}
                              style={ui.successBtn}
                            >
                              {busy ? "Working…" : "Release to Seller"}
                            </button>
                            <button
                              type="button"
                              disabled={isPending || !isExpired}
                              onClick={() => void handleRefund(record)}
                              style={{ ...ui.dangerBtn, opacity: isExpired ? 1 : 0.45 }}
                              title={
                                isExpired
                                  ? "Roll back step 0 and refund KDA to buyer"
                                  : `Refund unlocks after ${formatCountdown(deadlineMs, nowMs)}`
                              }
                            >
                              {isExpired ? "Refund Buyer" : "Refund Locked"}
                            </button>
                          </>
                        ) : (
                          <span style={ui.badge}>Awaiting buyer decision</span>
                        )}
                      </div>
                    )}
                  </div>
                </article>
              );
            })
          )}
        </section>
      )}
    </DappShell>
  );
}

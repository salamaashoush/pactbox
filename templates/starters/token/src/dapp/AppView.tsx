import { type FormEvent, useCallback, useEffect, useMemo, useState } from "react";
import { useAccount, useLocalRead, usePact, useSendTransaction } from "@pact-toolbox/react";
import {
  type Guard,
  type PactDecimal,
  compareDecimal,
  decimal,
  formatDecimal,
  keyset,
  shortenAccount,
} from "@pact-toolbox/wasm";

import { coin, {{camel_name}} } from "../pact/index.js";
import type { AccountSummary } from "../pact/{{name}}.js";
import { DappShell, StatCard, Tabs, type TxStatus, formatTxError, formatTxOutcome, ui } from "./ui.js";

type Panel = "transfer" | "xchain" | "supply" | "holders";
type XchainStage = "idle" | "debit" | "spv" | "redeem" | "done" | "error";

const PRECISION = Number({{camel_name}}.constants.PRECISION);

function parsePositiveAmount(raw: string): PactDecimal | null {
  const trimmed = raw.trim();
  if (trimmed.length === 0) return null;
  try {
    const parsed = decimal(trimmed);
    return compareDecimal(parsed, "0") > 0 ? parsed : null;
  } catch {
    return null;
  }
}

function guardForAccount(account: string, selfAddress: string | null, selfKey: string | null): Guard | null {
  const trimmed = account.trim();
  if (trimmed.startsWith("k:") && trimmed.length > 2) {
    return keyset([trimmed.slice(2)]);
  }
  if (selfAddress !== null && trimmed === selfAddress && selfKey !== null) {
    return keyset([selfKey]);
  }
  return null;
}

function formatToken(raw: string | null | undefined): string {
  if (raw === null || raw === undefined) return "0.00";
  try {
    return formatDecimal(raw, { minDecimals: 2, maxDecimals: 6 });
  } catch {
    return raw;
  }
}

export function AppView() {
  const { client, network, chainId, chains, setChainId, chainRevision } = usePact();
  const { address, publicKey, isConnected } = useAccount();
  const { send, isPending } = useSendTransaction();

  const [connectOpen, setConnectOpen] = useState(false);
  const [panel, setPanel] = useState<Panel>("transfer");
  const [status, setStatus] = useState<TxStatus | null>(null);

  // Transfer form state
  const [transferTo, setTransferTo] = useState("");
  const [transferAmount, setTransferAmount] = useState("");

  // Cross-chain form state
  const otherChains = useMemo(() => chains.filter((c) => c !== chainId), [chains, chainId]);
  const [targetChain, setTargetChain] = useState<string>(() => otherChains[0] ?? "");
  const [xchainTo, setXchainTo] = useState("");
  const [xchainAmount, setXchainAmount] = useState("");
  const [xchainStage, setXchainStage] = useState<XchainStage>("idle");
  const [xchainDetail, setXchainDetail] = useState<string | null>(null);

  useEffect(() => {
    if (!otherChains.includes(targetChain)) {
      setTargetChain(otherChains[0] ?? "");
    }
  }, [otherChains, targetChain]);

  // Mint / Burn form state
  const [mintTo, setMintTo] = useState("");
  const [mintAmount, setMintAmount] = useState("");
  const [burnAmount, setBurnAmount] = useState("");

  // Active chain reads
  const supplyRead = useLocalRead<PactDecimal>(() => {{camel_name}}.totalSupply(), [], {
    keepPreviousData: true,
  });

  const balanceRead = useLocalRead<PactDecimal>(
    () => (address !== null ? {{camel_name}}.getBalance(address) : null),
    [address],
    { enabled: isConnected && address !== null, keepPreviousData: true },
  );

  const holdersRead = useLocalRead<readonly AccountSummary[]>(() => {{camel_name}}.listAccounts(), [], {
    keepPreviousData: true,
  });

  // Multi-chain token balance strip across every configured chain
  const [chainBalances, setChainBalances] = useState<Readonly<Record<string, string | null>>>({});
  const [chainBalancesLoading, setChainBalancesLoading] = useState(false);

  useEffect(() => {
    if (!isConnected || address === null) {
      setChainBalances({});
      setChainBalancesLoading(false);
      return;
    }
    let cancelled = false;
    setChainBalancesLoading(true);
    void Promise.all(
      chains.map(async (c): Promise<readonly [string, string | null]> => {
        try {
          const cmd = {{camel_name}}.getBalance(address).meta({ chainId: c, sender: address }).build(network);
          const res = await client.local(cmd, { preflight: false, signatureVerification: false });
          return [c, res.result.status === "success" ? res.result.data : null];
        } catch {
          return [c, null];
        }
      }),
    )
      .then((entries) => {
        if (cancelled) return;
        const next: Record<string, string | null> = {};
        for (const [c, bal] of entries) next[c] = bal;
        setChainBalances(next);
      })
      .finally(() => {
        if (!cancelled) setChainBalancesLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [isConnected, address, chains, client, network, chainRevision]);

  const sortedHolders = useMemo(() => {
    const list = [...(holdersRead.data ?? [])];
    list.sort((a, b) => compareDecimal(b.balance, a.balance));
    return list;
  }, [holdersRead.data]);

  const activeBalance = balanceRead.error !== null ? "0" : (balanceRead.data ?? "0");
  const activeSupply = supplyRead.data ?? "0";
  const busy = isPending || xchainStage === "debit" || xchainStage === "spv" || xchainStage === "redeem";

  const ensureConnected = useCallback((): { readonly account: string; readonly key: string } | null => {
    if (address === null || publicKey === null) {
      setConnectOpen(true);
      return null;
    }
    return { account: address, key: publicKey };
  }, [address, publicKey]);

  async function handleTransfer(e: FormEvent) {
    e.preventDefault();
    const who = ensureConnected();
    if (who === null) return;
    const recipient = transferTo.trim();
    if (recipient.length < 3) {
      setStatus({ tone: "err", text: "Enter a valid recipient account." });
      return;
    }
    if (recipient === who.account) {
      setStatus({ tone: "err", text: "Sender and recipient must be different accounts." });
      return;
    }
    const amount = parsePositiveAmount(transferAmount);
    if (amount === null) {
      setStatus({ tone: "err", text: "Enter a positive transfer amount." });
      return;
    }
    const derivedGuard = guardForAccount(recipient, who.account, who.key);
    const tx = (
      derivedGuard !== null
        ? {{camel_name}}.transferCreate(who.account, recipient, derivedGuard, amount)
        : {{camel_name}}.transfer(who.account, recipient, amount)
    ).signer(who.key, [coin.cap.GAS(), {{camel_name}}.cap.TRANSFER(who.account, recipient, amount)]);

    setStatus({ tone: "info", text: "Waiting for wallet signature…" });
    try {
      const outcome = await send(tx);
      setStatus(formatTxOutcome(`Transferred ${formatToken(amount)} to ${shortenAccount(recipient)}`, outcome));
      setTransferAmount("");
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  async function handleCrossChain(e: FormEvent) {
    e.preventDefault();
    const who = ensureConnected();
    if (who === null) return;
    if (targetChain === "" || targetChain === chainId) {
      setStatus({ tone: "err", text: "Select a different destination chain." });
      return;
    }
    const recipient = xchainTo.trim() || who.account;
    const recipientGuard = guardForAccount(recipient, who.account, who.key);
    if (recipientGuard === null) {
      setStatus({
        tone: "err",
        text: "Cross-chain transfers need a k: principal recipient (or leave blank to send to yourself).",
      });
      return;
    }
    const amount = parsePositiveAmount(xchainAmount);
    if (amount === null) {
      setStatus({ tone: "err", text: "Enter a positive cross-chain amount." });
      return;
    }

    setXchainStage("debit");
    setXchainDetail(`Debiting ${formatToken(amount)} on Chain ${chainId}…`);
    setStatus({ tone: "info", text: `Step 1/3: Sign debit on Chain ${chainId}…` });
    try {
      const startTx = {{camel_name}}.pact
        .transferCrosschain(who.account, recipient, recipientGuard, targetChain, amount)
        .signer(who.key, [
          coin.cap.GAS(),
          {{camel_name}}.cap.TRANSFER_XCHAIN(who.account, recipient, amount, targetChain),
        ]);
      const step0 = await send(startTx, { chainId });

      const pactId = step0.continuation?.pactId ?? step0.requestKey;
      setXchainStage("spv");
      setXchainDetail(`Fetching SPV proof from Chain ${chainId} to Chain ${targetChain}…`);
      setStatus({ tone: "info", text: `Step 2/3: Waiting for SPV proof (${pactId.slice(0, 10)}…)…` });

      const proof = await client.waitForSpv(
        { requestKey: step0.requestKey, chainId, networkId: network.id },
        targetChain,
      );

      setXchainStage("redeem");
      setXchainDetail(`Redeeming on Chain ${targetChain}…`);
      setStatus({ tone: "info", text: `Step 3/3: Sign continuation on Chain ${targetChain}…` });

      const contTx = {{camel_name}}.pact.transferCrosschain
        .continue(pactId, 1, { proof })
        .signer(who.key, [coin.cap.GAS()])
        .meta({ chainId: targetChain, sender: who.account });
      const step1 = await send(contTx, { chainId: targetChain });

      setXchainStage("done");
      setXchainDetail(`Delivered ${formatToken(amount)} to ${shortenAccount(recipient)} on Chain ${targetChain}`);
      setStatus(formatTxOutcome(`Cross-chain transfer Chain ${chainId} → ${targetChain} complete`, step1));
      setXchainAmount("");
    } catch (err) {
      setXchainStage("error");
      setXchainDetail(err instanceof Error ? err.message : String(err));
      setStatus(formatTxError(err));
    }
  }

  async function handleMint(e: FormEvent) {
    e.preventDefault();
    const who = ensureConnected();
    if (who === null) return;
    const recipient = mintTo.trim() || who.account;
    const guard = guardForAccount(recipient, who.account, who.key);
    if (guard === null) {
      setStatus({
        tone: "err",
        text: "Minting requires a k: principal recipient (or leave blank to mint to yourself).",
      });
      return;
    }
    const amount = parsePositiveAmount(mintAmount);
    if (amount === null) {
      setStatus({ tone: "err", text: "Enter a positive amount to mint." });
      return;
    }
    const tx = {{camel_name}}
      .mint(recipient, guard, amount)
      .signer(who.key, [coin.cap.GAS(), {{camel_name}}.cap.MINTER()]);

    setStatus({ tone: "info", text: "Waiting for admin wallet signature…" });
    try {
      const outcome = await send(tx);
      setStatus(formatTxOutcome(`Minted ${formatToken(amount)} to ${shortenAccount(recipient)}`, outcome));
      setMintAmount("");
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  async function handleBurn(e: FormEvent) {
    e.preventDefault();
    const who = ensureConnected();
    if (who === null) return;
    const amount = parsePositiveAmount(burnAmount);
    if (amount === null) {
      setStatus({ tone: "err", text: "Enter a positive amount to burn." });
      return;
    }
    const tx = {{camel_name}}
      .burn(who.account, amount)
      .signer(who.key, [coin.cap.GAS(), {{camel_name}}.cap.BURN(who.account, amount)]);

    setStatus({ tone: "info", text: "Waiting for wallet signature…" });
    try {
      const outcome = await send(tx);
      setStatus(formatTxOutcome(`Burned ${formatToken(amount)} on Chain ${chainId}`, outcome));
      setBurnAmount("");
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  const refreshAll = () => {
    void supplyRead.refetch();
    void balanceRead.refetch();
    void holdersRead.refetch();
  };

  return (
    <DappShell
      badge="fungible-v2 · xchain"
      icon="◈"
      subtitle="Multi-chain KIP-5 fungible token with admin minting, holder burning, and SPV cross-chain transfers."
      connectOpen={connectOpen}
      onConnectOpenChange={setConnectOpen}
      status={status}
      onDismissStatus={() => setStatus(null)}
    >
      <section style={ui.statGrid} aria-label="Token metrics">
        <StatCard
          label="Total Supply"
          value={formatToken(activeSupply)}
          sub={`Chain ${chainId} circulating`}
        />
        <StatCard
          label="Your Balance"
          value={isConnected ? formatToken(activeBalance) : "—"}
          sub={isConnected && address !== null ? shortenAccount(address) : "Connect wallet"}
        />
        <StatCard
          label="Active Chain"
          value={`Chain ${chainId}`}
          sub={`${chains.length} ${chains.length === 1 ? "chain" : "chains"} configured`}
        />
        <StatCard
          label="Precision"
          value={PRECISION}
          sub="Decimal places"
        />
      </section>

      <section style={ui.card} aria-label="Multi-chain balances">
        <div style={ui.cardHead}>
          <h2 style={ui.cardTitle}>Balances Across Chains</h2>
          <button type="button" onClick={refreshAll} disabled={supplyRead.isLoading} style={ui.ghostBtn}>
            {supplyRead.isLoading || chainBalancesLoading ? "Syncing…" : "Refresh"}
          </button>
        </div>
        <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(180px, 1fr))", gap: 10 }}>
          {chains.map((c) => {
            const isActive = c === chainId;
            const bal = chainBalances[c];
            return (
              <button
                key={c}
                type="button"
                onClick={() => setChainId(c)}
                style={{
                  ...ui.item,
                  textAlign: "left",
                  cursor: "pointer",
                  border: `1px solid ${isActive ? "var(--dapp-accent, #2563eb)" : "var(--dapp-border, #27272a)"}`,
                  background: isActive ? "rgba(37, 99, 235, 0.1)" : "var(--dapp-bg, #09090b)",
                }}
              >
                <div style={ui.between}>
                  <span style={{ fontSize: 12, fontWeight: 700, color: "var(--dapp-fg, #f4f4f5)" }}>
                    Chain {c}
                  </span>
                  {isActive && <span style={{ ...ui.badge, ...ui.badgeAccent }}>Active</span>}
                </div>
                <span style={{ fontSize: 17, fontWeight: 700, color: "var(--dapp-fg, #f4f4f5)", fontVariantNumeric: "tabular-nums" }}>
                  {isConnected ? formatToken(bal) : "—"}
                </span>
                <span style={{ fontSize: 11, color: "var(--dapp-muted, #a1a1aa)" }}>
                  {!isConnected
                    ? "Connect wallet to view"
                    : bal === null || bal === undefined
                      ? "Account not created yet"
                      : "Click to switch chain"}
                </span>
              </button>
            );
          })}
        </div>
      </section>

      <section style={ui.card}>
        <div style={ui.cardHead}>
          <Tabs<Panel>
            active={panel}
            onChange={setPanel}
            items={[
              { id: "transfer", label: "Transfer" },
              { id: "xchain", label: "Cross-Chain" },
              { id: "supply", label: "Mint / Burn" },
              { id: "holders", label: `Holders (${sortedHolders.length})` },
            ]}
          />
          <span style={ui.badge}>Chain {chainId}</span>
        </div>

        {panel === "transfer" && (
          <form onSubmit={(e) => void handleTransfer(e)} style={ui.stack} noValidate>
            <p style={ui.muted}>
              Send tokens on Chain {chainId}. Entering a <code style={ui.mono}>k:</code> account automatically derives
              its keyset guard and uses <code style={ui.mono}>transfer-create</code>.
            </p>
            <div style={ui.grid2}>
              <label style={ui.fieldGroup}>
                <span style={ui.label}>Recipient Account</span>
                <input
                  value={transferTo}
                  onChange={(e) => setTransferTo(e.target.value)}
                  placeholder="k:6be2f485..."
                  style={{ ...ui.input, ...ui.mono }}
                />
              </label>
              <label style={ui.fieldGroup}>
                <span style={ui.label}>Amount</span>
                <input
                  value={transferAmount}
                  onChange={(e) => setTransferAmount(e.target.value)}
                  placeholder="10.0"
                  inputMode="decimal"
                  style={ui.input}
                />
              </label>
            </div>
            <div style={ui.between}>
              <span style={ui.muted}>
                Available on Chain {chainId}: <strong>{formatToken(activeBalance)}</strong>
              </span>
              <button type="submit" disabled={busy} style={ui.primaryBtn}>
                {isConnected ? (busy ? "Submitting…" : "Send Tokens") : "Connect & Send"}
              </button>
            </div>
          </form>
        )}

        {panel === "xchain" && (
          <form onSubmit={(e) => void handleCrossChain(e)} style={ui.stack} noValidate>
            <p style={ui.muted}>
              Move tokens from Chain {chainId} to another chain using <code style={ui.mono}>transfer-crosschain</code>{" "}
              and SPV proof redemption.
            </p>
            {otherChains.length === 0 ? (
              <div style={ui.empty}>Configure at least two chains in pact.toml to run cross-chain transfers.</div>
            ) : (
              <>
                <div style={ui.grid2}>
                  <label style={ui.fieldGroup}>
                    <span style={ui.label}>Destination Chain</span>
                    <select
                      value={targetChain}
                      onChange={(e) => setTargetChain(e.target.value)}
                      style={ui.input}
                    >
                      {otherChains.map((c) => (
                        <option key={c} value={c}>
                          Chain {c}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label style={ui.fieldGroup}>
                    <span style={ui.label}>Amount</span>
                    <input
                      value={xchainAmount}
                      onChange={(e) => setXchainAmount(e.target.value)}
                      placeholder="25.0"
                      inputMode="decimal"
                      style={ui.input}
                    />
                  </label>
                </div>
                <label style={ui.fieldGroup}>
                  <span style={ui.label}>Recipient on Chain {targetChain} (blank = yourself)</span>
                  <input
                    value={xchainTo}
                    onChange={(e) => setXchainTo(e.target.value)}
                    placeholder={address ?? "k:..."}
                    style={{ ...ui.input, ...ui.mono }}
                  />
                </label>

                {xchainStage !== "idle" && (
                  <div style={ui.item}>
                    <div style={ui.between}>
                      <strong style={{ fontSize: 12 }}>Cross-Chain Progress</strong>
                      <span
                        style={{
                          ...ui.badge,
                          ...(xchainStage === "done"
                            ? ui.badgeOk
                            : xchainStage === "error"
                              ? ui.badgeErr
                              : ui.badgeAccent),
                        }}
                      >
                        {xchainStage === "debit"
                          ? "Step 1/3 · Debit"
                          : xchainStage === "spv"
                            ? "Step 2/3 · SPV Proof"
                            : xchainStage === "redeem"
                              ? "Step 3/3 · Redeem"
                              : xchainStage === "done"
                                ? "Completed"
                                : "Failed"}
                      </span>
                    </div>
                    <div style={ui.progressTrack}>
                      <div
                        style={{
                          ...ui.progressFill,
                          width:
                            xchainStage === "debit"
                              ? "30%"
                              : xchainStage === "spv"
                                ? "65%"
                                : xchainStage === "redeem"
                                  ? "88%"
                                  : xchainStage === "done"
                                    ? "100%"
                                    : "0%",
                        }}
                      />
                    </div>
                    {xchainDetail !== null && <span style={ui.muted}>{xchainDetail}</span>}
                  </div>
                )}

                <div style={ui.between}>
                  <span style={ui.muted}>
                    Route: <strong>Chain {chainId} → Chain {targetChain}</strong>
                  </span>
                  <button type="submit" disabled={busy} style={ui.primaryBtn}>
                    {isConnected ? (busy ? "Bridging…" : "Start Cross-Chain Transfer") : "Connect & Bridge"}
                  </button>
                </div>
              </>
            )}
          </form>
        )}

        {panel === "supply" && (
          <div style={ui.grid2}>
            <form onSubmit={(e) => void handleMint(e)} style={ui.item} noValidate>
              <div style={ui.between}>
                <strong style={{ fontSize: 13 }}>Mint Tokens</strong>
                <span style={{ ...ui.badge, ...ui.badgeWarn }}>Admin Keyset</span>
              </div>
              <p style={ui.muted}>Mints new supply on Chain {chainId}. Requires the deployer admin keyset.</p>
              <label style={ui.fieldGroup}>
                <span style={ui.label}>Recipient (blank = yourself)</span>
                <input
                  value={mintTo}
                  onChange={(e) => setMintTo(e.target.value)}
                  placeholder={address ?? "k:..."}
                  style={{ ...ui.input, ...ui.mono }}
                />
              </label>
              <label style={ui.fieldGroup}>
                <span style={ui.label}>Amount</span>
                <input
                  value={mintAmount}
                  onChange={(e) => setMintAmount(e.target.value)}
                  placeholder="1000.0"
                  inputMode="decimal"
                  style={ui.input}
                />
              </label>
              <button type="submit" disabled={busy} style={ui.successBtn}>
                {isConnected ? (busy ? "Minting…" : "Mint Tokens") : "Connect & Mint"}
              </button>
            </form>

            <form onSubmit={(e) => void handleBurn(e)} style={ui.item} noValidate>
              <div style={ui.between}>
                <strong style={{ fontSize: 13 }}>Burn Tokens</strong>
                <span style={{ ...ui.badge, ...ui.badgeErr }}>Reduces Supply</span>
              </div>
              <p style={ui.muted}>Permanently burns tokens from your balance on Chain {chainId}.</p>
              <label style={ui.fieldGroup}>
                <span style={ui.label}>Amount to Burn</span>
                <div style={ui.row}>
                  <input
                    value={burnAmount}
                    onChange={(e) => setBurnAmount(e.target.value)}
                    placeholder="50.0"
                    inputMode="decimal"
                    style={{ ...ui.input, flex: 1 }}
                  />
                  <button
                    type="button"
                    disabled={!isConnected || compareDecimal(activeBalance, "0") <= 0}
                    onClick={() => setBurnAmount(activeBalance)}
                    style={ui.ghostBtn}
                  >
                    Max
                  </button>
                </div>
              </label>
              <span style={ui.muted}>
                Your balance: <strong>{formatToken(activeBalance)}</strong>
              </span>
              <button type="submit" disabled={busy} style={ui.dangerBtn}>
                {isConnected ? (busy ? "Burning…" : "Burn Tokens") : "Connect & Burn"}
              </button>
            </form>
          </div>
        )}

        {panel === "holders" && (
          <div style={ui.stack}>
            {holdersRead.error !== null ? (
              <div style={{ ...ui.empty, color: "#f87171", border: "1px dashed rgba(239, 68, 68, 0.35)" }}>
                {holdersRead.error.message}
              </div>
            ) : sortedHolders.length === 0 ? (
              <div style={ui.empty}>
                {holdersRead.isLoading
                  ? "Loading holders from chain…"
                  : `No token accounts on Chain ${chainId} yet. Mint tokens to get started.`}
              </div>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                {sortedHolders.map((holder) => {
                  const isSelf = address !== null && holder.account === address;
                  return (
                    <div
                      key={holder.account}
                      style={{
                        ...ui.item,
                        flexDirection: "row",
                        alignItems: "center",
                        justifyContent: "space-between",
                      }}
                    >
                      <div style={ui.row}>
                        <span title={holder.account} style={ui.mono}>
                          {shortenAccount(holder.account, 10, 6)}
                        </span>
                        {isSelf && <span style={{ ...ui.badge, ...ui.badgeAccent }}>You</span>}
                      </div>
                      <strong style={{ fontSize: 14, fontVariantNumeric: "tabular-nums" }}>
                        {formatToken(holder.balance)}
                      </strong>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </section>
    </DappShell>
  );
}

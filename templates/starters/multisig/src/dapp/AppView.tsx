import { type FormEvent, useEffect, useMemo, useState } from "react";
import {
  type Account,
  useAccount,
  useBalance,
  useLocalRead,
  useSendTransaction,
} from "@pact-toolbox/react";
import {
  type Guard,
  type PactDecimal,
  type Transaction,
  decimal,
  formatDecimal,
  keyset,
  shortenAccount,
} from "@pact-toolbox/wasm";

import { type Proposal, type Vault, coin, {{camel_name}} } from "../pact/index.js";
import { DappShell, StatCard, Tabs, type TxStatus, formatTxError, formatTxOutcome, ui } from "./ui.js";

type ActiveTab = "proposals" | "deposit" | "create";

interface OwnerEntry {
  readonly account: string;
  readonly pubKey: string;
}

function accountKey(acct: Account): string {
  return acct.keys?.[0]?.keysetKey ?? acct.publicKeys[0] ?? "";
}

function slugId(prefix: string, label: string): string {
  const cleaned = label
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9-_]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 32);
  const suffix = Date.now().toString(36).slice(-4);
  return cleaned.length > 0 ? `${cleaned}-${suffix}` : `${prefix}-${suffix}`;
}

function guardForAccount(account: string, walletAccounts: readonly Account[]): Guard | null {
  const trimmed = account.trim();
  const matched = walletAccounts.find((a) => a.accountName === trimmed);
  if (matched !== undefined) {
    if (matched.keyset !== undefined) return matched.keyset;
    const key = accountKey(matched);
    if (key.length > 0) return keyset([key]);
  }
  if (/^k:[0-9a-fA-F]{64}$/.test(trimmed)) {
    return keyset([trimmed.slice(2)]);
  }
  return null;
}

function parsePositiveDecimal(raw: string): string | null {
  const trimmed = raw.trim();
  if (!/^\d+(?:\.\d{1,12})?$/.test(trimmed)) return null;
  if (Number(trimmed) <= 0) return null;
  return trimmed.includes(".") ? trimmed : `${trimmed}.0`;
}

export function AppView() {
  const { accounts, address, publicKey, isConnected } = useAccount();
  const { formatted: userBalanceFormatted } = useBalance();
  const { send, isPending } = useSendTransaction();

  const [connectOpen, setConnectOpen] = useState(false);
  const [activeTab, setActiveTab] = useState<ActiveTab>("proposals");
  const [selectedVaultId, setSelectedVaultId] = useState<string>("");
  const [status, setStatus] = useState<TxStatus | null>(null);

  // Create vault form state
  const [vaultName, setVaultName] = useState("Core DAO Treasury");
  const [ownerEntries, setOwnerEntries] = useState<readonly OwnerEntry[]>([]);
  const [manualOwnerInput, setManualOwnerInput] = useState("");
  const [threshold, setThreshold] = useState(2);

  // Deposit form state
  const [depositAmount, setDepositAmount] = useState("25");

  // Propose payout form state
  const [recipientInput, setRecipientInput] = useState("");
  const [payoutAmount, setPayoutAmount] = useState("10");
  const [payoutDesc, setPayoutDesc] = useState("");

  // Pre-populate owners from connected wallet accounts (e.g. alice, bob, carol in dev-wallet)
  useEffect(() => {
    if (accounts.length > 0 && ownerEntries.length === 0) {
      const seeded = accounts.map((a) => ({ account: a.accountName, pubKey: accountKey(a) }));
      setOwnerEntries(seeded);
      setThreshold(Math.min(2, seeded.length));
    }
  }, [accounts, ownerEntries.length]);

  const vaultsRead = useLocalRead<readonly Vault[]>(() => {{camel_name}}.listVaults(), []);
  const vaults = vaultsRead.data ?? [];

  useEffect(() => {
    if (vaults.length === 0) {
      if (selectedVaultId !== "") setSelectedVaultId("");
      return;
    }
    if (!vaults.some((v) => v.id === selectedVaultId)) {
      setSelectedVaultId(vaults[0]!.id);
    }
  }, [vaults, selectedVaultId]);

  const activeVault = useMemo(
    () => vaults.find((v) => v.id === selectedVaultId) ?? null,
    [vaults, selectedVaultId],
  );

  const vaultBalanceRead = useLocalRead<PactDecimal>(
    () => (activeVault ? {{camel_name}}.vaultBalance(activeVault.id) : null),
    [activeVault?.id],
  );
  const vaultAccountRead = useLocalRead<string>(
    () => (activeVault ? {{camel_name}}.vaultAccount(activeVault.id) : null),
    [activeVault?.id],
  );
  const proposalsRead = useLocalRead<readonly Proposal[]>(
    () => (activeVault ? {{camel_name}}.listProposals(activeVault.id) : null),
    [activeVault?.id],
  );

  const proposals = useMemo(() => {
    const list = proposalsRead.data ?? [];
    return [...list].sort((a, b) => Number(a.executed) - Number(b.executed) || b.id.localeCompare(a.id));
  }, [proposalsRead.data]);

  const openCount = proposals.filter((p) => !p.executed).length;
  const executedCount = proposals.length - openCount;
  const isOwner = activeVault !== null && address !== null && activeVault.owners.includes(address);

  function requireWallet(): { account: string; pubKey: string } | null {
    if (!isConnected || address === null || publicKey === null) {
      setConnectOpen(true);
      return null;
    }
    return { account: address, pubKey: publicKey };
  }

  function handleAddManualOwner() {
    const trimmed = manualOwnerInput.trim();
    if (!/^k:[0-9a-fA-F]{64}$/.test(trimmed)) {
      setStatus({ tone: "err", text: "Enter a valid k:<64-hex> principal address." });
      return;
    }
    if (ownerEntries.some((o) => o.account === trimmed)) {
      setStatus({ tone: "err", text: "That owner is already in the list." });
      return;
    }
    const next = [...ownerEntries, { account: trimmed, pubKey: trimmed.slice(2) }];
    setOwnerEntries(next);
    setManualOwnerInput("");
    setStatus(null);
  }

  function handleRemoveOwner(acct: string) {
    const next = ownerEntries.filter((o) => o.account !== acct);
    setOwnerEntries(next);
    if (threshold > next.length && next.length > 0) {
      setThreshold(next.length);
    }
  }

  async function handleCreateVault(e: FormEvent) {
    e.preventDefault();
    const signer = requireWallet();
    if (!signer) return;
    if (vaultName.trim().length === 0) {
      setStatus({ tone: "err", text: "Give the treasury vault a name." });
      return;
    }
    if (ownerEntries.length === 0) {
      setStatus({ tone: "err", text: "Add at least one owner account." });
      return;
    }
    const clampedThreshold = Math.max(1, Math.min(threshold, ownerEntries.length));
    const id = slugId("vault", vaultName);
    const ownerAccounts = ownerEntries.map((o) => o.account);
    const ownerGuards = ownerEntries.map((o) => keyset([o.pubKey]));

    setStatus({ tone: "info", text: `Creating ${clampedThreshold}-of-${ownerEntries.length} vault…` });
    try {
      const outcome = await send(
        {{camel_name}}
          .createVault(id, vaultName.trim(), ownerAccounts, ownerGuards, BigInt(clampedThreshold))
          .signer(signer.pubKey, [coin.cap.GAS()]),
        { estimateGas: true },
      );
      setSelectedVaultId(id);
      setActiveTab("proposals");
      setStatus(formatTxOutcome(`Created vault "${vaultName.trim()}" (${clampedThreshold}-of-${ownerEntries.length})`, outcome));
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  async function handleDeposit(e: FormEvent) {
    e.preventDefault();
    const signer = requireWallet();
    if (!signer || !activeVault || !vaultAccountRead.data) return;
    const amt = parsePositiveDecimal(depositAmount);
    if (amt === null) {
      setStatus({ tone: "err", text: "Enter a positive KDA amount (up to 12 decimals)." });
      return;
    }
    setStatus({ tone: "info", text: `Depositing ${amt} KDA into ${activeVault.name}…` });
    try {
      const dec = decimal(amt);
      const outcome = await send(
        {{camel_name}}
          .deposit(activeVault.id, signer.account, dec)
          .signer(signer.pubKey, [coin.cap.GAS(), coin.cap.TRANSFER(signer.account, vaultAccountRead.data, dec)]),
        { estimateGas: true },
      );
      setStatus(formatTxOutcome(`Deposited ${formatDecimal(amt)} KDA`, outcome));
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  async function handlePropose(e: FormEvent) {
    e.preventDefault();
    const signer = requireWallet();
    if (!signer || !activeVault) return;
    const amt = parsePositiveDecimal(payoutAmount);
    if (amt === null) {
      setStatus({ tone: "err", text: "Enter a positive KDA payout amount." });
      return;
    }
    const recipientGuard = guardForAccount(recipientInput, accounts);
    if (recipientGuard === null) {
      setStatus({ tone: "err", text: "Recipient must be a wallet account or a valid k:<64-hex> principal." });
      return;
    }
    if (payoutDesc.trim().length === 0) {
      setStatus({ tone: "err", text: "Enter a short description for this payout proposal." });
      return;
    }
    const proposalId = slugId("prop", payoutDesc);
    setStatus({ tone: "info", text: "Submitting payout proposal…" });
    try {
      const outcome = await send(
        {{camel_name}}
          .propose(
            activeVault.id,
            proposalId,
            signer.account,
            recipientInput.trim(),
            recipientGuard,
            decimal(amt),
            payoutDesc.trim(),
          )
          .signer(signer.pubKey, [coin.cap.GAS(), {{camel_name}}.cap.OWNER_AUTH(activeVault.id, signer.account)]),
        { estimateGas: true },
      );
      setPayoutDesc("");
      setStatus(formatTxOutcome(`Proposed ${formatDecimal(amt)} KDA payout (${proposalId})`, outcome));
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  async function handleProposalAction(proposal: Proposal, action: "approve" | "revoke" | "execute") {
    const signer = requireWallet();
    if (!signer) return;
    const vaultId = proposal["vault-id"];
    const tx: Transaction<unknown> =
      action === "approve"
        ? {{camel_name}}.approve(proposal.id, signer.account)
        : action === "revoke"
          ? {{camel_name}}.revoke(proposal.id, signer.account)
          : {{camel_name}}.execute(proposal.id, signer.account);
    const verb =
      action === "approve" ? "Approving" : action === "revoke" ? "Revoking approval on" : "Executing";
    setStatus({ tone: "info", text: `${verb} ${proposal.id}…` });
    try {
      const outcome = await send(
        tx.signer(signer.pubKey, [coin.cap.GAS(), {{camel_name}}.cap.OWNER_AUTH(vaultId, signer.account)]),
        { estimateGas: true },
      );
      const doneLabel =
        action === "approve"
          ? `Approved ${proposal.id}`
          : action === "revoke"
            ? `Revoked approval on ${proposal.id}`
            : `Executed ${formatDecimal(proposal.amount)} KDA payout`;
      setStatus(formatTxOutcome(doneLabel, outcome));
    } catch (err) {
      setStatus(formatTxError(err));
    }
  }

  return (
    <DappShell
      icon="MS"
      badge="M-of-N Treasury"
      subtitle="Multi-signature DAO treasury holding real KDA behind per-vault capability guards."
      connectOpen={connectOpen}
      onConnectOpenChange={setConnectOpen}
      status={status}
      onDismissStatus={() => setStatus(null)}
    >
      <div style={ui.statGrid}>
        <StatCard
          label="Active Vault"
          value={activeVault ? activeVault.name : "None"}
          sub={
            activeVault
              ? `${activeVault.threshold.toString()}-of-${activeVault.owners.length} signatures`
              : "Create a vault to start"
          }
        />
        <StatCard
          label="Treasury Balance"
          value={vaultBalanceRead.data !== null ? `${formatDecimal(vaultBalanceRead.data, { maxDecimals: 4 })} KDA` : "—"}
          sub={vaultAccountRead.data ? shortenAccount(vaultAccountRead.data) : "Vault KDA principal"}
        />
        <StatCard label="Open Proposals" value={String(openCount)} sub="Awaiting approvals or execution" />
        <StatCard label="Executed Payouts" value={String(executedCount)} sub="Settled on-chain" />
      </div>

      {vaults.length > 0 && (
        <div style={ui.card}>
          <div style={ui.between}>
            <span style={ui.cardTitle}>Treasury Vaults ({vaults.length})</span>
            {activeVault && (
              <span style={{ ...ui.badge, ...(isOwner ? ui.badgeOk : ui.badgeWarn) }}>
                {isOwner ? "You are an owner" : isConnected ? "Switch account to sign" : "Connect wallet"}
              </span>
            )}
          </div>
          <div style={ui.row}>
            {vaults.map((v) => {
              const selected = v.id === selectedVaultId;
              return (
                <button
                  key={v.id}
                  type="button"
                  onClick={() => setSelectedVaultId(v.id)}
                  style={{
                    ...(selected ? ui.primaryBtn : ui.ghostBtn),
                    fontSize: 12,
                    padding: "6px 12px",
                  }}
                >
                  {v.name} ({v.threshold.toString()}/{v.owners.length})
                </button>
              );
            })}
          </div>
          {activeVault && (
            <div style={ui.row}>
              <span style={ui.label}>Owners:</span>
              {activeVault.owners.map((owner) => (
                <span
                  key={owner}
                  style={{
                    ...ui.badge,
                    ...ui.mono,
                    ...(owner === address ? ui.badgeAccent : {}),
                  }}
                >
                  {shortenAccount(owner)}
                  {owner === address ? " (you)" : ""}
                </span>
              ))}
            </div>
          )}
        </div>
      )}

      <div style={ui.between}>
        <Tabs<ActiveTab>
          active={activeTab}
          onChange={setActiveTab}
          items={[
            { id: "proposals", label: `Proposals (${proposals.length})` },
            { id: "deposit", label: "Deposit KDA" },
            { id: "create", label: "Create Vault" },
          ]}
        />
        {isConnected && userBalanceFormatted && (
          <span style={ui.muted}>Wallet: {userBalanceFormatted}</span>
        )}
      </div>

      {activeTab === "proposals" && (
        <div style={ui.stack}>
          {activeVault === null ? (
            <div style={ui.empty}>
              No treasury vaults created yet. Switch to the <strong>Create Vault</strong> tab to launch a 2-of-3 DAO treasury.
            </div>
          ) : (
            <>
              <form onSubmit={handlePropose} style={ui.card}>
                <div style={ui.cardHead}>
                  <h2 style={ui.cardTitle}>Propose KDA Payout</h2>
                  <span style={ui.muted}>Proposer&apos;s approval counts as 1/{activeVault.threshold.toString()}</span>
                </div>
                <div style={ui.grid2}>
                  <label style={ui.fieldGroup}>
                    <span style={ui.label}>Recipient Account</span>
                    <input
                      style={ui.input}
                      placeholder="k:<64-hex public key>"
                      value={recipientInput}
                      onChange={(e) => setRecipientInput(e.target.value)}
                    />
                  </label>
                  <label style={ui.fieldGroup}>
                    <span style={ui.label}>Amount (KDA)</span>
                    <input
                      style={ui.input}
                      placeholder="10.0"
                      value={payoutAmount}
                      onChange={(e) => setPayoutAmount(e.target.value)}
                    />
                  </label>
                </div>
                {accounts.length > 0 && (
                  <div style={ui.row}>
                    <span style={ui.label}>Quick pick:</span>
                    {accounts.map((a) => (
                      <button
                        key={a.accountName}
                        type="button"
                        style={ui.ghostBtn}
                        onClick={() => setRecipientInput(a.accountName)}
                      >
                        {a.label ?? shortenAccount(a.accountName)}
                      </button>
                    ))}
                  </div>
                )}
                <label style={ui.fieldGroup}>
                  <span style={ui.label}>Description</span>
                  <input
                    style={ui.input}
                    placeholder="e.g. Q1 developer grant"
                    value={payoutDesc}
                    onChange={(e) => setPayoutDesc(e.target.value)}
                  />
                </label>
                <div style={ui.between}>
                  <span style={ui.muted}>
                    {isOwner
                      ? "Ready to submit as a vault owner."
                      : "Connect or switch to a vault owner account in the header to propose."}
                  </span>
                  <button
                    type="submit"
                    style={ui.primaryBtn}
                    disabled={isPending || !isOwner}
                  >
                    {isPending ? "Submitting…" : "Submit Proposal"}
                  </button>
                </div>
              </form>

              <div style={ui.card}>
                <div style={ui.cardHead}>
                  <h2 style={ui.cardTitle}>Proposals for {activeVault.name}</h2>
                  <span style={ui.muted}>Switch wallet accounts in the header to co-sign</span>
                </div>
                {proposals.length === 0 ? (
                  <div style={ui.empty}>No proposals yet. Submit a payout proposal above.</div>
                ) : (
                  <div style={ui.stack}>
                    {proposals.map((p) => {
                      const need = Number(activeVault.threshold);
                      const count = p.approvals.length;
                      const pct = Math.min(100, Math.round((count / Math.max(1, need)) * 100));
                      const hasApproved = address !== null && p.approvals.includes(address);
                      const ready = !p.executed && count >= need;

                      return (
                        <div key={p.id} style={ui.item}>
                          <div style={ui.between}>
                            <div style={ui.row}>
                              <strong>{p.description}</strong>
                              <span
                                style={{
                                  ...ui.badge,
                                  ...(p.executed ? ui.badgeOk : ready ? ui.badgeAccent : ui.badgeWarn),
                                }}
                              >
                                {p.executed
                                  ? "Executed"
                                  : ready
                                    ? `Ready (${count}/${need})`
                                    : `${count}/${need} Approvals`}
                              </span>
                            </div>
                            <strong style={ui.mono}>{formatDecimal(p.amount, { maxDecimals: 4 })} KDA</strong>
                          </div>

                          <div style={ui.progressTrack}>
                            <div style={{ ...ui.progressFill, width: `${pct}%` }} />
                          </div>

                          <div style={ui.between}>
                            <span style={ui.muted}>
                              To <span style={ui.mono}>{shortenAccount(p.recipient)}</span> · by{" "}
                              <span style={ui.mono}>{shortenAccount(p.proposer)}</span>
                            </span>
                            <div style={ui.row}>
                              {p.approvals.map((a) => (
                                <span key={a} style={{ ...ui.badge, ...ui.mono }}>
                                  ✓ {shortenAccount(a)}
                                </span>
                              ))}
                            </div>
                          </div>

                          {!p.executed && isOwner && (
                            <div style={ui.row}>
                              {!hasApproved ? (
                                <button
                                  type="button"
                                  style={ui.successBtn}
                                  disabled={isPending}
                                  onClick={() => void handleProposalAction(p, "approve")}
                                >
                                  Approve
                                </button>
                              ) : (
                                <button
                                  type="button"
                                  style={ui.dangerBtn}
                                  disabled={isPending}
                                  onClick={() => void handleProposalAction(p, "revoke")}
                                >
                                  Revoke Approval
                                </button>
                              )}
                              {ready && (
                                <button
                                  type="button"
                                  style={ui.primaryBtn}
                                  disabled={isPending}
                                  onClick={() => void handleProposalAction(p, "execute")}
                                >
                                  Execute Payout
                                </button>
                              )}
                            </div>
                          )}
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>
            </>
          )}
        </div>
      )}

      {activeTab === "deposit" && (
        <div style={ui.card}>
          {activeVault === null ? (
            <div style={ui.empty}>Create a vault first before depositing KDA.</div>
          ) : (
            <form onSubmit={handleDeposit} style={ui.stack}>
              <div style={ui.cardHead}>
                <h2 style={ui.cardTitle}>Deposit KDA into {activeVault.name}</h2>
                <span style={{ ...ui.badge, ...ui.mono }}>
                  {vaultAccountRead.data ? shortenAccount(vaultAccountRead.data, 10, 6) : "…"}
                </span>
              </div>
              <p style={ui.muted}>
                Funds are held directly by the vault&apos;s on-chain capability guard and can only leave through an approved proposal.
              </p>
              <div style={ui.row}>
                {["10", "25", "50", "100"].map((preset) => (
                  <button
                    key={preset}
                    type="button"
                    style={ui.ghostBtn}
                    onClick={() => setDepositAmount(preset)}
                  >
                    {preset} KDA
                  </button>
                ))}
              </div>
              <div style={ui.row}>
                <label style={ui.fieldGroup}>
                  <span style={ui.label}>Deposit Amount (KDA)</span>
                  <input
                    style={ui.input}
                    value={depositAmount}
                    onChange={(e) => setDepositAmount(e.target.value)}
                    placeholder="25.0"
                  />
                </label>
                <button
                  type="submit"
                  style={{ ...ui.primaryBtn, alignSelf: "flex-end" }}
                  disabled={isPending || !vaultAccountRead.data}
                >
                  {isPending ? "Depositing…" : "Deposit KDA"}
                </button>
              </div>
            </form>
          )}
        </div>
      )}

      {activeTab === "create" && (
        <form onSubmit={handleCreateVault} style={ui.card}>
          <div style={ui.cardHead}>
            <h2 style={ui.cardTitle}>Create M-of-N DAO Vault</h2>
            {accounts.length > 0 && (
              <button
                type="button"
                style={ui.ghostBtn}
                onClick={() => {
                  const seeded = accounts.map((a) => ({ account: a.accountName, pubKey: accountKey(a) }));
                  setOwnerEntries(seeded);
                  setThreshold(Math.min(2, seeded.length));
                }}
              >
                Use Dev-Wallet Accounts ({accounts.length})
              </button>
            )}
          </div>

          <div style={ui.grid2}>
            <label style={ui.fieldGroup}>
              <span style={ui.label}>Vault Name</span>
              <input
                style={ui.input}
                value={vaultName}
                onChange={(e) => setVaultName(e.target.value)}
                placeholder="Core DAO Treasury"
              />
            </label>
            <label style={ui.fieldGroup}>
              <span style={ui.label}>Approval Threshold (M of {Math.max(1, ownerEntries.length)})</span>
              <input
                style={ui.input}
                type="number"
                min={1}
                max={Math.max(1, ownerEntries.length)}
                value={threshold}
                onChange={(e) => setThreshold(Number(e.target.value) || 1)}
              />
            </label>
          </div>

          <div style={ui.stack}>
            <span style={ui.label}>Owners ({ownerEntries.length})</span>
            {ownerEntries.length === 0 ? (
              <div style={ui.empty}>Connect your wallet to auto-fill owners or add k: principals below.</div>
            ) : (
              ownerEntries.map((entry) => (
                <div key={entry.account} style={{ ...ui.item, flexDirection: "row", justifyContent: "space-between", alignItems: "center" }}>
                  <span style={ui.mono}>{shortenAccount(entry.account, 12, 8)}</span>
                  <button
                    type="button"
                    style={ui.dangerBtn}
                    onClick={() => handleRemoveOwner(entry.account)}
                  >
                    Remove
                  </button>
                </div>
              ))
            )}
            <div style={ui.row}>
              <input
                style={{ ...ui.input, flex: 1 }}
                placeholder="Add owner k:<64-hex public key>"
                value={manualOwnerInput}
                onChange={(e) => setManualOwnerInput(e.target.value)}
              />
              <button type="button" style={ui.ghostBtn} onClick={handleAddManualOwner}>
                + Add Owner
              </button>
            </div>
          </div>

          <div style={ui.between}>
            <span style={ui.muted}>
              Creates a capability-guarded KDA vault requiring {Math.max(1, Math.min(threshold, Math.max(1, ownerEntries.length)))} of{" "}
              {ownerEntries.length} owner signatures.
            </span>
            <button type="submit" style={ui.primaryBtn} disabled={isPending || ownerEntries.length === 0}>
              {isPending ? "Creating…" : "Create Vault"}
            </button>
          </div>
        </form>
      )}
    </DappShell>
  );
}

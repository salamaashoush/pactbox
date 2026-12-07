import { type FormEvent, useEffect, useMemo, useState } from "react";
import { useAccount, useLocalRead, useSendTransaction } from "@pact-toolbox/react";
import {
  compareDecimal,
  decimal,
  formatDecimal,
  keyset,
  parseTime,
  shortenAccount,
  timeFromNow,
} from "@pact-toolbox/wasm";

import { coin, {{camel_name}}, type Campaign, type PledgeRecord } from "../pact/index.js";
import { DappShell, StatCard, Tabs, type TxStatus, formatTxError, formatTxOutcome, ui } from "./ui.js";

type ViewTab = "campaigns" | "create";

const DEADLINE_PRESETS: readonly { readonly label: string; readonly seconds: number }[] = [
  { label: "2 min", seconds: 120 },
  { label: "15 min", seconds: 900 },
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

function makeCampaignId(title: string): string {
  const slug = title
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 32);
  const suffix = Math.random().toString(36).slice(2, 8);
  return `${slug || "campaign"}-${suffix}`;
}

function formatCountdown(deadlineMs: number, nowMs: number): string {
  const diffSec = Math.floor((deadlineMs - nowMs) / 1000);
  if (diffSec <= 0) return "Ended";
  const hours = Math.floor(diffSec / 3600);
  const mins = Math.floor((diffSec % 3600) / 60);
  const secs = diffSec % 60;
  if (hours > 0) return `${hours}h ${mins}m left`;
  if (mins > 0) return `${mins}m ${secs}s left`;
  return `${secs}s left`;
}

function campaignState(campaign: Campaign, nowMs: number): "claimed" | "funded" | "expired" | "active" {
  if (campaign.claimed) return "claimed";
  if (compareDecimal(campaign.raised, campaign.goal) >= 0) return "funded";
  if (nowMs >= parseTime(campaign.deadline).getTime()) return "expired";
  return "active";
}

function stateBadge(state: "claimed" | "funded" | "expired" | "active") {
  if (state === "claimed") return { label: "Claimed", style: { ...ui.badge, ...ui.badgeOk } };
  if (state === "funded") return { label: "Funded", style: { ...ui.badge, ...ui.badgeAccent } };
  if (state === "expired") return { label: "Expired", style: { ...ui.badge, ...ui.badgeErr } };
  return { label: "Active", style: { ...ui.badge, ...ui.badgeWarn } };
}

export function AppView() {
  const { address, publicKey, isConnected } = useAccount();
  const { send, isPending } = useSendTransaction();

  const [tab, setTab] = useState<ViewTab>("campaigns");
  const [connectOpen, setConnectOpen] = useState(false);
  const [status, setStatus] = useState<TxStatus | null>(null);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [goal, setGoal] = useState("25");
  const [durationSec, setDurationSec] = useState(900);
  const [pledgeInputs, setPledgeInputs] = useState<Record<string, string>>({});

  useEffect(() => {
    const timer = setInterval(() => setNowMs(Date.now()), 1_000);
    return () => clearInterval(timer);
  }, []);

  const vaultRead = useLocalRead(() => {{camel_name}}.vaultAccount(), []);
  const campaignsRead = useLocalRead(() => {{camel_name}}.listCampaigns(), [], { keepPreviousData: true });
  const myPledgesRead = useLocalRead(
    () => (address ? {{camel_name}}.listBackerPledges(address) : null),
    [address],
    { enabled: address !== null, keepPreviousData: true },
  );

  const vaultAccount = vaultRead.data;
  const campaigns: readonly Campaign[] = campaignsRead.data ?? [];
  const myPledges: readonly PledgeRecord[] = myPledgesRead.data ?? [];

  const pledgeByCampaign = useMemo(() => {
    const map = new Map<string, PledgeRecord>();
    for (const p of myPledges) {
      map.set(p["campaign-id"], p);
    }
    return map;
  }, [myPledges]);

  const stats = useMemo(() => {
    const totalRaised = sumDecimalsExact(campaigns.map((c) => c.raised));
    const fundedCount = campaigns.filter((c) => compareDecimal(c.raised, c.goal) >= 0).length;
    const claimedCount = campaigns.filter((c) => c.claimed).length;
    const activeCount = campaigns.filter((c) => campaignState(c, nowMs) === "active").length;
    const activePledges = myPledges.filter((p) => !p.refunded);
    const myPledgeTotal = sumDecimalsExact(activePledges.map((p) => p.amount));
    return {
      totalRaised,
      fundedCount,
      claimedCount,
      activeCount,
      myActiveCount: activePledges.length,
      myPledgeTotal,
    };
  }, [campaigns, myPledges, nowMs]);

  const sortedCampaigns = useMemo(() => {
    const rank = { active: 0, funded: 1, expired: 2, claimed: 3 } as const;
    return [...campaigns].sort((a, b) => {
      const ra = rank[campaignState(a, nowMs)];
      const rb = rank[campaignState(b, nowMs)];
      if (ra !== rb) return ra - rb;
      return parseTime(b.deadline).getTime() - parseTime(a.deadline).getTime();
    });
  }, [campaigns, nowMs]);

  const handleCreateCampaign = async (event: FormEvent) => {
    event.preventDefault();
    if (!address || !publicKey) {
      setConnectOpen(true);
      return;
    }
    const cleanTitle = title.trim();
    const cleanDesc = description.trim();
    if (cleanTitle.length === 0) {
      setStatus({ tone: "err", text: "Enter a campaign title." });
      return;
    }
    let parsedGoal;
    try {
      parsedGoal = decimal(goal.trim());
    } catch {
      setStatus({ tone: "err", text: "Enter a valid positive KDA funding goal." });
      return;
    }
    if (Number(parsedGoal) <= 0) {
      setStatus({ tone: "err", text: "Funding goal must be greater than zero." });
      return;
    }

    const id = makeCampaignId(cleanTitle);
    setStatus({ tone: "info", text: `Launching "${cleanTitle}"…` });
    try {
      const deadline = timeFromNow(durationSec);
      const tx = {{camel_name}}
        .createCampaign(id, cleanTitle, cleanDesc, address, keyset([publicKey]), parsedGoal, deadline)
        .signer(publicKey, [coin.cap.GAS(), {{camel_name}}.cap.CREATOR_AUTH(id)]);
      const outcome = await send(tx, { estimateGas: true });
      setStatus(formatTxOutcome(`Launched "${cleanTitle}"`, outcome));
      setTitle("");
      setDescription("");
      setGoal("25");
      setTab("campaigns");
    } catch (err) {
      setStatus(formatTxError(err));
    }
  };

  const handlePledge = async (campaign: Campaign) => {
    if (!address || !publicKey) {
      setConnectOpen(true);
      return;
    }
    if (!vaultAccount) {
      setStatus({ tone: "err", text: "Vault address is not loaded yet." });
      return;
    }
    const raw = (pledgeInputs[campaign.id] ?? "5").trim();
    let parsedAmount;
    try {
      parsedAmount = decimal(raw);
    } catch {
      setStatus({ tone: "err", text: "Enter a valid positive KDA pledge." });
      return;
    }
    if (Number(parsedAmount) <= 0) {
      setStatus({ tone: "err", text: "Pledge amount must be greater than zero." });
      return;
    }

    setActiveId(campaign.id);
    setStatus({ tone: "info", text: `Pledging ${raw} KDA to "${campaign.title}"…` });
    try {
      const tx = {{camel_name}}
        .pledge(campaign.id, address, keyset([publicKey]), parsedAmount)
        .signer(publicKey, [coin.cap.GAS(), coin.cap.TRANSFER(address, vaultAccount, parsedAmount)]);
      const outcome = await send(tx, { estimateGas: true });
      setStatus(
        formatTxOutcome(
          `Pledged ${formatDecimal(parsedAmount, { minDecimals: 2, maxDecimals: 4 })} KDA to "${campaign.title}"`,
          outcome,
        ),
      );
      setPledgeInputs((prev) => ({ ...prev, [campaign.id]: "" }));
    } catch (err) {
      setStatus(formatTxError(err));
    } finally {
      setActiveId(null);
    }
  };

  const handleClaim = async (campaign: Campaign) => {
    if (!address || !publicKey) {
      setConnectOpen(true);
      return;
    }
    setActiveId(campaign.id);
    setStatus({ tone: "info", text: `Claiming funds for "${campaign.title}"…` });
    try {
      const tx = {{camel_name}}
        .claim(campaign.id)
        .signer(publicKey, [coin.cap.GAS(), {{camel_name}}.cap.CREATOR_AUTH(campaign.id)]);
      const outcome = await send(tx, { estimateGas: true });
      setStatus(
        formatTxOutcome(
          `Claimed ${formatDecimal(campaign.raised, { minDecimals: 2, maxDecimals: 4 })} KDA`,
          outcome,
        ),
      );
    } catch (err) {
      setStatus(formatTxError(err));
    } finally {
      setActiveId(null);
    }
  };

  const handleRefund = async (campaign: Campaign) => {
    if (!address || !publicKey) {
      setConnectOpen(true);
      return;
    }
    setActiveId(campaign.id);
    setStatus({ tone: "info", text: `Refunding your pledge from "${campaign.title}"…` });
    try {
      const tx = {{camel_name}}
        .refund(campaign.id, address)
        .signer(publicKey, [coin.cap.GAS(), {{camel_name}}.cap.BACKER_AUTH(campaign.id, address)]);
      const outcome = await send(tx, { estimateGas: true });
      setStatus(formatTxOutcome(`Refunded your pledge from "${campaign.title}"`, outcome));
    } catch (err) {
      setStatus(formatTxError(err));
    } finally {
      setActiveId(null);
    }
  };

  return (
    <DappShell
      badge="Crowdfund Vault"
      icon="CF"
      subtitle="Time-locked KDA crowdfunding held in a Pact capability-guarded vault"
      connectOpen={connectOpen}
      onConnectOpenChange={setConnectOpen}
      status={status}
      onDismissStatus={() => setStatus(null)}
    >
      <section style={ui.statGrid} aria-label="Crowdfund overview">
        <StatCard
          label="Campaigns"
          value={campaigns.length}
          sub={`${stats.activeCount} active`}
        />
        <StatCard
          label="Total Raised"
          value={`${formatDecimal(stats.totalRaised, { minDecimals: 2, maxDecimals: 4 })} KDA`}
          sub={vaultAccount ? `Vault ${shortenAccount(vaultAccount)}` : "Loading vault…"}
        />
        <StatCard
          label="Funded"
          value={stats.fundedCount}
          sub={`${stats.claimedCount} claimed`}
        />
        <StatCard
          label="Your Active Pledges"
          value={isConnected ? stats.myActiveCount : "—"}
          sub={
            isConnected
              ? `${formatDecimal(stats.myPledgeTotal, { minDecimals: 2, maxDecimals: 4 })} KDA backed`
              : "Connect a wallet"
          }
        />
      </section>

      <div style={ui.between}>
        <Tabs
          items={[
            { id: "campaigns", label: `Campaigns (${campaigns.length})` },
            { id: "create", label: "Launch Campaign" },
          ]}
          active={tab}
          onChange={setTab}
        />
        {tab === "campaigns" && (
          <button
            type="button"
            onClick={() => void campaignsRead.refetch()}
            disabled={campaignsRead.isLoading}
            style={ui.ghostBtn}
          >
            {campaignsRead.isLoading ? "Refreshing…" : "Refresh"}
          </button>
        )}
      </div>

      {tab === "create" ? (
        <form style={ui.card} onSubmit={(e) => void handleCreateCampaign(e)}>
          <div style={ui.cardHead}>
            <h2 style={ui.cardTitle}>Launch a Crowdfunding Campaign</h2>
            {vaultAccount && <span style={{ ...ui.badge, ...ui.mono }}>Vault: {shortenAccount(vaultAccount)}</span>}
          </div>
          <p style={ui.muted}>
            Pledges are held in the contract&apos;s coin vault. Claim the full pool once your goal is reached; if the
            deadline passes short of the goal, every backer can reclaim 100% of their KDA.
          </p>

          <div style={ui.fieldGroup}>
            <label htmlFor="cf-title" style={ui.label}>
              Campaign title
            </label>
            <input
              id="cf-title"
              type="text"
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              placeholder="e.g. Open-Source Chainweb Node Kit"
              maxLength={100}
              style={ui.input}
              required
            />
          </div>

          <div style={ui.fieldGroup}>
            <label htmlFor="cf-desc" style={ui.label}>
              Description
            </label>
            <textarea
              id="cf-desc"
              rows={3}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              placeholder="Describe what you are building and how funds will be used."
              maxLength={400}
              style={ui.textarea}
            />
          </div>

          <div style={ui.grid2}>
            <div style={ui.fieldGroup}>
              <label htmlFor="cf-goal" style={ui.label}>
                Funding goal (KDA)
              </label>
              <input
                id="cf-goal"
                type="text"
                inputMode="decimal"
                value={goal}
                onChange={(e) => setGoal(e.target.value)}
                placeholder="25.0"
                style={ui.input}
                required
              />
            </div>

            <div style={ui.fieldGroup}>
              <span style={ui.label}>Campaign deadline</span>
              <div style={ui.row}>
                {DEADLINE_PRESETS.map((preset) => (
                  <button
                    key={preset.seconds}
                    type="button"
                    onClick={() => setDurationSec(preset.seconds)}
                    style={{
                      ...ui.ghostBtn,
                      ...(durationSec === preset.seconds
                        ? { border: "1px solid var(--dapp-accent, #2563eb)", color: "#60a5fa" }
                        : {}),
                    }}
                  >
                    {preset.label}
                  </button>
                ))}
              </div>
            </div>
          </div>

          <div style={ui.between}>
            <span style={ui.muted}>
              {isConnected ? `Creator: ${shortenAccount(address ?? "")}` : "Connect a wallet to launch"}
            </span>
            <button type="submit" disabled={isPending} style={ui.primaryBtn}>
              {isPending ? "Launching…" : isConnected ? "Launch Campaign" : "Connect Wallet"}
            </button>
          </div>
        </form>
      ) : (
        <section style={ui.stack} aria-label="Campaigns">
          {campaignsRead.error !== null && (
            <div style={ui.card}>
              <p style={{ ...ui.muted, color: "#f87171" }}>
                Failed to load campaigns: {campaignsRead.error.message}
              </p>
            </div>
          )}

          {sortedCampaigns.length === 0 ? (
            <div style={ui.card}>
              <div style={ui.empty}>
                <p style={{ margin: "0 0 10px" }}>No crowdfunding campaigns yet.</p>
                <button type="button" onClick={() => setTab("create")} style={ui.primaryBtn}>
                  Launch First Campaign
                </button>
              </div>
            </div>
          ) : (
            sortedCampaigns.map((campaign) => {
              const state = campaignState(campaign, nowMs);
              const badge = stateBadge(state);
              const deadlineMs = parseTime(campaign.deadline).getTime();
              const isExpired = nowMs >= deadlineMs;
              const isFunded = compareDecimal(campaign.raised, campaign.goal) >= 0;
              const goalNum = Number(campaign.goal);
              const raisedNum = Number(campaign.raised);
              const pct = goalNum > 0 ? Math.min(100, Math.round((raisedNum / goalNum) * 100)) : 0;
              const isCreator = address !== null && campaign.creator === address;
              const myPledge = pledgeByCampaign.get(campaign.id);
              const canPledge = !campaign.claimed && !isExpired;
              const canClaim = isCreator && !campaign.claimed && isFunded;
              const canRefund = myPledge !== undefined && !myPledge.refunded && isExpired && !isFunded;
              const busy = isPending && activeId === campaign.id;
              const pledgeValue = pledgeInputs[campaign.id] ?? "5";

              return (
                <article key={campaign.id} style={ui.card}>
                  <div style={ui.between}>
                    <div style={ui.row}>
                      <h3 style={{ margin: 0, fontSize: 15, fontWeight: 700 }}>{campaign.title}</h3>
                      <span style={badge.style}>{badge.label}</span>
                      {isCreator && <span style={{ ...ui.badge, ...ui.badgeAccent }}>Creator</span>}
                      {myPledge !== undefined && (
                        <span style={ui.badge}>
                          {myPledge.refunded
                            ? "Refunded"
                            : `Your pledge: ${formatDecimal(myPledge.amount, { minDecimals: 2, maxDecimals: 4 })} KDA`}
                        </span>
                      )}
                    </div>
                    <span style={{ fontSize: 12, color: "var(--dapp-muted, #a1a1aa)" }}>
                      {campaign.claimed ? "Completed" : formatCountdown(deadlineMs, nowMs)}
                    </span>
                  </div>

                  {campaign.description.length > 0 && <p style={ui.muted}>{campaign.description}</p>}

                  <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                    <div style={ui.progressTrack} aria-label={`${pct}% funded`}>
                      <div style={{ ...ui.progressFill, width: `${pct}%` }} />
                    </div>
                    <div style={{ ...ui.between, fontSize: 12 }}>
                      <span>
                        <strong>{formatDecimal(campaign.raised, { minDecimals: 2, maxDecimals: 4 })} KDA</strong>
                        <span style={{ color: "var(--dapp-muted, #a1a1aa)" }}>
                          {" "}
                          raised of {formatDecimal(campaign.goal, { minDecimals: 2, maxDecimals: 4 })} KDA ({pct}%)
                        </span>
                      </span>
                      <span style={{ color: "var(--dapp-muted, #a1a1aa)" }}>
                        {campaign["backer-count"].toString()} backer{campaign["backer-count"] === 1n ? "" : "s"} · by{" "}
                        <span style={ui.mono}>{shortenAccount(campaign.creator)}</span>
                      </span>
                    </div>
                  </div>

                  {(canPledge || canClaim || canRefund) && (
                    <div style={{ ...ui.between, paddingTop: 4 }}>
                      {canPledge ? (
                        <div style={ui.row}>
                          <input
                            aria-label={`Pledge KDA to ${campaign.title}`}
                            type="text"
                            inputMode="decimal"
                            value={pledgeValue}
                            onChange={(e) =>
                              setPledgeInputs((prev) => ({ ...prev, [campaign.id]: e.target.value }))
                            }
                            placeholder="5.0"
                            style={{ ...ui.input, width: 110 }}
                          />
                          <button
                            type="button"
                            disabled={isPending}
                            onClick={() => void handlePledge(campaign)}
                            style={ui.primaryBtn}
                          >
                            {busy ? "Pledging…" : isConnected ? "Pledge KDA" : "Connect to Pledge"}
                          </button>
                        </div>
                      ) : (
                        <span />
                      )}

                      <div style={ui.row}>
                        {canClaim && (
                          <button
                            type="button"
                            disabled={isPending}
                            onClick={() => void handleClaim(campaign)}
                            style={ui.successBtn}
                          >
                            {busy
                              ? "Claiming…"
                              : `Claim ${formatDecimal(campaign.raised, { minDecimals: 2, maxDecimals: 4 })} KDA`}
                          </button>
                        )}
                        {canRefund && (
                          <button
                            type="button"
                            disabled={isPending}
                            onClick={() => void handleRefund(campaign)}
                            style={ui.dangerBtn}
                          >
                            {busy ? "Refunding…" : "Reclaim Refund"}
                          </button>
                        )}
                      </div>
                    </div>
                  )}
                </article>
              );
            })
          )}
        </section>
      )}
    </DappShell>
  );
}

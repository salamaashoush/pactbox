import type { UnsignedCommand, Wallet } from "@pact-toolbox/wallet";

import type { CallAnswer, CallRequest, DeployReport, SignAnswer, StepProgress } from "./protocol.ts";
import type { Session } from "./session.ts";

/** What `wallet` answers for `commands`; a wallet that fails or declines answers with its reason. */
export async function signWith(wallet: Wallet, commands: readonly UnsignedCommand[]): Promise<SignAnswer> {
  try {
    return { ok: true, commands: await wallet.sign(commands) };
  } catch (error) {
    return { ok: false, error: error instanceof Error ? error.message : String(error) };
  }
}

/**
 * Sends a call `wallet` signs: the session builds it unsigned, the wallet
 * signs the command, and the session verifies every signature before it
 * sends.
 */
export async function sendCall(session: Session, wallet: Wallet, request: CallRequest): Promise<CallAnswer> {
  const built = await session.call("build", [request]);
  if ("error" in built) return built;
  const answer = await signWith(wallet, [built.command]);
  if (!answer.ok) return { error: answer.error };
  const sent = await session.call("submit", [built.command, answer.commands[0] ?? built.command]);
  if ("error" in sent) return sent;
  return { code: built.code, call: built.call, data: built.data, shown: sent.shown };
}

/**
 * A deploy `wallet` signs, step by step: each step's progress as it lands,
 * then the report. A signature the wallet declines fails its step with the
 * wallet's reason, and the deploy goes on as the engine decides.
 */
export async function deployWith(
  session: Session,
  wallet: Wallet,
  network: string,
  onProgress: (progress: StepProgress) => void,
): Promise<DeployReport> {
  let halt = await session.call("deployBegin", [network]);
  for (;;) {
    if ("error" in halt) return halt;
    for (const step of halt.progress) onProgress(step);
    if ("done" in halt) return halt.done;
    halt = await session.call("deployAnswer", [await signWith(wallet, halt.sign.commands)]);
  }
}

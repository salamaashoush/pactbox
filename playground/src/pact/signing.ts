import type { CallAnswer, CallRequest, DeployReport, StepProgress } from "./protocol.ts";
import type { Session } from "./session.ts";

/** Any quicksign signer (the dev wallet or a wallet adapter): quicksign in, quicksign out. */
export interface QuicksignWallet {
  readonly id: string;
  readonly name: string;
  sign(request: string): Promise<string>;
}

/** A wallet that failed or declined, as quicksign words a refusal of the whole request. */
function refusal(error: unknown): string {
  const msg = error instanceof Error ? error.message : String(error);
  return JSON.stringify({ error: { type: "reject", msg } });
}

async function signed(wallet: QuicksignWallet, request: string): Promise<string> {
  try {
    return await wallet.sign(request);
  } catch (error) {
    return refusal(error);
  }
}

/**
 * Sends a call `wallet` signs: the session builds it unsigned, the wallet
 * answers the quicksign request, and the session verifies every signature
 * before it sends.
 */
export async function sendCall(
  session: Session,
  wallet: QuicksignWallet,
  request: CallRequest,
): Promise<CallAnswer> {
  const built = await session.call("build", [request]);
  if ("error" in built) return built;
  const response = await signed(wallet, built.request);
  const sent = await session.call("submit", [built.request, response]);
  if ("error" in sent) return sent;
  return { code: built.code, call: built.call, data: built.data, ...sent };
}

/**
 * A deploy `wallet` signs, step by step: each step's progress as it lands,
 * then the report. A signature the wallet declines fails its step with the
 * wallet's reason, and the deploy goes on as the engine decides.
 */
export async function deployWith(
  session: Session,
  wallet: QuicksignWallet,
  network: string,
  onProgress: (progress: StepProgress) => void,
): Promise<DeployReport> {
  let halt = await session.call("deployBegin", [network]);
  for (;;) {
    if ("error" in halt) return halt;
    for (const step of halt.progress) onProgress(step);
    if ("done" in halt) return halt.done;
    halt = await session.call("deployAnswer", [await signed(wallet, halt.sign.request)]);
  }
}

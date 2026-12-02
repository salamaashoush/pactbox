let nextGradientId = 0;

/**
 * Crisp 36x36 squircle brand icons for Kadena ecosystem wallets, used by
 * `ConnectDialog` and `AccountPicker` when an adapter does not supply a custom
 * image `icon`.
 */
export function WalletBrandIcon(props: { readonly id: string; readonly size?: number }) {
  const size = props.size ?? 36;
  const uid = ++nextGradientId;
  switch (props.id) {
    case "playground":
    case "dev": {
      const gradId = `pw-dev-grad-${uid}`;
      return (
        <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
          <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
          <path
            d="M12.5 11v14M12.5 18l7.5-7M15.8 14.8L23.5 25"
            stroke="#fff"
            stroke-width="2.6"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
          <defs>
            <linearGradient id={gradId} x1="2" y1="2" x2="34" y2="34" gradientUnits="userSpaceOnUse">
              <stop stop-color="#3b82f6" />
              <stop offset="1" stop-color="#1d4ed8" />
            </linearGradient>
          </defs>
        </svg>
      );
    }
    case "ecko": {
      const gradId = `pw-ecko-grad-${uid}`;
      return (
        <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
          <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
          <path
            d="M11.5 18c0-3.6 2.9-6.5 6.5-6.5 2.4 0 4.5 1.3 5.6 3.2l-5.6 3.3 5.6 3.3c-1.1 1.9-3.2 3.2-5.6 3.2-3.6 0-6.5-2.9-6.5-6.5Z"
            fill="#fff"
          />
          <circle cx="24" cy="18" r="2" fill="#fbcfe8" />
          <defs>
            <linearGradient id={gradId} x1="0" y1="0" x2="36" y2="36" gradientUnits="userSpaceOnUse">
              <stop stop-color="#ec4899" />
              <stop offset="1" stop-color="#9333ea" />
            </linearGradient>
          </defs>
        </svg>
      );
    }
    case "chainweaver": {
      const gradId = `pw-cw-grad-${uid}`;
      return (
        <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
          <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
          <path
            d="M18 9.5L25.5 13.8v8.4L18 26.5l-7.5-4.3v-8.4L18 9.5Z"
            stroke="#fff"
            stroke-width="2.2"
            stroke-linejoin="round"
          />
          <path d="M18 14v8M14.5 16l7 4M21.5 16l-7 4" stroke="#6ee7b7" stroke-width="1.8" stroke-linecap="round" />
          <defs>
            <linearGradient id={gradId} x1="0" y1="0" x2="36" y2="36" gradientUnits="userSpaceOnUse">
              <stop stop-color="#10b981" />
              <stop offset="1" stop-color="#047857" />
            </linearGradient>
          </defs>
        </svg>
      );
    }
    case "walletconnect": {
      const gradId = `pw-wc-grad-${uid}`;
      return (
        <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
          <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
          <path
            d="M12.2 15.2c3.2-3.1 8.4-3.1 11.6 0l.4.4c.2.2.2.5 0 .7l-1.3 1.3c-.1.1-.3.1-.4 0l-.5-.5c-2.2-2.2-5.8-2.2-8 0l-.6.5c-.1.1-.3.1-.4 0l-1.3-1.3c-.2-.2-.2-.5 0-.7l.5-.4Zm14.3 2.7 1.1 1.1c.2.2.2.5 0 .7l-5.2 5.1c-.2.2-.6.2-.8 0l-3.7-3.6c-.1-.1-.2-.1-.2 0l-3.7 3.6c-.2.2-.6.2-.8 0L8 19.7c-.2-.2-.2-.5 0-.7l1.1-1.1c.2-.2.6-.2.8 0l3.7 3.6c.1.1.2.1.2 0l3.7-3.6c.2-.2.6-.2.8 0l3.7 3.6c.1.1.2.1.2 0l3.7-3.6c.2-.2.6-.2.8 0Z"
            fill="#fff"
          />
          <defs>
            <linearGradient id={gradId} x1="0" y1="0" x2="36" y2="36" gradientUnits="userSpaceOnUse">
              <stop stop-color="#3b99fc" />
              <stop offset="1" stop-color="#2563eb" />
            </linearGradient>
          </defs>
        </svg>
      );
    }
    case "magic": {
      const gradId = `pw-magic-grad-${uid}`;
      return (
        <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
          <rect width="36" height="36" rx="10" fill={`url(#${gradId})`} />
          <path
            d="M18 9.5l2.2 6.3 6.3 2.2-6.3 2.2L18 26.5l-2.2-6.3L9.5 18l6.3-2.2L18 9.5Z"
            fill="#fff"
          />
          <defs>
            <linearGradient id={gradId} x1="0" y1="0" x2="36" y2="36" gradientUnits="userSpaceOnUse">
              <stop stop-color="#8b5cf6" />
              <stop offset="1" stop-color="#6d28d9" />
            </linearGradient>
          </defs>
        </svg>
      );
    }
    default:
      return (
        <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden="true">
          <rect width="36" height="36" rx="10" fill="#3f3f46" />
          <rect x="9.5" y="11.5" width="17" height="13" rx="3" stroke="#fff" stroke-width="2" />
          <circle cx="22" cy="18" r="1.5" fill="#fff" />
        </svg>
      );
  }
}

const AVATAR_PALETTE: readonly [string, string][] = [
  ["#3b82f6", "#6366f1"],
  ["#10b981", "#06b6d4"],
  ["#ec4899", "#f43f5e"],
  ["#f59e0b", "#ef4444"],
  ["#8b5cf6", "#d946ef"],
  ["#14b8a6", "#3b82f6"],
];

/** Deterministic gradient avatar circle derived from a Kadena account name. */
export function AccountAvatar(props: {
  readonly seed: string;
  readonly label?: string;
  readonly size?: number;
}) {
  function paletteIndex(): number {
    let hash = 0;
    const s = props.seed;
    for (let i = 0; i < s.length; i++) {
      hash = (hash * 31 + s.charCodeAt(i)) | 0;
    }
    return Math.abs(hash) % AVATAR_PALETTE.length;
  }

  function initial(): string {
    const raw = (props.label ?? props.seed).replace(/^k:/, "").trim();
    return (raw[0] ?? "K").toUpperCase();
  }

  function bg(): string {
    const [from, to] = AVATAR_PALETTE[paletteIndex()]!;
    return `linear-gradient(135deg, ${from}, ${to})`;
  }

  function px(): string {
    return `${String(props.size ?? 22)}px`;
  }

  function fontSize(): string {
    return `${String(Math.max(10, Math.round((props.size ?? 22) * 0.48)))}px`;
  }

  return (
    <span
      aria-hidden="true"
      style={{
        display: "inline-flex",
        "align-items": "center",
        "justify-content": "center",
        width: px(),
        height: px(),
        "border-radius": "9999px",
        background: bg(),
        color: "#ffffff",
        "font-size": fontSize(),
        "font-weight": "700",
        "line-height": "1",
        "flex-shrink": "0",
        "user-select": "none",
      }}
    >
      {initial()}
    </span>
  );
}

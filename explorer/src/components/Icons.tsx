/**
 * Compact, 100% offline inline SVG icons + PactBox hexagonal emerald-cyan mark.
 */

interface IconProps {
  readonly size?: number;
  readonly class?: string;
}

function Svg(props: IconProps & { readonly children: unknown }) {
  const s = () => props.size ?? 15;
  return (
    <svg
      width={s()}
      height={s()}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="2"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
      class={props.class}
    >
      {props.children as never}
    </svg>
  );
}

export function PactBoxLogo(props: IconProps) {
  const s = () => props.size ?? 24;
  return (
    <svg width={s()} height={s()} viewBox="0 0 32 32" fill="none" aria-hidden="true" class={props.class}>
      <defs>
        <linearGradient id="pb-hex" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stop-color="#10b981" />
          <stop offset="100%" stop-color="#0284c7" />
        </linearGradient>
      </defs>
      <path d="M16 2.5 27.5 9.2v13.6L16 29.5 4.5 22.8V9.2z" fill="#070b0e" stroke="url(#pb-hex)" stroke-width="2.2" />
      <path d="M16 8.5 22.5 12.2v7.6L16 23.5l-6.5-3.7v-7.6z" stroke="#34d399" stroke-width="1.6" />
      <path d="M16 2.5v6M27.5 9.2l-5 3M27.5 22.8l-5-3M16 29.5v-6M4.5 22.8l5-3M4.5 9.2l5 3" stroke="#38bdf8" stroke-opacity="0.55" stroke-width="1.2" />
      <circle cx="16" cy="16" r="2.4" fill="#38bdf8" />
    </svg>
  );
}

export function IconSearch(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <circle cx="11" cy="11" r="7" />
      <path d="m20 20-3.5-3.5" />
    </Svg>
  );
}

export function IconLayers(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="m12 3 9 4.5-9 4.5-9-4.5Z" />
      <path d="m3 12 9 4.5 9-4.5" />
      <path d="m3 16.5 9 4.5 9-4.5" />
    </Svg>
  );
}

export function IconBox(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z" />
      <path d="m3.3 7 8.7 5 8.7-5M12 22V12" />
    </Svg>
  );
}

export function IconActivity(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="M22 12h-4l-3 9L9 3l-3 9H2" />
    </Svg>
  );
}

export function IconZap(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="M13 2 3 14h9l-1 8 10-12h-9z" />
    </Svg>
  );
}

export function IconUsers(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <circle cx="9" cy="7" r="4" />
      <path d="M2 21v-2a4 4 0 0 1 4-4h6a4 4 0 0 1 4 4v2" />
      <path d="M16 3.13a4 4 0 0 1 0 7.75M22 21v-2a4 4 0 0 0-3-3.87" />
    </Svg>
  );
}

export function IconCode(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="m16 18 6-6-6-6M8 6l-6 6 6 6" />
    </Svg>
  );
}

export function IconTerminal(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="m4 17 6-6-6-6M12 19h8" />
    </Svg>
  );
}

export function IconPause(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <rect x="6" y="4" width="4" height="16" rx="1" />
      <rect x="14" y="4" width="4" height="16" rx="1" />
    </Svg>
  );
}

export function IconPlay(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="m6 4 14 8-14 8Z" />
    </Svg>
  );
}

export function IconRefresh(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="M21 12a9 9 0 1 1-2.64-6.36" />
      <path d="M21 3v6h-6" />
    </Svg>
  );
}

export function IconSun(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41" />
    </Svg>
  );
}

export function IconMoon(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="M21 12.79A9 9 0 1 1 11.21 3a7 7 0 0 0 9.79 9.79Z" />
    </Svg>
  );
}

export function IconCopy(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <rect x="9" y="9" width="13" height="13" rx="2" />
      <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
    </Svg>
  );
}

export function IconCheck(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="M20 6 9 17l-5-5" />
    </Svg>
  );
}

export function IconArrowRight(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="M5 12h14M13 5l7 7-7 7" />
    </Svg>
  );
}

export function IconClock(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 7v5l3 2" />
    </Svg>
  );
}

export function IconCamera(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="M14.5 4h-5L7 7H4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V9a2 2 0 0 0-2-2h-3Z" />
      <circle cx="12" cy="13" r="3" />
    </Svg>
  );
}

export function IconUndo(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="M3 7v6h6" />
      <path d="M21 17a9 9 0 0 0-9-9 9 9 0 0 0-6 2.3L3 13" />
    </Svg>
  );
}

export function IconShield(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10Z" />
    </Svg>
  );
}

export function IconX(p: IconProps) {
  return (
    <Svg size={p.size} class={p.class}>
      <path d="M18 6 6 18M6 6l12 12" />
    </Svg>
  );
}

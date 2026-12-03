import { ActionMenu, type MenuAction } from "@barqjs/arc";
import { Show } from "@barqjs/core";
import { Check } from "@barqjs/lucide/icons/check";
import { ChevronDown } from "@barqjs/lucide/icons/chevron-down";
import { Cpu } from "@barqjs/lucide/icons/cpu";
import { Shield } from "@barqjs/lucide/icons/shield";

import {
  COMPILE_TARGETS,
  type CompileTarget,
  TARGET_INFO,
} from "../pact/target.ts";
import { shell } from "../shell.ts";

export interface TargetSwitcherProps {
  readonly target: CompileTarget;
  readonly onSelect: (target: CompileTarget) => void;
}

/**
 * Compact top-bar compilation target pill placed beside the Project switcher.
 * Uses `@barqjs/arc`'s `ActionMenu size="xs"` with the shared `shell.pillButton`
 * chrome so header height and visual grammar remain identical across targets.
 */
export function TargetSwitcher(props: TargetSwitcherProps) {
  const info = () => TARGET_INFO[props.target];

  const actions = (): readonly MenuAction[] =>
    COMPILE_TARGETS.map((entry) => ({
      id: entry.id,
      label: `${entry.label} — ${entry.description}`,
      icon: entry.id === props.target ? <Check /> : entry.supportsZk ? <Shield /> : <Cpu />,
      onAction: () => {
        if (entry.id !== props.target) props.onSelect(entry.id);
      },
    }));

  return (
    <ActionMenu
      size="xs"
      label="Switch compilation target"
      actions={actions()}
      trigger={
        <button
          type="button"
          class={shell.pillButton}
          aria-label={`Compilation target: ${info().label}`}
          title={`${info().label} (${info().description})`}
        >
          <Show
            when={info().supportsZk}
            fallback={<Cpu class={shell.glyph} aria-hidden="true" />}
          >
            <Shield class={shell.glyph} aria-hidden="true" />
          </Show>
          <span>{info().shortLabel}</span>
          <Show when={info().supportsZk}>
            <span class={shell.pillMeta}>
              {info().id === "midnight" ? "BLS12-381" : "BN254"}
            </span>
          </Show>
          <ChevronDown class={shell.pillChevron} aria-hidden="true" />
        </button>
      }
    />
  );
}

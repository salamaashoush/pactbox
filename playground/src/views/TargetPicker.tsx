import { type ContextGroup, ContextPicker } from "@barqjs/arc";
import { Cpu } from "@barqjs/lucide/icons/cpu";
import { Shield } from "@barqjs/lucide/icons/shield";

import { COMPILE_TARGETS, type CompileTarget, TARGET_INFO } from "../pact/target.ts";

/** What the checker and the inspector compile for, as options. */
export function targetGroups(): ContextGroup[] {
  return [
    {
      id: "targets",
      label: "Compilation target",
      options: COMPILE_TARGETS.map((entry) => ({
        id: entry.id,
        label: entry.label,
        description: entry.description,
        icon: entry.supportsZk ? <Shield /> : <Cpu />,
      })),
    },
  ];
}

export interface TargetPickerProps {
  readonly target: CompileTarget;
  readonly onSelect: (target: CompileTarget) => void;
}

/** The title bar's compilation target, beside the project. */
export function TargetPicker(props: TargetPickerProps) {
  const info = () => TARGET_INFO[props.target];
  return (
    <ContextPicker
      label="Compilation target"
      value={props.target}
      groups={targetGroups()}
      trigger={{
        label: info().shortLabel,
        icon: info().supportsZk ? <Shield aria-hidden="true" /> : <Cpu aria-hidden="true" />,
        meta: info().supportsZk ? (info().id === "midnight" ? "BLS12-381" : "BN254") : undefined,
      }}
      onSelect={(id) => {
        const chosen = COMPILE_TARGETS.find((entry) => entry.id === id);
        if (chosen !== undefined && chosen.id !== props.target) props.onSelect(chosen.id);
      }}
    />
  );
}

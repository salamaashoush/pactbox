import { Button, Inline, Input, NativeSelect, NativeSelectOption, Text } from "@barqjs/arc";
import { createEffect, createSignal } from "@barqjs/core";

export function ChainFilter(props: {
  readonly chains: readonly string[];
  readonly value: string | null;
  readonly onChange: (chain: string | null) => void;
}) {
  return (
    <NativeSelect
      size="sm"
      aria-label="Chain"
      value={props.value ?? ""}
      onChange={(e: Event) => props.onChange((e.currentTarget as HTMLSelectElement).value || null)}
    >
      <NativeSelectOption value="">All chains</NativeSelectOption>
      {props.chains.map((c) => (
        <NativeSelectOption value={c}>{`Chain ${c}`}</NativeSelectOption>
      ))}
    </NativeSelect>
  );
}

/** A text field applied on Enter, for a filter that reloads the list. */
export function TextFilter(props: {
  readonly label: string;
  readonly placeholder?: string;
  readonly value: string | null;
  readonly onChange: (value: string | null) => void;
}) {
  const [draft, setDraft] = createSignal(props.value ?? "");
  createEffect(
    () => props.value,
    (value) => {
      setDraft(value ?? "");
    },
  );
  return (
    <form
      onSubmit={(e: Event) => {
        e.preventDefault();
        props.onChange(draft().trim() || null);
      }}
    >
      <Input
        size="sm"
        type="search"
        aria-label={props.label}
        placeholder={props.placeholder ?? props.label}
        value={draft()}
        onInput={(e: Event) => setDraft((e.currentTarget as HTMLInputElement).value)}
      />
    </form>
  );
}

export function NumberFilter(props: {
  readonly label: string;
  readonly value: number | null;
  readonly onChange: (value: number | null) => void;
}) {
  return (
    <TextFilter
      label={props.label}
      value={props.value === null ? null : String(props.value)}
      onChange={(raw) => props.onChange(raw !== null && /^\d+$/.test(raw) ? Number(raw) : null)}
    />
  );
}

/** Previous and Next over a cursor-paged list, which can only step one page at a time. */
export function CursorPager(props: {
  readonly page: number;
  readonly hasNext: boolean;
  readonly onPrevious: () => void;
  readonly onNext: () => void;
}) {
  return (
    <Inline gap={2} align="center" justify="between">
      <Text as="span" size="xs" color="muted">
        {`Page ${String(props.page + 1)}`}
      </Text>
      <Inline gap={1}>
        <Button size="sm" variant="outline" isDisabled={props.page === 0} onPress={props.onPrevious}>
          Previous
        </Button>
        <Button size="sm" variant="outline" isDisabled={!props.hasNext} onPress={props.onNext}>
          Next
        </Button>
      </Inline>
    </Inline>
  );
}

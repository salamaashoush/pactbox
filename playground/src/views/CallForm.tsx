import {
  Button,
  Chip,
  Code,
  CopyButton,
  type DescriptionItem,
  DescriptionList,
  IconButton,
  Inline,
  InlineAlert,
  OptionGroup,
  SegmentedControl,
  SplitButton,
  Stack,
  StatusIcon,
  Text,
  type SchemaValue,
  SchemaValueField,
  ValueInspector,
  inspectJsonText,
  schemaValueDefault,
  setServerErrors,
  useArcForm,
} from "@barqjs/arc";
import { layout, type } from "@barqjs/arc/style";
import { TraceView } from "@barqjs/arc-workbench";
import { Eye } from "@barqjs/lucide/icons/eye";
import { EyeOff } from "@barqjs/lucide/icons/eye-off";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { Ellipsis } from "@barqjs/lucide/icons/ellipsis";
import { Plus } from "@barqjs/lucide/icons/plus";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@barqjs/ui/dropdown-menu";
import { Popover, PopoverAnchor, PopoverContent } from "@barqjs/ui/popover";
import { FlaskConical } from "@barqjs/lucide/icons/flask-conical";
import { History } from "@barqjs/lucide/icons/history";
import { Send } from "@barqjs/lucide/icons/send";
import { BookOpen } from "@barqjs/lucide/icons/book-open";
import {
  type Child,
  For,
  Show,
  createMemo,
  createSignal,
  onSettled,
} from "@barqjs/core";
import type {
  CallAnswer,
  CallArg,
  CallRequest,
  CallSigner,
  DevAccount,
  Shown,
  SurfaceDef,
} from "../pact/protocol.ts";
import type { TransactionData } from "../pact/transactions.ts";
import { inspectedOf } from "@pact-toolbox/wallet-ui/dev";
import { shell } from "../shell.ts";

/** A capability a signer can scope its signature to, with its parameters. */
export interface OfferedCap {
  name: string;
  params: SurfaceDef["params"];
  docs: string | null;
}

interface Values {
  args: string[];
  pact: boolean[];
  keys: string[][];
  preds: string[];
  sender: string;
  signers: string[];
  caps: Record<string, string[]>;
  /** Signers allowed to sign with no capability: for anything the code does. */
  unrestricted: Record<string, boolean>;
  capArgs: Record<string, string[][]>;
  gasLimit: string;
  gasPrice: string;
}

export interface CallFormProps {
  chain: number;
  module: string;
  def: SurfaceDef;
  caps: readonly OfferedCap[];
  accounts: readonly DevAccount[];
  /** The account the status bar names: the sender and signer a send starts with. */
  account: string | undefined;
  /** A call recorded earlier, to fill the form with again. */
  initial: CallRequest | undefined;
  watched: boolean;
  call: (
    request: CallRequest,
  ) => Promise<{ answer: CallAnswer; recorded: TransactionData }>;
  onWatch: (request: CallRequest) => void;
  onShowTransaction: (id: string) => void;
  onShowInCode: () => void;
}

const PREDICATES = [
  { value: "keys-all", label: "All keys" },
  { value: "keys-any", label: "Any key" },
  { value: "keys-2", label: "Two keys" },
];

/** The form's field for the `i`th of a list of values. */
function nth<const P extends string>(list: P, i: number): `${P}[${number}]` {
  return `${list}[${String(i)}]` as `${P}[${number}]`;
}

type Param = SurfaceDef["params"][number];

/** How a parameter is entered, by the schema the engine gives its type. */
type Entry =
  | "string"
  | "integer"
  | "number"
  | "boolean"
  | "time"
  | "keyset"
  | "built"
  | "json";

function entryOf(param: Param): Entry {
  const schema = param.schema;
  if (schema["x-guard"] === true) return "keyset";
  if (schema.type === "object" || schema.type === "array") return "built";
  if (schema.type === "string")
    return schema.format === "date-time" ? "time" : "string";
  if (
    schema.type === "integer" ||
    schema.type === "number" ||
    schema.type === "boolean"
  ) {
    return schema.type;
  }
  return "json";
}

/** The parameter's type in words: declared, else inferred. */
function typeOf(param: Param): string | null {
  return param.type ?? param.inferred;
}

/** The values a form holds for `request`, or the defaults. */
function initialValues(props: CallFormProps): Values {
  const params = props.def.params;
  const given = props.initial;
  const nameOf = (key: string): string | undefined =>
    props.accounts.find((a) => a.public === key)?.name;
  const values: Values = {
    args: params.map(() => ""),
    pact: params.map(() => false),
    keys: params.map(() => []),
    preds: params.map(() => "keys-all"),
    sender: props.account ?? props.accounts[0]?.name ?? "",
    signers: [],
    caps: {},
    unrestricted: {},
    capArgs: {},
    gasLimit: "",
    gasPrice: "0.00000001",
  };
  if (given === undefined) return values;
  given.args.forEach((arg, i) => {
    if (typeof arg === "string") {
      values.args[i] = arg;
    } else if ("pact" in arg) {
      values.args[i] = arg.pact;
      values.pact[i] = true;
    } else if (params[i] !== undefined && entryOf(params[i]) === "keyset") {
      const set = arg.value as { keys?: string[]; pred?: string };
      values.keys[i] = (set.keys ?? []).flatMap((k) => nameOf(k) ?? []);
      values.preds[i] = set.pred ?? "keys-all";
    }
  });
  const sender =
    props.accounts.find((a) => a.account === given.sender)?.name ??
    given.sender;
  values.sender = sender ?? values.sender;
  if (given.gasLimit !== undefined) values.gasLimit = String(given.gasLimit);
  if (given.gasPrice !== undefined) {
    values.gasPrice = given.gasPrice.toLocaleString("en", {
      maximumFractionDigits: 20,
      useGrouping: false,
    });
  }
  for (const signer of given.signers ?? []) {
    const name = nameOf(signer.public);
    if (name === undefined) continue;
    values.signers.push(name);
    values.caps[name] = signer.caps.map((c) => c.name);
    values.unrestricted[name] = signer.caps.length === 0;
    values.capArgs[name] = props.caps.map(
      (offered) => signer.caps.find((c) => c.name === offered.name)?.args ?? [],
    );
  }
  return values;
}

/**
 * A call of one function, its fields generated from the function's types:
 * Read runs it through `/local` unsigned in one press; Send opens the
 * signers, their capabilities and gas, simulates, then sends.
 */
export function CallForm(props: CallFormProps) {
  const form = useArcForm(() => ({ defaultValues: initialValues(props) }));
  /** The signer whose chip has its capabilities open. */
  const [editing, setEditing] = createSignal<string | undefined>();
  const [busy, setBusy] = createSignal<CallRequest["mode"] | undefined>();
  const [answer, setAnswer] = createSignal<
    | { mode: CallRequest["mode"]; answer: CallAnswer; recorded: TransactionData }
    | undefined
  >();
  /** The request a successful simulation ran, which Send must match. */
  const [simulated, setSimulated] = createSignal<string | undefined>();
  const values = form.useStore((state) => state.values);
  /** Values built field by field, by argument: held beside the form, which holds text. */
  const [trees, setTrees] = createSignal<readonly SchemaValue[]>(
    props.def.params.map((param, i) => {
      const given = props.initial?.args[i];
      return typeof given === "object" && "value" in given
        ? given.value
        : schemaValueDefault(param.schema);
    }),
  );
  /** What the engine refused inside a built argument, by its part's path. */
  const [refused, setRefused] = createSignal<
    ReadonlyMap<number, Record<string, string>>
  >(new Map());
  /** The sender the sole signer was last made to match. */
  let previousSender = form.state.values.sender;

  const accountKey = (name: string): string =>
    props.accounts.find((a) => a.name === name)?.public ?? "";
  const suggestions = createMemo(() => [
    ...props.accounts.map((a) => a.name),
    ...props.accounts.map((a) => a.account),
  ]);

  /** The request the form says, and each argument's field, to place an error on. */
  function build(mode: CallRequest["mode"]): {
    request: CallRequest;
    fields: string[];
  } {
    const v = form.state.values;
    const fields: string[] = [];
    const args: CallArg[] = props.def.params.map((param, i) => {
      fields.push(nth("args", i));
      if (v.pact[i] === true) return { pact: v.args[i] ?? "" };
      const entry = entryOf(param);
      if (entry === "keyset") {
        fields[i] = nth("keys", i);
        return {
          value: {
            keys: (v.keys[i] ?? []).map(accountKey),
            pred: v.preds[i] ?? "keys-all",
          },
        };
      }
      if (entry === "built") {
        fields[i] = `tree:${String(i)}`;
        return { value: trees()[i] ?? null };
      }
      return v.args[i] ?? "";
    });
    const request: CallRequest = {
      chain: props.chain,
      module: props.module,
      function: props.def.name,
      args,
      mode,
    };
    if (mode === "read") return { request, fields };
    const capFields: string[][] = [];
    const signers: CallSigner[] = v.signers.map((name) => {
      const chosen = v.caps[name] ?? [];
      const capRows: string[] = [];
      const caps = props.caps.flatMap((offered, j) => {
        if (!chosen.includes(offered.name)) return [];
        const typed = v.capArgs[name]?.[j] ?? [];
        capRows.push(`capArgs.${name}[${String(j)}]`);
        return [
          {
            name: offered.name,
            args: offered.params.map((p, k) => {
              const own = typed[k] ?? "";
              return own === "" ? linked(p.name) : own;
            }),
          },
        ];
      });
      capFields.push(capRows);
      return {
        public: accountKey(name),
        caps: v.unrestricted[name] === true ? [] : caps,
      };
    });
    request.sender =
      props.accounts.find((a) => a.name === v.sender)?.account ?? v.sender;
    request.signers = signers;
    request.gasPrice = Number(v.gasPrice);
    if (v.gasLimit !== "") request.gasLimit = Number(v.gasLimit);
    signers.forEach((_, i) => {
      for (const [j, row] of (capFields[i] ?? []).entries()) {
        fields.push(`signers.${String(i)}.caps.${String(j)}=${row}`);
      }
    });
    return { request, fields };
  }

  /** The function's argument a capability's parameter of the same name follows. */
  function linked(name: string): string {
    const i = props.def.params.findIndex((p) => p.name === name);
    return i === -1 ? "" : (values().args[i] ?? "");
  }

  /** Where an error the engine names (`args.2: ...`) belongs in the form. */
  function place(error: string, fields: string[]): void {
    const match = /^([\w.-]+): (.*)$/s.exec(error);
    const path = match?.[1];
    const message = match?.[2] ?? error;
    let field: string | undefined;
    const arg = /^args\.(\d+)(?:\.(.+))?$/.exec(path ?? "");
    if (arg !== null) {
      const i = Number(arg[1]);
      field = fields[i];
      if (field?.startsWith("tree:") === true) {
        setRefused(new Map([[i, { [arg[2] ?? ""]: message }]]));
        return;
      }
    }
    const cap = /^signers\.(\d+)\.caps\.(\d+)\.args\.(\d+)$/.exec(path ?? "");
    if (cap !== null) {
      const row = fields
        .find((f) =>
          f.startsWith(`signers.${cap[1] ?? ""}.caps.${cap[2] ?? ""}=`),
        )
        ?.split("=")[1];
      if (row !== undefined) field = `${row}[${cap[3] ?? ""}]`;
    }
    setServerErrors(
      form,
      field === undefined ? { form: error } : { fields: { [field]: message } },
    );
  }

  /** Signers with nothing chosen and no unrestricted signature allowed: the form says which. */
  function unscoped(): boolean {
    const v = form.state.values;
    const missing = v.signers.filter(
      (name) =>
        v.unrestricted[name] !== true && (v.caps[name] ?? []).length === 0,
    );
    if (missing.length === 0) return false;
    setServerErrors(form, {
      fields: Object.fromEntries(
        missing.map((name) => [
          `caps.${name}`,
          `Choose what ${name} signs for, or allow an unrestricted signature.`,
        ]),
      ),
    });
    return true;
  }

  async function run(mode: CallRequest["mode"]): Promise<void> {
    if (mode !== "read" && unscoped()) return;
    setRefused(new Map());
    const { request, fields } = build(mode);
    setBusy(mode);
    try {
      const done = await props.call(request);
      setAnswer({ mode, ...done });
      if ("error" in done.answer) {
        place(done.answer.error, fields);
        return;
      }
      if (mode === "simulate" && done.answer.shown.error === null) {
        form.setFieldValue("gasLimit", String(done.answer.shown.gas));
        setSimulated(JSON.stringify({ ...build("send").request, gasLimit: 0 }));
      }
      if (mode === "send") setSimulated(undefined);
    } finally {
      setBusy(undefined);
    }
  }

  /** Send is offered once the request as it stands now simulated cleanly. */
  const ready = createMemo(() => {
    values();
    trees();
    return (
      simulated() === JSON.stringify({ ...build("send").request, gasLimit: 0 })
    );
  });

  /**
   * A new signer starts scoped to what it signs for: the sender to gas, the
   * others to the capabilities the function acquires.
   */
  function scope(names: readonly string[]): void {
    const sender = form.state.values.sender;
    const alone = names.every((n) => n === sender);
    const acquired = props.caps
      .filter((c) =>
        props.def.acquires.some(
          (r) => r === c.name || `${props.module}.${r}` === c.name,
        ),
      )
      .map((c) => c.name);
    for (const name of names) {
      if (form.state.values.caps[name] !== undefined) continue;
      const preset =
        name !== sender
          ? acquired
          : alone
            ? ["coin.GAS", ...acquired]
            : ["coin.GAS"];
      form.setFieldValue(`caps.${name}`, preset);
    }
  }

  /** A sole signer that is the sender follows the sender: the one account acting. */
  function follow(sender: string): void {
    const v = form.state.values;
    const sole = v.signers.length === 1 ? v.signers[0] : undefined;
    if (sole === undefined || sole === sender) return;
    if (sole !== previousSender) return;
    form.setFieldValue("signers", [sender]);
    form.setFieldValue(`caps.${sender}`, v.caps[sole] ?? []);
    previousSender = sender;
  }

  /** A row's menu: how the value is entered. */
  function rowMenu(name: string, i: number) {
    return (
      <DropdownMenu>
        <DropdownMenuTrigger>
          <IconButton label={`${name} options`} size="sm" variant="ghost">
            <Ellipsis />
          </IconButton>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" aria-label={`${name} options`}>
          <DropdownMenuCheckboxItem
            checked={values().pact[i] === true}
            onCheckedChange={(on: boolean) =>
              form.setFieldValue(nth("pact", i), on)
            }
          >
            Write as a Pact expression
          </DropdownMenuCheckboxItem>
        </DropdownMenuContent>
      </DropdownMenu>
    );
  }

  function argumentField(param: Param, i: number) {
    const ty = typeOf(param);
    const entry = entryOf(param);
    const label = (
      <span
        class={shell.fieldLabel}
        title={
          param.type === null && ty !== null
            ? `${ty}, inferred`
            : (ty ?? "any value")
        }
      >
        <span>{param.name}</span>
        <Text as="span" size="xs" color="muted">
          {ty ?? "any"}
        </Text>
      </span>
    );
    const asPact = (): boolean => values().pact[i] === true;
    return (
      <div class={shell.row}>
        <div class={layout.grow}>
          <Show
            when={!asPact()}
            fallback={
              <form.AppField name={nth("args", i)}>
                {(field) => (
                  <field.TextField
                    label={label}
                    labelPlacement="start"
                    classes={{ control: type.mono }}
                    spellCheck={false}
                    placeholder="A Pact expression"
                  />
                )}
              </form.AppField>
            }
          >
            {entry === "string" ? (
              <form.AppField name={nth("args", i)}>
                {(field) => (
                  <field.SuggestionField
                    label={label}
                    labelPlacement="start"
                    suggestions={suggestions()}
                  />
                )}
              </form.AppField>
            ) : entry === "integer" || entry === "number" ? (
              <form.AppField name={nth("args", i)}>
                {(field) => (
                  <field.TextField
                    label={label}
                    labelPlacement="start"
                    inputMode={entry === "integer" ? "numeric" : "decimal"}
                    spellCheck={false}
                    placeholder={entry === "integer" ? "1" : "1.0"}
                  />
                )}
              </form.AppField>
            ) : entry === "boolean" ? (
              <form.AppField name={nth("args", i)}>
                {(field) => (
                  <field.SegmentedField
                    label={label}
                    labelPlacement="start"
                    size="sm"
                    items={[
                      { value: "true", label: "true" },
                      { value: "false", label: "false" },
                    ]}
                  />
                )}
              </form.AppField>
            ) : entry === "time" ? (
              <form.AppField name={nth("args", i)}>
                {(field) => (
                  <field.TextField
                    label={label}
                    labelPlacement="start"
                    spellCheck={false}
                    placeholder="2024-01-01T00:00:00Z"
                  />
                )}
              </form.AppField>
            ) : entry === "built" ? (
              <SchemaValueField
                label={label}
                labelPlacement="start"
                schema={param.schema}
                value={trees()[i] ?? null}
                onChange={(next) => {
                  setTrees(trees().map((tree, j) => (j === i ? next : tree)));
                  setRefused(new Map());
                }}
                partErrors={refused().get(i)}
                errorMessage={refused().get(i)?.[""]}
              />
            ) : entry === "keyset" ? (
              <div class={shell.row}>
                <span class={shell.fieldLabel}>{label}</span>
                <Stack gap={1}>
                  <AccountChips
                    label={`Keys of ${param.name}`}
                    accounts={props.accounts}
                    chosen={values().keys[i] ?? []}
                    onChange={(next) =>
                      form.setFieldValue(nth("keys", i), next)
                    }
                  />
                  <SegmentedControl
                    aria-label={`Predicate of ${param.name}`}
                    size="sm"
                    items={PREDICATES}
                    value={values().preds[i] ?? "keys-all"}
                    onChange={(next) =>
                      form.setFieldValue(nth("preds", i), next)
                    }
                  />
                </Stack>
              </div>
            ) : (
              <form.AppField name={nth("args", i)}>
                {(field) => (
                  <field.TextareaField
                    label={label}
                    labelPlacement="start"
                    rows={1}
                    classes={{ control: type.mono }}
                    spellCheck={false}
                    placeholder="JSON"
                  />
                )}
              </form.AppField>
            )}
          </Show>
        </div>
        {rowMenu(param.name, i)}
      </div>
    );
  }

  /** What a signer's chip says it signs for. */
  function scopeText(name: string): string {
    if (values().unrestricted[name] === true) return "anything";
    const caps = values().caps[name] ?? [];
    if (caps.length === 0) return "nothing yet";
    return caps.map((c) => c.split(".").at(-1) ?? c).join(", ");
  }

  /** A signer as a chip; pressed, it opens what the signer signs for. */
  function signerChip(name: string) {
    return (
      <Popover
        isOpen={editing() === name}
        onOpenChange={(open) => setEditing(open ? name : undefined)}
      >
        <PopoverAnchor>
          <Chip
            size="sm"
            variant="outline"
            tone={values().unrestricted[name] === true ? "warning" : undefined}
            onPress={() => setEditing(editing() === name ? undefined : name)}
            onRemove={() => {
              form.setFieldValue(
                "signers",
                form.state.values.signers.filter((s) => s !== name),
              );
            }}
            removeLabel={`Remove ${name}`}
          >
            {`${name} · ${scopeText(name)}`}
          </Chip>
        </PopoverAnchor>
        <PopoverContent
          placement="bottom start"
          class={shell.popover}
          aria-label={`What ${name} signs for`}
        >
          <Stack gap={2}>
            <form.AppField name={`caps.${name}`}>
              {(field) => (
                <field.CheckboxGroupField
                  isDisabled={values().unrestricted[name] === true}
                  label={`${name} signs for`}
                  options={props.caps.map((c) => ({
                    value: c.name,
                    label: (
                      <span title={c.docs ?? undefined}>
                        {c.name.split(".").at(-1)}
                      </span>
                    ),
                  }))}
                />
              )}
            </form.AppField>
            <For each={props.caps}>
              {(cap, j) => (
                <Show
                  when={
                    cap.params.length > 0 &&
                    values().unrestricted[name] !== true &&
                    (values().caps[name] ?? []).includes(cap.name)
                  }
                >
                  <Stack gap={1}>
                    <Text as="span" size="xs" weight="medium">
                      {cap.name.split(".").at(-1)}
                    </Text>
                    {capFields(name, cap, j())}
                  </Stack>
                </Show>
              )}
            </For>
            <form.AppField name={`unrestricted.${name}`}>
              {(field) => (
                <field.SwitchField
                  label="Unrestricted"
                  description="Signs for anything the code does; a managed capability still needs naming."
                />
              )}
            </form.AppField>
          </Stack>
        </PopoverContent>
      </Popover>
    );
  }

  function capFields(name: string, cap: OfferedCap, j: number) {
    return (
      <For each={cap.params}>
        {(param, k) => (
          <form.AppField name={`capArgs.${name}[${String(j)}][${String(k())}]`}>
            {(field) => (
              <field.TextField
                label={param.name}
                labelPlacement="start"
                spellCheck={false}
                placeholder={
                  linked(param.name) === ""
                    ? (param.type ?? "")
                    : linked(param.name)
                }
              />
            )}
          </form.AppField>
        )}
      </For>
    );
  }

  /** What the gas settings come to, on one line. */
  function gasSummary(): string {
    const v = values();
    const limit =
      v.gasLimit === "" ? "limit from the simulation" : `limit ${v.gasLimit}`;
    return `${v.sender} · ${limit} · ${v.gasPrice}`;
  }

  /** A function that changes state signs and sends; one that only reads is read. */
  const writes = (): boolean =>
    props.def.writes || props.def.acquires.length > 0;
  /** The primary action now: read, or simulate until a clean simulation, then send. */
  const primary = (): CallRequest["mode"] =>
    !writes() ? "read" : ready() ? "send" : "simulate";
  const ACTION_LABELS: Record<CallRequest["mode"], string> = {
    read: "Read",
    simulate: "Simulate",
    send: "Send",
  };

  /** A write is signed by its sender until the signers are changed. */
  function signBySender(): void {
    if (form.state.values.signers.length > 0) return;
    const names = [form.state.values.sender];
    form.setFieldValue("signers", names);
    scope(names);
  }

  onSettled(() => {
    if (writes()) signBySender();
  });

  function act(mode: CallRequest["mode"]): void {
    if (mode !== "read") signBySender();
    void run(mode);
  }

  return (
    <form.AppForm>
      <form
        class={shell.callForm}
        aria-label={`Call ${props.module}.${props.def.name}`}
        onSubmit={(event) => {
          event.preventDefault();
          act(primary());
        }}
      >
        <div class={shell.row}>
          <Text as="span" size="sm" weight="medium" lines={1}>
            {props.def.name}
          </Text>
          <Text
            as="span"
            size="xs"
            color="muted"
            lines={1}
            title={props.def.docs ?? undefined}
          >
            {props.def.docs ?? ""}
          </Text>
          <span class={layout.grow} />
          <IconButton
            label={
              props.watched ? "Stop watching its value" : "Watch its value"
            }
            size="sm"
            variant="ghost"
            isPressed={props.watched}
            onPress={() => props.onWatch(build("read").request)}
          >
            {props.watched ? <EyeOff /> : <Eye />}
          </IconButton>
          <IconButton
            label="Show in the code"
            size="sm"
            variant="ghost"
            onPress={props.onShowInCode}
          >
            <FileCode />
          </IconButton>
        </div>
        <form.FormError />
        <For each={props.def.params} keyed={(param) => param.name}>
          {(param, i) => argumentField(param(), i())}
        </For>
        <Show when={writes() || values().signers.length > 0}>
          <div class={shell.row}>
            <span class={shell.fieldLabel}>Signers</span>
            <AccountChips
              label="Signers"
              accounts={props.accounts}
              chosen={values().signers}
              onChange={(next) => {
                form.setFieldValue("signers", next);
                scope(next);
              }}
              chip={signerChip}
            />
          </div>
          <OptionGroup
            title="Gas"
            summary={gasSummary()}
            fields={["gasLimit", "gasPrice", "sender"]}
          >
            <Stack gap={1}>
              <form.AppField
                name="sender"
                listeners={{ onChange: ({ value }) => follow(value) }}
              >
                {(field) => (
                  <field.SelectField
                    label="Gas payer"
                    labelPlacement="start"
                    options={props.accounts.map((a) => ({
                      value: a.name,
                      label: a.name,
                    }))}
                  />
                )}
              </form.AppField>
              <form.AppField name="gasLimit">
                {(field) => (
                  <field.TextField
                    label="Limit"
                    labelPlacement="start"
                    inputMode="numeric"
                    spellCheck={false}
                    placeholder="From the simulation"
                  />
                )}
              </form.AppField>
              <form.AppField name="gasPrice">
                {(field) => (
                  <field.TextField
                    label="Price"
                    labelPlacement="start"
                    inputMode="decimal"
                    spellCheck={false}
                  />
                )}
              </form.AppField>
            </Stack>
          </OptionGroup>
        </Show>
        <div class={shell.row}>
          <SplitButton
            size="sm"
            variant={primary() === "send" ? "default" : "secondary"}
            icon={
              <>
                {primary() === "read" ? (
                  <BookOpen />
                ) : primary() === "send" ? (
                  <Send />
                ) : (
                  <FlaskConical />
                )}
              </>
            }
            isPending={busy() !== undefined}
            isDisabled={busy() !== undefined}
            type="submit"
            menuLabel="Other ways to run it"
            actions={(["read", "simulate", "send"] as const)
              .filter((mode) => mode !== primary())
              .map((mode) => ({
                id: mode,
                label:
                  mode === "send" && !ready()
                    ? "Send without simulating"
                    : ACTION_LABELS[mode],
                onAction: () => act(mode),
              }))}
          >
            {ACTION_LABELS[primary()]}
          </SplitButton>
          <Show when={primary() === "send"}>
            <Text as="span" size="xs" color="muted">
              Simulated cleanly
            </Text>
          </Show>
        </div>
        <Show when={answer()}>
          {(done) => (
            <CallResult
              mode={done().mode}
              answer={done().answer}
              recorded={done().recorded}
              onShowTransaction={props.onShowTransaction}
            />
          )}
        </Show>
      </form>
    </form.AppForm>
  );
}

/** Accounts as chips: a dev account or a wallet key added from a menu grouped by kind. */
function AccountChips(props: {
  label: string;
  accounts: readonly DevAccount[];
  chosen: readonly string[];
  onChange: (next: string[]) => void;
  /** Draws a chosen account's chip; a plain removable chip otherwise. */
  chip?: (name: string) => Child;
}) {
  const group = (wallet: boolean) =>
    props.accounts.filter(
      (a) => (a.secret === "") === wallet && !props.chosen.includes(a.name),
    );
  return (
    <div class={shell.chips} role="group" aria-label={props.label}>
      <For each={props.chosen} keyed={(name) => name}>
        {(name) =>
          props.chip === undefined ? (
            <Chip
              size="sm"
              variant="outline"
              onRemove={() =>
                props.onChange(props.chosen.filter((n) => n !== name()))
              }
              removeLabel={`Remove ${name()}`}
            >
              {name()}
            </Chip>
          ) : (
            props.chip(name())
          )
        }
      </For>
      <DropdownMenu>
        <DropdownMenuTrigger>
          <Button size="xs" variant="ghost">
            <Plus aria-hidden="true" />
            Add
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start" aria-label={`Add to ${props.label}`}>
          <Show when={group(true).length > 0}>
            <DropdownMenuLabel>Wallet keys</DropdownMenuLabel>
            <For each={group(true)}>
              {(a) => (
                <DropdownMenuItem
                  onAction={() => props.onChange([...props.chosen, a.name])}
                >
                  {a.name}
                </DropdownMenuItem>
              )}
            </For>
            <DropdownMenuSeparator />
          </Show>
          <DropdownMenuLabel>Development accounts</DropdownMenuLabel>
          <For each={group(false)}>
            {(a) => (
              <DropdownMenuItem
                onAction={() => props.onChange([...props.chosen, a.name])}
              >
                {a.name}
              </DropdownMenuItem>
            )}
          </For>
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}

const DONE: Record<CallRequest["mode"], string> = {
  read: "Read",
  simulate: "Simulated",
  send: "Sent",
};

/** What a call answered: its value or error as Pact shows it, gas, events and request key. */
export function CallResult(props: {
  mode: CallRequest["mode"];
  answer: CallAnswer;
  recorded: TransactionData;
  onShowTransaction: (id: string) => void;
}) {
  const shown = (): Shown | undefined =>
    "shown" in props.answer ? props.answer.shown : undefined;
  const failed = (): boolean =>
    "error" in props.answer || shown()?.error !== null;
  const heading = (): string => {
    const word = DONE[props.mode];
    if (failed()) return `${word}: failed`;
    const block = props.recorded.blockHeight;
    return block === null ? word : `${word}, in block ${String(block)}`;
  };
  return (
    <Stack gap={1.5}>
      <Inline gap={1}>
        <StatusIcon kind={failed() ? "failure" : "success"} label={heading()} />
        <Text as="span" size="sm" weight="medium">
          {heading()}
        </Text>
        <Show when={shown()}>
          {(s) => (
            <Text as="span" size="xs" color="muted" numeric>
              {`${s().gas.toLocaleString()} gas`}
            </Text>
          )}
        </Show>
        <IconButton
          label="Show in Transactions"
          size="sm"
          variant="ghost"
          onPress={() => props.onShowTransaction(props.recorded.id)}
        >
          <History />
        </IconButton>
      </Inline>
      <Show when={props.recorded.error}>
        {(error) => <InlineAlert tone="danger">{error()}</InlineAlert>}
      </Show>
      <ResultFacts transaction={props.recorded} />
    </Stack>
  );
}

/** A value written as JSON, an object or a list, as an inspector reads it. */
function jsonValue(text: string) {
  if (!/^\s*[[{]/.test(text)) return undefined;
  try {
    return inspectJsonText(text);
  } catch {
    return undefined;
  }
}

/** A transaction's value, events and request key as Pact shows them. */
export function ResultFacts(props: {
  transaction: TransactionData;
  /** The request key with its copy, left out where the run log already shows it. */
  requestKey?: boolean;
}) {
  const items = (): DescriptionItem[] => {
    const t = props.transaction;
    const out: DescriptionItem[] = [];
    if (t.requestKey !== null && props.requestKey !== false) {
      out.push({
        id: "key",
        term: "Request key",
        details: <Code>{t.requestKey}</Code>,
        action: (
          <CopyButton
            value={t.requestKey}
            label="Copy request key"
            size="icon-sm"
            variant="ghost"
          />
        ),
      });
    }
    return out;
  };
  return (
    <Stack gap={1.5}>
      <Show
        when={props.transaction.inspected}
        fallback={
          <Show when={props.transaction.value}>
            {(text) => (
              <Show when={jsonValue(text())} fallback={<Code>{text()}</Code>}>
                {(value) => <ValueInspector aria-label="Value" name="value" value={value()} />}
              </Show>
            )}
          </Show>
        }
      >
        {(value) => (
          <ValueInspector
            aria-label="Value"
            name="value"
            value={inspectedOf(value())}
          />
        )}
      </Show>
      <Show when={props.transaction.events.length > 0}>
        <TraceView
          aria-label="Events"
          openLevels={0}
          kinds={{ event: { tone: "info" } }}
          steps={props.transaction.events.map((e, at) => ({
            id: `event-${String(at)}`,
            kind: "event",
            text: e.name,
            children: (e.inspected ?? []).map((param, index) => ({
              id: `event-${String(at)}-${String(index)}`,
              kind: "param",
              text: String(index),
              value: inspectedOf(param),
            })),
          }))}
        />
      </Show>
      <Show when={items().length > 0}>
        <DescriptionList
          aria-label="Result"
          density="compact"
          items={items()}
        />
      </Show>
    </Stack>
  );
}

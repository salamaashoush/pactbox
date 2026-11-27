import {
  Button,
  Code,
  CopyButton,
  type DescriptionItem,
  DescriptionList,
  Grid,
  IconButton,
  Inline,
  InlineAlert,
  Stack,
  StatusIcon,
  Text,
  type SchemaValue,
  SchemaValueField,
  ValueInspector,
  schemaValueDefault,
  setServerErrors,
  useArcForm,
} from "@barqjs/arc";
import { layout, type } from "@barqjs/arc/style";
import { Eye } from "@barqjs/lucide/icons/eye";
import { EyeOff } from "@barqjs/lucide/icons/eye-off";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { Parentheses } from "@barqjs/lucide/icons/parentheses";
import { FlaskConical } from "@barqjs/lucide/icons/flask-conical";
import { History } from "@barqjs/lucide/icons/history";
import { Send } from "@barqjs/lucide/icons/send";
import { BookOpen } from "@barqjs/lucide/icons/book-open";
import { For, Show, createMemo, createSignal } from "@barqjs/core";
import type {
  CallAnswer,
  CallArg,
  CallRequest,
  CallSigner,
  DevAccount,
  Shown,
  SurfaceDef,
} from "../pact/protocol.ts";
import type { Transaction } from "../pact/transactions.ts";
import { inspectedOf } from "../pact/values.ts";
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
  call: (request: CallRequest) => Promise<{ answer: CallAnswer; recorded: Transaction }>;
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
type Entry = "string" | "integer" | "number" | "boolean" | "time" | "keyset" | "built" | "json";

function entryOf(param: Param): Entry {
  const schema = param.schema;
  if (schema["x-guard"] === true) return "keyset";
  if (schema.type === "object" || schema.type === "array") return "built";
  if (schema.type === "string") return schema.format === "date-time" ? "time" : "string";
  if (schema.type === "integer" || schema.type === "number" || schema.type === "boolean") {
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
  values.sender = given.sender ?? values.sender;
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
  const [sending, setSending] = createSignal(props.initial?.mode === "send");
  const [busy, setBusy] = createSignal<CallRequest["mode"] | undefined>();
  const [answer, setAnswer] = createSignal<
    { mode: CallRequest["mode"]; answer: CallAnswer; recorded: Transaction } | undefined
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
  const [refused, setRefused] = createSignal<ReadonlyMap<number, Record<string, string>>>(
    new Map(),
  );
  /** The sender the sole signer was last made to match. */
  let previousSender = form.state.values.sender;

  const accountKey = (name: string): string =>
    props.accounts.find((a) => a.name === name)?.public ?? "";
  const accountNames = createMemo(() => props.accounts.map((a) => a.name));
  const suggestions = createMemo(() => [
    ...props.accounts.map((a) => a.name),
    ...props.accounts.map((a) => a.account),
  ]);

  /** The request the form says, and each argument's field, to place an error on. */
  function build(mode: CallRequest["mode"]): { request: CallRequest; fields: string[] } {
    const v = form.state.values;
    const fields: string[] = [];
    const args: CallArg[] = props.def.params.map((param, i) => {
      fields.push(nth("args", i));
      if (v.pact[i] === true) return { pact: v.args[i] ?? "" };
      const entry = entryOf(param);
      if (entry === "keyset") {
        fields[i] = nth("keys", i);
        return {
          value: { keys: (v.keys[i] ?? []).map(accountKey), pred: v.preds[i] ?? "keys-all" },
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
      return { public: accountKey(name), caps: v.unrestricted[name] === true ? [] : caps };
    });
    request.sender = v.sender;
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
        .find((f) => f.startsWith(`signers.${cap[1] ?? ""}.caps.${cap[2] ?? ""}=`))
        ?.split("=")[1];
      if (row !== undefined) field = `${row}[${cap[3] ?? ""}]`;
    }
    setServerErrors(form, field === undefined ? { form: error } : { fields: { [field]: message } });
  }

  /** Signers with nothing chosen and no unrestricted signature allowed: the form says which. */
  function unscoped(): boolean {
    const v = form.state.values;
    const missing = v.signers.filter(
      (name) => v.unrestricted[name] !== true && (v.caps[name] ?? []).length === 0,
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
    return simulated() === JSON.stringify({ ...build("send").request, gasLimit: 0 });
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
        props.def.acquires.some((r) => r === c.name || `${props.module}.${r}` === c.name),
      )
      .map((c) => c.name);
    for (const name of names) {
      if (form.state.values.caps[name] !== undefined) continue;
      const preset = name !== sender ? acquired : alone ? ["coin.GAS", ...acquired] : ["coin.GAS"];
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

  /** Opens the send settings, signed at first by the sender alone. */
  function openSend(): void {
    if (!sending() && form.state.values.signers.length === 0) {
      const names = [form.state.values.sender];
      form.setFieldValue("signers", names);
      scope(names);
    }
    setSending(!sending());
  }

  function argumentField(param: Param, i: number) {
    const ty = typeOf(param);
    const entry = entryOf(param);
    const described = param.type === null && ty !== null ? `${ty}, inferred` : (ty ?? "any value");
    const asPact = (): boolean => values().pact[i] === true;
    const toggle = (
      <IconButton
        label={asPact() ? `Type ${param.name} as a value` : `Write ${param.name} as Pact`}
        size="sm"
        variant="ghost"
        isPressed={asPact()}
        onPress={() => form.setFieldValue(nth("pact", i), !asPact())}
      >
        <Parentheses />
      </IconButton>
    );
    const label = (
      <Inline gap={1}>
        <Code>{param.name}</Code>
        <Text as="span" size="xs" color="muted" mono>
          {described}
        </Text>
      </Inline>
    );
    return (
      <Inline gap={1} align="end" wrap={false}>
        <div class={layout.grow}>
          <Show
            when={!asPact()}
            fallback={
              <form.AppField name={nth("args", i)}>
                {(field) => (
                  <field.TextField
                    label={label}
                    description="A Pact expression, written into the call as it is"
                    classes={{ control: type.mono }}
                    spellCheck={false}
                    placeholder='(read-keyset "ks")'
                  />
                )}
              </form.AppField>
            }
          >
            {entry === "string" ? (
              <form.AppField name={nth("args", i)}>
                {(field) => <field.SuggestionField label={label} suggestions={suggestions()} />}
              </form.AppField>
            ) : entry === "integer" || entry === "number" ? (
              <form.AppField name={nth("args", i)}>
                {(field) => (
                  <field.TextField
                    label={label}
                    inputMode={entry === "integer" ? "numeric" : "decimal"}
                    classes={{ control: type.mono }}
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
                    classes={{ control: type.mono }}
                    spellCheck={false}
                    placeholder="2024-01-01T00:00:00Z"
                  />
                )}
              </form.AppField>
            ) : entry === "built" ? (
              <SchemaValueField
                label={label}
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
              <Stack gap={1}>
                <form.AppField name={nth("keys", i)}>
                  {(field) => (
                    <field.CheckboxGroupField
                      label={label}
                      description="A keyset of development account keys"
                      layout="grid"
                      minColumnWidth="7rem"
                      options={props.accounts.map((a) => ({ value: a.name, label: a.name }))}
                    />
                  )}
                </form.AppField>
                <form.AppField name={nth("preds", i)}>
                  {(field) => (
                    <field.SegmentedField label="Predicate" size="sm" items={PREDICATES} />
                  )}
                </form.AppField>
              </Stack>
            ) : (
              <form.AppField name={nth("args", i)}>
                {(field) => (
                  <field.TextareaField
                    label={label}
                    description="As JSON, the way a request's data holds it"
                    rows={2}
                    classes={{ control: type.mono }}
                    spellCheck={false}
                  />
                )}
              </form.AppField>
            )}
          </Show>
        </div>
        {toggle}
      </Inline>
    );
  }

  function capFields(name: string, cap: OfferedCap, j: number) {
    return (
      <For each={cap.params}>
        {(param, k) => (
          <form.AppField name={`capArgs.${name}[${String(j)}][${String(k())}]`}>
            {(field) => (
              <field.TextField
                label={
                  <Inline gap={1}>
                    <Code>{param.name}</Code>
                    <Text as="span" size="xs" color="muted" mono>
                      {param.type ?? "any value"}
                    </Text>
                  </Inline>
                }
                classes={{ control: type.mono }}
                spellCheck={false}
                placeholder={
                  linked(param.name) === "" ? undefined : `As ${param.name}: ${linked(param.name)}`
                }
              />
            )}
          </form.AppField>
        )}
      </For>
    );
  }

  return (
    <form.AppForm>
      <form
        class={shell.section}
        aria-label={`Call ${props.module}.${props.def.name}`}
        onSubmit={(event) => {
          event.preventDefault();
          void run("read");
        }}
      >
        <Inline gap={2} justify="between">
          <Stack gap={0.5}>
            <Text as="span" size="sm" weight="medium">
              <Code>{`${props.module}.${props.def.name}`}</Code>
            </Text>
            <Show when={props.def.docs}>
              {(docs) => (
                <Text size="xs" color="muted">
                  {docs()}
                </Text>
              )}
            </Show>
          </Stack>
          <Inline gap={1}>
            <IconButton
              label={props.watched ? "Watching: reread after every send" : "Watch its value"}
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
          </Inline>
        </Inline>
        <form.FormError />
        <Show when={props.def.params.length > 0}>
          <Stack gap={2}>
            <For each={props.def.params} keyed={(param) => param.name}>
              {(param, i) => argumentField(param(), i())}
            </For>
          </Stack>
        </Show>
        <Inline gap={1}>
          <Button
            type="submit"
            size="sm"
            variant="secondary"
            isPending={busy() === "read"}
            isDisabled={busy() !== undefined}
          >
            <BookOpen aria-hidden="true" />
            Read
          </Button>
          <Button
            size="sm"
            variant={sending() ? "secondary" : "default"}
            aria-expanded={sending()}
            onPress={openSend}
          >
            <Send aria-hidden="true" />
            Send…
          </Button>
        </Inline>
        <Show when={sending()}>
          <Stack gap={2}>
            <Text size="sm" weight="medium">
              Send settings
            </Text>
            <Grid minItemWidth="10rem" gap={2} align="start">
              <form.AppField name="sender" listeners={{ onChange: ({ value }) => follow(value) }}>
                {(field) => (
                  <field.SelectField
                    label="Sender, who pays for gas"
                    options={props.accounts.map((a) => ({ value: a.name, label: a.name }))}
                  />
                )}
              </form.AppField>
              <form.AppField name="gasLimit">
                {(field) => (
                  <field.TextField
                    label="Gas limit"
                    inputMode="numeric"
                    classes={{ control: type.mono }}
                    spellCheck={false}
                    placeholder="From the simulation"
                  />
                )}
              </form.AppField>
              <form.AppField name="gasPrice">
                {(field) => (
                  <field.TextField
                    label="Gas price"
                    inputMode="decimal"
                    classes={{ control: type.mono }}
                    spellCheck={false}
                  />
                )}
              </form.AppField>
            </Grid>
            <form.AppField name="signers" listeners={{ onChange: ({ value }) => scope(value) }}>
              {(field) => (
                <field.CheckboxGroupField
                  label="Signers"
                  description="Development accounts sign with their own keys"
                  layout="grid"
                  minColumnWidth="7rem"
                  options={accountNames().map((name) => ({ value: name, label: name }))}
                />
              )}
            </form.AppField>
            <For each={values().signers}>
              {(name) => (
                <Stack gap={1}>
                  <form.AppField name={`unrestricted.${name}`}>
                    {(field) => (
                      <field.SwitchField
                        label={`Unrestricted signature for ${name}`}
                        description="Signs for anything the code does, with no capability to limit it"
                      />
                    )}
                  </form.AppField>
                  <Show when={values().unrestricted[name] === true}>
                    <InlineAlert tone="warning" title={`${name} signs for anything`}>
                      Its signature satisfies every keyset holding its key, wherever the code checks
                      one: any account it guards can be debited. A managed capability, such as a
                      transfer, still needs to be named.
                    </InlineAlert>
                  </Show>
                  <form.AppField name={`caps.${name}`}>
                    {(field) => (
                      <field.CheckboxGroupField
                        isDisabled={values().unrestricted[name] === true}
                        label={`What ${name} signs for`}
                        description="The signature is valid only for these"
                        layout="grid"
                        minColumnWidth="14rem"
                        options={props.caps.map((c) => ({
                          value: c.name,
                          label: <Code>{c.name}</Code>,
                          description: c.docs ?? undefined,
                        }))}
                      />
                    )}
                  </form.AppField>
                  <For each={props.caps}>
                    {(cap, j) => (
                      <Show
                        when={
                          cap.params.length > 0 && (values().caps[name] ?? []).includes(cap.name)
                        }
                      >
                        <Stack gap={1}>
                          <Text size="xs" color="muted">
                            <Code>{cap.name}</Code>
                            {` for ${name}`}
                          </Text>
                          <Grid minItemWidth="10rem" gap={2} align="start">
                            {capFields(name, cap, j())}
                          </Grid>
                        </Stack>
                      </Show>
                    )}
                  </For>
                </Stack>
              )}
            </For>
            <Inline gap={1}>
              <Button
                size="sm"
                variant="secondary"
                isPending={busy() === "simulate"}
                isDisabled={busy() !== undefined}
                onPress={() => void run("simulate")}
              >
                <FlaskConical aria-hidden="true" />
                Simulate
              </Button>
              <Button
                size="sm"
                isPending={busy() === "send"}
                isDisabled={busy() !== undefined || !ready()}
                onPress={() => void run("send")}
              >
                <Send aria-hidden="true" />
                Send
              </Button>
              <Show when={!ready()}>
                <Text as="span" size="xs" color="muted">
                  Simulate first: Send sends what simulated cleanly
                </Text>
              </Show>
            </Inline>
          </Stack>
        </Show>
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

const DONE: Record<CallRequest["mode"], string> = {
  read: "Read",
  simulate: "Simulated",
  send: "Sent",
};

/** What a call answered: its value or error as Pact shows it, gas, events and request key. */
export function CallResult(props: {
  mode: CallRequest["mode"];
  answer: CallAnswer;
  recorded: Transaction;
  onShowTransaction: (id: string) => void;
}) {
  const shown = (): Shown | undefined => ("shown" in props.answer ? props.answer.shown : undefined);
  const failed = (): boolean => "error" in props.answer || shown()?.error !== null;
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
            <Text as="span" size="xs" color="muted">
              {`${String(s().gas)} gas`}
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

/** A transaction's value, events and request key as Pact shows them. */
export function ResultFacts(props: { transaction: Transaction }) {
  const items = (): DescriptionItem[] => {
    const t = props.transaction;
    const out: DescriptionItem[] = [];
    if (t.requestKey !== null) {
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
        fallback={<Show when={props.transaction.value}>{(text) => <Code>{text()}</Code>}</Show>}
      >
        {(value) => <ValueInspector aria-label="Value" name="value" value={inspectedOf(value())} />}
      </Show>
      <Show when={props.transaction.events.length > 0}>
        <Stack gap={0.5}>
          <Text as="span" size="xs" color="muted">
            Events
          </Text>
          <For each={props.transaction.events}>
            {(e) => (
              <ValueInspector
                aria-label={`Event ${e.name}`}
                name={e.name}
                openLevels={0}
                value={{ kind: "list", items: (e.inspected ?? []).map(inspectedOf) }}
              />
            )}
          </For>
        </Stack>
      </Show>
      <Show when={items().length > 0}>
        <DescriptionList aria-label="Result" density="compact" items={items()} />
      </Show>
    </Stack>
  );
}

import {
  type CallableParam,
  type CallableSignature,
  Code,
  CopyButton,
  type EntityOption,
  EntityPicker,
  IconButton,
  type InvokeArgument,
  type InvokeArguments,
  InvokeForm,
  type InvokeMode,
  type InvokeOutcome,
  type InvokeSource,
  OptionGroup,
  Stack,
  setServerErrors,
  useArcForm,
} from "@barqjs/arc";
import { type Child, For, Show, createMemo, createSignal, onSettled } from "@barqjs/core";
import { BookOpen } from "@barqjs/lucide/icons/book-open";
import { Eye } from "@barqjs/lucide/icons/eye";
import { EyeOff } from "@barqjs/lucide/icons/eye-off";
import { FileCode } from "@barqjs/lucide/icons/file-code";
import { FlaskConical } from "@barqjs/lucide/icons/flask-conical";
import { Send } from "@barqjs/lucide/icons/send";

import type {
  CallAnswer,
  CallArg,
  CallRequest,
  CallSigner,
  DevAccount,
  SurfaceDef,
} from "../pact/protocol.ts";
import type { TransactionData } from "../pact/transactions.ts";
import { TransactionEvents, transactionValue } from "./TransactionDetail.tsx";

/** A capability a signer can scope its signature to, with its parameters. */
export interface OfferedCap {
  name: string;
  params: SurfaceDef["params"];
  docs: string | null;
}

/** What a send needs besides the arguments: who pays, who signs for what. */
interface Settings {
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
  call: (request: CallRequest) => Promise<{ answer: CallAnswer; recorded: TransactionData }>;
  onWatch: (request: CallRequest) => void;
  onShowTransaction: (id: string) => void;
  onShowInCode: () => void;
}

const MODES: Record<CallRequest["mode"], InvokeMode> = {
  read: { id: "read", label: "Read", icon: <BookOpen /> },
  simulate: { id: "simulate", label: "Simulate", icon: <FlaskConical /> },
  send: { id: "send", label: "Send", icon: <Send />, tone: "primary", note: "Simulated cleanly" },
};

const DONE: Record<CallRequest["mode"], string> = {
  read: "Read",
  simulate: "Simulated",
  send: "Sent",
};

/** A function of a module as a call form reads it. */
export function signatureOf(module: string, def: SurfaceDef): CallableSignature {
  return {
    id: `${module}.${def.name}`,
    name: def.name,
    kind: def.writes || def.acquires.length > 0 ? "write" : "read",
    params: def.params.map(
      (param): CallableParam => ({
        name: param.name,
        schema: param.schema,
        ...(param.type === null
          ? param.inferred === null
            ? {}
            : { type: param.inferred, inferred: true }
          : { type: param.type }),
      }),
    ),
    ...(def.type === null ? {} : { returns: def.type }),
    ...(def.docs === null ? {} : { doc: def.docs }),
  };
}

function argumentOf(arg: CallArg): InvokeArgument {
  if (typeof arg === "string") return { value: arg };
  return "pact" in arg ? { raw: arg.pact } : { value: arg.value };
}

function callArg(arg: InvokeArgument | undefined): CallArg {
  if (arg === undefined) return "";
  return "raw" in arg ? { pact: arg.raw } : { value: arg.value };
}

/** The settings a send starts from: a recorded call's, or the account's. */
function startingSettings(props: CallFormProps): Settings {
  const given = props.initial;
  const nameOf = (key: string): string | undefined =>
    props.accounts.find((a) => a.public === key)?.name;
  const settings: Settings = {
    sender: props.account ?? props.accounts[0]?.name ?? "",
    signers: [],
    caps: {},
    unrestricted: {},
    capArgs: {},
    gasLimit: "",
    gasPrice: "0.00000001",
  };
  if (given === undefined) return settings;
  settings.sender =
    props.accounts.find((a) => a.account === given.sender)?.name ?? given.sender ?? settings.sender;
  if (given.gasLimit !== undefined) settings.gasLimit = String(given.gasLimit);
  if (given.gasPrice !== undefined) {
    settings.gasPrice = given.gasPrice.toLocaleString("en", {
      maximumFractionDigits: 20,
      useGrouping: false,
    });
  }
  for (const signer of given.signers ?? []) {
    const name = nameOf(signer.public);
    if (name === undefined) continue;
    settings.signers.push(name);
    settings.caps[name] = signer.caps.map((c) => c.name);
    settings.unrestricted[name] = signer.caps.length === 0;
    settings.capArgs[name] = props.caps.map(
      (offered) => signer.caps.find((c) => c.name === offered.name)?.args ?? [],
    );
  }
  return settings;
}

/**
 * A call of one function on `InvokeForm`: Read runs it through `/local`
 * unsigned in one press; a write simulates with its signers, their
 * capabilities and gas, then sends.
 */
export function CallForm(props: CallFormProps) {
  const form = useArcForm(() => ({ defaultValues: startingSettings(props) }));
  const settings = form.useStore((state) => state.values);
  const [args, setArgs] = createSignal<InvokeArguments>(
    Object.fromEntries(
      props.def.params.flatMap((param, i) => {
        const given = props.initial?.args[i];
        return given === undefined ? [] : [[param.name, argumentOf(given)]];
      }),
    ),
  );
  /** The request a clean simulation ran, which Send must match. */
  const [simulated, setSimulated] = createSignal<string | undefined>();
  /** The sender the sole signer was last made to match. */
  let previousSender = form.state.values.sender;

  const signature = createMemo(() => signatureOf(props.module, props.def));
  const writes = (): boolean => signature().kind !== "read";
  const accountKey = (name: string): string =>
    props.accounts.find((a) => a.name === name)?.public ?? "";

  function request(mode: CallRequest["mode"], given: InvokeArguments): CallRequest {
    const built: CallRequest = {
      chain: props.chain,
      module: props.module,
      function: props.def.name,
      args: props.def.params.map((param) => callArg(given[param.name])),
      mode,
    };
    if (mode === "read") return built;
    const v = form.state.values;
    const signers: CallSigner[] = v.signers.map((name) => {
      const chosen = v.caps[name] ?? [];
      const caps = props.caps.flatMap((offered, j) =>
        chosen.includes(offered.name)
          ? [
              {
                name: offered.name,
                args: offered.params.map((p, k) => {
                  const own = v.capArgs[name]?.[j]?.[k] ?? "";
                  return own === "" ? linked(p.name, given) : own;
                }),
              },
            ]
          : [],
      );
      return { public: accountKey(name), caps: v.unrestricted[name] === true ? [] : caps };
    });
    built.sender = props.accounts.find((a) => a.name === v.sender)?.account ?? v.sender;
    built.signers = signers;
    built.gasPrice = Number(v.gasPrice);
    if (v.gasLimit !== "") built.gasLimit = Number(v.gasLimit);
    return built;
  }

  /** The text of the function's argument a capability's parameter of the same name follows. */
  function linked(name: string, given: InvokeArguments): string {
    const arg = given[name];
    if (arg === undefined) return "";
    if ("raw" in arg) return arg.raw;
    return typeof arg.value === "string" ? arg.value : JSON.stringify(arg.value);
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

  /** Where an error the engine names (`args.2.keys.0: ...`) belongs: an argument's part, or a capability's. */
  function placed(error: string): Record<string, string> | undefined {
    const match = /^([\w.-]+): (.*)$/s.exec(error);
    const path = match?.[1] ?? "";
    const message = match?.[2] ?? error;
    const arg = /^args\.(\d+)(?:\.(.+))?$/.exec(path);
    const param = arg === null ? undefined : props.def.params[Number(arg[1])];
    if (param !== undefined) {
      return { [arg?.[2] === undefined ? param.name : `${param.name}.${arg[2]}`]: message };
    }
    const cap = /^signers\.(\d+)\.caps\.(\d+)\.args\.(\d+)$/.exec(path);
    if (cap !== null) {
      const name = form.state.values.signers[Number(cap[1])];
      const chosen = name === undefined ? [] : (form.state.values.caps[name] ?? []);
      const offered = props.caps.findIndex((c) => c.name === chosen[Number(cap[2])]);
      if (name !== undefined && offered !== -1) {
        setServerErrors(form, {
          fields: { [`capArgs.${name}[${String(offered)}][${cap[3] ?? ""}]`]: message },
        });
      }
    }
    return undefined;
  }

  async function invoke(mode: string, given: InvokeArguments): Promise<InvokeOutcome> {
    const kind = mode as CallRequest["mode"];
    if (kind !== "read") {
      signBySender();
      if (unscoped()) return { ok: false, error: "Choose what each signer signs for." };
    }
    const done = await props.call(request(kind, given));
    const answer = done.answer;
    if ("error" in answer) {
      const errors = placed(answer.error);
      return {
        ok: false,
        title: DONE[kind],
        error: answer.error,
        entry: done.recorded.id,
        ...(errors === undefined ? {} : { errors }),
      };
    }
    const shown = answer.shown;
    if (kind === "simulate" && shown.error === null) {
      form.setFieldValue("gasLimit", String(shown.gas));
      setSimulated(JSON.stringify({ ...request("send", given), gasLimit: 0 }));
    }
    if (kind === "send") setSimulated(undefined);
    const block = done.recorded.blockHeight;
    return {
      ok: shown.error === null,
      title: block === null ? DONE[kind] : `${DONE[kind]}, in block ${String(block)}`,
      cost: `${shown.gas.toLocaleString()} gas`,
      entry: done.recorded.id,
      ...(shown.error === null ? {} : { error: shown.error }),
      value: transactionValue(done.recorded),
      detail: <TransactionEvents transaction={done.recorded} />,
      facts:
        done.recorded.requestKey === null
          ? []
          : [
              {
                id: "key",
                term: "Request key",
                details: <Code>{done.recorded.requestKey}</Code>,
                action: (
                  <CopyButton
                    value={done.recorded.requestKey}
                    label="Copy request key"
                    size="icon-sm"
                    variant="ghost"
                  />
                ),
              },
            ],
    };
  }

  /** Send is the button's once the request as it stands simulated cleanly. */
  const ready = createMemo(() => {
    settings();
    return simulated() === JSON.stringify({ ...request("send", args()), gasLimit: 0 });
  });

  function modes(): InvokeMode[] {
    if (!writes()) return [MODES.read, MODES.simulate, MODES.send];
    if (ready()) return [MODES.send, MODES.simulate, MODES.read];
    return [MODES.simulate, { ...MODES.send, label: "Send without simulating" }, MODES.read];
  }

  /**
   * A new signer starts scoped to what it signs for: the sender to gas, the
   * others to the capabilities the function acquires.
   */
  function scope(names: readonly string[]): void {
    const sender = form.state.values.sender;
    const alone = names.every((n) => n === sender);
    const acquired = props.caps
      .filter((c) => props.def.acquires.some((r) => r === c.name || `${props.module}.${r}` === c.name))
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
    if (sole === undefined || sole === sender || sole !== previousSender) return;
    form.setFieldValue("signers", [sender]);
    form.setFieldValue(`caps.${sender}`, v.caps[sole] ?? []);
    previousSender = sender;
  }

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

  /** Values a parameter can take: an account's name or address, an account's keyset. */
  function sources(param: CallableParam): InvokeSource[] {
    if (param.schema["x-guard"] === true) {
      return props.accounts.map((a) => ({
        label: `${a.name}'s keyset`,
        value: { keys: [a.public], pred: "keys-all" },
      }));
    }
    if (param.schema.type !== "string" || param.schema.format !== undefined) return [];
    return props.accounts.flatMap((a) => [
      { label: a.name, value: a.name },
      ...(a.account === a.name ? [] : [{ label: a.account, value: a.account }]),
    ]);
  }

  function option(name: string): EntityOption {
    const found = props.accounts.find((a) => a.name === name);
    return {
      id: name,
      label: name,
      ...(found === undefined ? {} : { description: found.secret === "" ? "Wallet key" : found.account }),
    };
  }

  /** What a signer signs for, on one line. */
  function scopeText(name: string): string {
    if (settings().unrestricted[name] === true) return "anything";
    const caps = settings().caps[name] ?? [];
    if (caps.length === 0) return "nothing yet";
    return caps.map((c) => c.split(".").at(-1) ?? c).join(", ");
  }

  function signerSettings(name: string): Child {
    return (
      <OptionGroup
        title={name}
        summary={`Signs for ${scopeText(name)}`}
        fields={[`caps.${name}`, `unrestricted.${name}`]}
      >
        <Stack gap={1.5}>
          <form.AppField name={`caps.${name}`}>
            {(field) => (
              <field.CheckboxGroupField
                isDisabled={settings().unrestricted[name] === true}
                label="Signs for"
                labelPlacement="start"
                options={props.caps.map((c) => ({
                  value: c.name,
                  label: <span title={c.docs ?? undefined}>{c.name.split(".").at(-1)}</span>,
                }))}
              />
            )}
          </form.AppField>
          <For each={props.caps}>
            {(cap, j) => (
              <Show
                when={
                  cap.params.length > 0 &&
                  settings().unrestricted[name] !== true &&
                  (settings().caps[name] ?? []).includes(cap.name)
                }
              >
                <For each={cap.params}>
                  {(param, k) => (
                    <form.AppField name={`capArgs.${name}[${String(j())}][${String(k())}]`}>
                      {(field) => (
                        <field.TextField
                          label={`${cap.name.split(".").at(-1) ?? ""} ${param.name}`}
                          labelPlacement="start"
                          spellCheck={false}
                          placeholder={linked(param.name, args()) || (param.type ?? "")}
                        />
                      )}
                    </form.AppField>
                  )}
                </For>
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
      </OptionGroup>
    );
  }

  function extras(): Child {
    return (
      <Show when={writes() || settings().signers.length > 0}>
        <form.AppForm>
          <Stack gap={1.5}>
            <EntityPicker
              multiple
              label="Signers"
              avatars={false}
              value={settings().signers.map(option)}
              search={(query) =>
                Promise.resolve(
                  props.accounts
                    .filter((a) => a.name.toLowerCase().includes(query.toLowerCase()))
                    .map((a) => option(a.name)),
                )
              }
              onChange={(chosen) => {
                const names = chosen.map((one) => one.id);
                form.setFieldValue("signers", names);
                scope(names);
              }}
            />
            <For each={settings().signers} keyed={(name) => name}>
              {(name) => signerSettings(name())}
            </For>
            <OptionGroup
              title="Gas"
              summary={`${settings().sender} · ${
                settings().gasLimit === "" ? "limit from the simulation" : `limit ${settings().gasLimit}`
              } · ${settings().gasPrice}`}
              fields={["gasLimit", "gasPrice", "sender"]}
            >
              <Stack gap={1}>
                <form.AppField name="sender" listeners={{ onChange: ({ value }) => follow(value) }}>
                  {(field) => (
                    <field.SelectField
                      label="Gas payer"
                      labelPlacement="start"
                      options={props.accounts.map((a) => ({ value: a.name, label: a.name }))}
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
          </Stack>
        </form.AppForm>
      </Show>
    );
  }

  return (
    <InvokeForm
      signature={signature()}
      modes={modes()}
      invoke={invoke}
      sources={sources}
      raw={{ label: "a Pact expression" }}
      initial={args()}
      onArgumentsChange={setArgs}
      onShowEntry={props.onShowTransaction}
      extras={extras()}
      actions={
        <>
          <IconButton
            label={props.watched ? "Stop watching its value" : "Watch its value"}
            size="sm"
            variant="ghost"
            isPressed={props.watched}
            onPress={() => props.onWatch(request("read", args()))}
          >
            {props.watched ? <EyeOff /> : <Eye />}
          </IconButton>
          <IconButton label="Show in the code" size="sm" variant="ghost" onPress={props.onShowInCode}>
            <FileCode />
          </IconButton>
        </>
      }
    />
  );
}

import { For, Show, createMemo, createSignal } from "solid-js";
import type { AgentDef, ChatDriver, Effort } from "@saturn/protocol";
import { Icon } from "../ui/Icon.tsx";
import { Popover } from "../ui/Popover.tsx";

export const effortLabels: Record<Effort, string> = {
  low: "Low",
  medium: "Medium",
  high: "High",
  xhigh: "Extra High",
  max: "Max",
  ultra: "Ultra",
};

const standard: Effort[] = ["low", "medium", "high", "xhigh", "max"];
const gpt6: Effort[] = [...standard, "ultra"];
const claude46: Effort[] = ["low", "medium", "high", "max"];
const none: Effort[] = [];

export function effortOptions(driver: ChatDriver | null | undefined, model: string): Effort[] {
  const id = model.trim().toLowerCase().replace(/\[1m\]$/, "");
  if (driver === "claude") {
    if (/(?:opus|sonnet)[ -]4[.-]6/.test(id)) return claude46;
    if (!id || /^(opus|sonnet|fable|haiku)$|(?:fable[ -]5|opus[ -](?:5|4[.-][78])|sonnet[ -]5|haiku[ -]5[.-]5)/.test(id)) return standard;
  }
  if (driver === "pi") return standard;
  if (driver === "codex") {
    if (/^gpt-6(?:\.\d+)?-(?:astra|sol|terra)$/.test(id)) return gpt6;
    if (!id || /^gpt-6(?:\.\d+)?-luna$/.test(id)) return standard;
  }
  return none;
}

/** A short alias saved before the lists held full ids ("opus") becomes the listed id it stands for ("claude-opus-5-5"). */
export function listedModel(models: string[], model: string): string {
  if (!/^(opus|sonnet|fable|haiku)$/.test(model)) return model;
  return models.find((m) => m.startsWith(`claude-${model}-`)) ?? model;
}

function modelName(model: string): string {
  const claude = model.match(/^claude-([a-z]+)-([0-9]{1,2}(?:-[0-9]{1,2})*)(?:-[0-9]{8})?(\[1m\])?$/i);
  if (claude) return `${capitalize(claude[1])} ${claude[2].replaceAll("-", ".")}${claude[3] ? " (1M)" : ""}`;
  if (/^(opus|sonnet|fable|haiku)$/.test(model)) return capitalize(model);
  return model || "Default model";
}

function capitalize(name: string): string {
  return name.charAt(0).toUpperCase() + name.slice(1);
}

function ReasoningOptions(p: {
  model: string;
  options: Effort[];
  value: Effort | null;
  choose: (effort: Effort | null) => void;
}) {
  return (
    <div class="ns-reasoning" role="group" aria-label="Reasoning">
      <div class="ns-reasoning-head">
        <span>Reasoning</span>
        <span class="muted" title={p.model}>{p.model}</span>
      </div>
      <For each={[null, ...p.options]}>
        {(effort) => (
          <button
            role="menuitemradio"
            aria-checked={p.value === effort}
            classList={{ "ns-item": true, on: p.value === effort }}
            onClick={() => p.choose(effort)}
          >
            <span>{effort ? effortLabels[effort] : "Default"}</span>
            <Show when={p.value === effort}><Icon name="check" size={14} /></Show>
          </button>
        )}
      </For>
    </div>
  );
}

export function ModelPicker(p: {
  agents: AgentDef[];
  agent: string;
  model: string;
  effort: Effort | null;
  label?: string;
  title?: string;
  disabled?: boolean;
  reasoning?: boolean;
  reportedModel?: string;
  reportedEffort?: string;
  pickModel: (agent: string, model: string) => void;
  pickEffort: (effort: Effort | null) => void;
}) {
  const [provider, setProvider] = createSignal(p.agent);
  const [query, setQuery] = createSignal("");
  const shown = createMemo(() => p.agents.find((a) => a.name === provider()) ?? p.agents[0]);
  const models = createMemo(() => {
    const list = shown()?.models ?? [];
    const q = query().trim().toLowerCase();
    return (list.length ? list : [""]).filter((m) => `${m} ${modelName(m)}`.toLowerCase().includes(q));
  });
  const options = createMemo(() =>
    p.reasoning !== false && p.agent === shown()?.name ? effortOptions(shown()?.chat, p.reportedModel ?? p.model) : none,
  );
  const effort = () => p.reportedEffort ?? (p.effort ? effortLabels[p.effort] : "");
  let search: HTMLInputElement | undefined;

  return (
    <Popover
      label={p.label ?? "Agent and model"}
      title={p.title ?? "Agent, model and reasoning"}
      disabled={p.disabled}
      align="right"
      panel="ns-model-pop"
      onOpen={() => {
        setProvider(p.agent);
        setQuery("");
        search?.focus();
      }}
      face={
        <span class="ns-model-face">
          <b>{p.reportedModel || (p.model ? modelName(p.model) : p.agent)}</b>
          <Show when={effort()}>{(label) => <span>{label()}</span>}</Show>
        </span>
      }
    >
      {(close) => (
        <div class="ns-model-grid">
          <div class="ns-providers" role="group" aria-label="Agents">
            <For each={p.agents}>
              {(a) => (
                <button
                  classList={{ "ns-item": true, on: a.name === shown()?.name }}
                  role="menuitemradio"
                  aria-checked={a.name === shown()?.name}
                  title={a.installed === false ? `${a.name} was not found on the daemon's PATH` : a.name}
                  onClick={() => {
                    setProvider(a.name);
                    setQuery("");
                  }}
                >
                  <span>{a.name}</span>
                  <Show when={a.installed === false}><span class="ns-uninstalled" aria-hidden="true" /></Show>
                </button>
              )}
            </For>
          </div>
          <Show when={shown()} keyed>
            {(a) => (
              <div class="ns-models" role="group" aria-label={`${a.name} models`}>
                <label class="ns-model-search">
                  <Icon name="search" size={14} />
                  <input
                    ref={search}
                    value={query()}
                    onInput={(e) => setQuery(e.currentTarget.value)}
                    onKeyDown={(e) => {
                      if (e.key !== "Enter" || !models().length) return;
                      p.pickModel(a.name, models()[0]);
                    }}
                    aria-label="Search models"
                    placeholder="Search models"
                    spellcheck={false}
                  />
                </label>
                <div class="ns-model-list">
                  <For each={models()} fallback={<p class="muted small ns-no-models">No matching models</p>}>
                    {(model) => {
                      const selected = () => p.agent === a.name && p.model === model;
                      return (
                        <button
                          role="menuitemradio"
                          aria-checked={selected()}
                          aria-label={`${a.name} ${model || "default"}`}
                          classList={{ "ns-item": true, on: selected() }}
                          title={model}
                          onClick={() => p.pickModel(a.name, model)}
                        >
                          <span>{modelName(model)}</span>
                          <Show when={selected()}><Icon name="check" size={14} /></Show>
                        </button>
                      );
                    }}
                  </For>
                </div>
                <label class="ns-other">
                  <span class="muted small">Other model</span>
                  <input
                    value={p.agent === a.name && !a.models.includes(p.model) ? p.model : ""}
                    onChange={(e) => p.pickModel(a.name, e.currentTarget.value.trim())}
                    onKeyDown={(e) => {
                      if (e.key !== "Enter") return;
                      p.pickModel(a.name, e.currentTarget.value.trim());
                      close();
                    }}
                    placeholder="Model ID"
                    aria-label="Other model"
                    spellcheck={false}
                  />
                </label>
              </div>
            )}
          </Show>
          <Show when={options().length}>
            <ReasoningOptions model={p.reportedModel ?? modelName(p.model)} options={options()} value={p.effort} choose={p.pickEffort} />
          </Show>
        </div>
      )}
    </Popover>
  );
}

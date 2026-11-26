import { For, Show, createMemo } from "solid-js";
import type { JSXElement } from "solid-js";
import type { MachineStats, UsageWindow } from "@saturn/protocol";
import { machineIcon } from "../machines.ts";
import { refreshUsage, st } from "../state.ts";
import { gb, until } from "../format.ts";
import { Icon } from "../ui/Icon.tsx";

const SPANS: [string, number][] = [
  ["5h", 5 * 3600_000],
  ["week", 7 * 86400_000],
  ["month", 30 * 86400_000],
];

export function level(w: UsageWindow, now = Date.now()): { tone: "ok" | "warn" | "high"; note: string } {
  if (w.used >= 85) return { tone: "high", note: "Near the limit" };
  const span = SPANS.find(([prefix]) => w.label.startsWith(prefix))?.[1] ?? null;
  if (span && w.resetsAt) {
    const elapsed = 1 - Math.max(0, w.resetsAt - now) / span;
    if (elapsed > 0.05 && w.used / 100 > elapsed + 0.15) return { tone: "warn", note: "Ahead of pace for this window" };
  }
  return { tone: "ok", note: "" };
}

function Meter(p: { w: UsageWindow }) {
  const l = createMemo(() => level(p.w));
  return (
    <div class="usage-meter" title={`${p.w.label}: ${Math.round(p.w.used)}% used`}>
      <div class="meter-top">
        <span>{p.w.label}</span>
        <span>
          <b>{Math.round(p.w.used)}%</b>
          <Show when={p.w.resetsAt}>
            <span class="muted"> · resets in {until(p.w.resetsAt!)}</span>
          </Show>
        </span>
      </div>
      <div class="meter" role="meter" aria-label={`${p.w.label} used`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(p.w.used)}>
        <div class={`meter-fill tone-${l().tone}`} style={{ width: `${Math.min(100, p.w.used)}%` }} />
      </div>
      <Show when={l().note}>
        <span class={`meter-note tone-${l().tone}`}>{l().note}</span>
      </Show>
    </div>
  );
}

function Fact(p: { k: string; children: JSXElement }) {
  return (
    <div class="group-row fact-row">
      <span>{p.k}</span>
      <span class="fact-v">{p.children}</span>
    </div>
  );
}

function Title(p: { name: string; children: JSXElement }) {
  return (
    <div class="group-row group-title">
      <b>
        {machineIcon(p.name)} {p.name}
      </b>
      <span class="muted small">{p.children}</span>
    </div>
  );
}

function MachineCard(p: { m: MachineStats; name: string }) {
  return (
    <div class="group">
      <Title name={p.name}>{p.m.platform}</Title>
      <Fact k="CPU">{p.m.cpu.toFixed(0)}%</Fact>
      <Fact k="Memory">
        {gb(p.m.memUsed)} <span class="muted">of {gb(p.m.memTotal)}</span>
      </Fact>
      <Fact k="Load">{p.m.load.map((x) => x.toFixed(2)).join("  ")}</Fact>
      <Fact k="Agents">
        {p.m.agents} <span class="muted">· {p.m.sessions} sessions running</span>
      </Fact>
    </div>
  );
}

function Offline(p: { name: string; error: string | null }) {
  return (
    <div class="group">
      <Title name={p.name}>Offline</Title>
      <div class="group-row muted">{p.error ?? "Not connected."}</div>
    </div>
  );
}

export function UsageView() {
  return (
    <div class="page">
      <div class="page-head">
        <h1>Usage</h1>
        <button class="icon-btn" onClick={() => void refreshUsage(true)} title="Refresh" aria-label="Refresh">
          <Icon name="refresh" size={15} />
        </button>
      </div>

      <h2 class="label">Plan limits</h2>
      <div class="groups">
        <For each={st.usage?.plans ?? []} fallback={<div class="hint">{st.usage ? "No signed-in agent plans found." : "Loading…"}</div>}>
          {(p) => (
            <div class="group">
              <div class="group-row group-title">
                <b>{p.label}</b>
                <span class="muted small src" title={p.source}>
                  {p.source}
                </span>
              </div>
              <Show when={!p.error} fallback={<div class="group-row error-text">{p.error}</div>}>
                <For each={p.windows}>
                  {(w) => (
                    <div class="group-row">
                      <Meter w={w} />
                    </div>
                  )}
                </For>
              </Show>
            </div>
          )}
        </For>
      </div>

      <h2 class="label">{Object.keys(st.machines).length ? "Machines" : "This machine"}</h2>
      <div class="groups">
        <Show when={st.usage}>
          <MachineCard m={st.usage!.machine} name={st.hello?.machine ?? st.usage!.machine.name} />
        </Show>
        <For each={Object.values(st.machines)}>
          {(x) => (
            <Show when={x.conn === "open" && x.usage} fallback={<Offline name={x.name} error={x.error} />}>
              <MachineCard m={x.usage!.machine} name={x.name} />
            </Show>
          )}
        </For>
      </div>
    </div>
  );
}

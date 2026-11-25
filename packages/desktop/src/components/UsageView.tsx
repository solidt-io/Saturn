import { For, Show, createMemo } from "solid-js";
import type { UsageWindow } from "@saturn/protocol";
import { refreshUsage, st } from "../state.ts";
import { gb, until } from "../format.ts";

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
    <div class="meter-row" title={`${p.w.label}: ${Math.round(p.w.used)}% used`}>
      <div class="meter-top">
        <span>{p.w.label}</span>
        <span>
          <b>{Math.round(p.w.used)}%</b>
          <Show when={p.w.resetsAt}>
            <span class="muted"> · resets in {until(p.w.resetsAt!)}</span>
          </Show>
        </span>
      </div>
      <div
        class="meter"
        role="meter"
        aria-label={`${p.w.label} used`}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(p.w.used)}
      >
        <div class={`meter-fill tone-${l().tone}`} style={{ width: `${Math.min(100, p.w.used)}%` }} />
      </div>
      <Show when={l().note}>
        <span class={`meter-note tone-${l().tone}`}>
          {l().tone === "high" ? "▲" : "●"} {l().note}
        </span>
      </Show>
    </div>
  );
}

export function UsageView() {
  const m = () => st.usage?.machine;
  return (
    <div class="page">
      <div class="page-head">
        <h1>Usage</h1>
        <button class="btn" onClick={() => void refreshUsage(true)}>
          Refresh
        </button>
      </div>

      <h2 class="label">Plan limits</h2>
      <div class="cards">
        <For each={st.usage?.plans ?? []} fallback={<div class="hint">{st.usage ? "No signed-in agent plans found." : "Loading…"}</div>}>
          {(p) => (
            <div class="card">
              <div class="card-head">
                <b>{p.label}</b>
                <span class="muted small src" title={p.source}>
                  {p.source}
                </span>
              </div>
              <Show when={!p.error} fallback={<div class="error-text">{p.error}</div>}>
                <For each={p.windows}>{(w) => <Meter w={w} />}</For>
              </Show>
            </div>
          )}
        </For>
      </div>

      <h2 class="label">This machine</h2>
      <Show when={m()}>
        <div class="card machine">
          <div class="card-head">
            <b>{m()!.name}</b>
            <span class="muted small">{m()!.platform}</span>
          </div>
          <div class="stats">
            <div>
              <span class="muted">CPU</span> <b>{m()!.cpu.toFixed(0)}%</b>
            </div>
            <div>
              <span class="muted">RAM</span> <b>{gb(m()!.memUsed)}</b> <span class="muted">/ {gb(m()!.memTotal)}</span>
            </div>
            <div>
              <span class="muted">load</span> <b>{m()!.load.map((x) => x.toFixed(2)).join(" ")}</b>
            </div>
            <div>
              <span class="muted">agents</span> <b>{m()!.agents}</b> <span class="muted">· {m()!.sessions} sessions running</span>
            </div>
          </div>
        </div>
      </Show>
      <p class="hint">Other machines, per-session tokens and CI queues come when saturnd can talk to more than one daemon.</p>
    </div>
  );
}

export function UsageSummary() {
  // The header has room for one number per plan: its fullest window.
  const top = createMemo(() =>
    (st.usage?.plans ?? []).flatMap((p) => {
      const w = p.windows.reduce<UsageWindow | null>((a, b) => (a && a.used >= b.used ? a : b), null);
      return w ? [{ label: p.label, w }] : [];
    }),
  );
  return (
    <span class="usage-summary">
      <For each={top()}>
        {(t) => (
          <span title={`${t.label} ${t.w.label}: ${Math.round(t.w.used)}% used`}>
            {t.label} <b class={`tone-${level(t.w).tone}`}>{Math.round(t.w.used)}%</b>
          </span>
        )}
      </For>
      <Show when={st.usage?.machine}>
        <span>
          CPU <b>{st.usage!.machine.cpu.toFixed(0)}%</b>
        </span>
      </Show>
    </span>
  );
}

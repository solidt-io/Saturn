import { placement } from "../chatPlacement.ts";
import { For, Show, createMemo, createResource, createSignal, onCleanup } from "solid-js";
import type { Sample, WorkerTarget } from "@saturn/protocol";
import { callOn, st } from "../state.ts";
import { AreaChart } from "../ui/Chart.tsx";
import { Segmented } from "../ui/Segmented.tsx";
import { freeMiB, historyPoints, resourceBlock } from "../capacity.ts";

const hours = { "1h": 1, "24h": 24, "7d": 168 };
type Span = keyof typeof hours;
const percent = (v: number) => v.toFixed(1) + "%";
const gib = (v: number) => (v / 1024).toFixed(1) + " GiB";
const clock = (v: number) => new Date(v).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });

export function Resources(p: { worker?: WorkerTarget }) {
  const [span, setSpan] = createSignal<Span>("24h");
  const [now, setNow] = createSignal(Date.now());
  const timer = setInterval(() => setNow(Date.now()), 60_000);
  onCleanup(() => clearInterval(timer));
  const limits = (machine: string | null) => {
    if (p.worker) return p.worker;
    const policy = placement(machine);
    return policy.enabled ? policy : undefined;
  };
  const machines = () => p.worker ? [p.worker.machine] : [null, ...Object.keys(st.machines)];
  return (
    <section class="resource-history" aria-label="Resource history">
      <div class="resource-bar">
        <b>Resource history</b>
        <Segmented label="History period" value={span()} onChange={setSpan}
          options={[{id:"1h", label:"1 hour"}, {id:"24h", label:"24 hours"}, {id:"7d", label:"7 days"}]} />
      </div>
      <For each={machines()}>{machine =>
        <Environment machine={machine} span={span()} now={now()} target={limits(machine)} />
      }</For>
      <p class="hint">Averages per interval. Gaps indicate missing readings. Placement uses live readings and active chat limits.</p>
    </section>
  );
}

function Environment(p: { machine: string | null; span: Span; now: number; target?: Pick<WorkerTarget, "maxCpu" | "minFreeMiB"> }) {
  const remote = () => p.machine === null ? null : st.machines[p.machine];
  const name = () => p.machine ?? st.hello?.machine ?? "This machine";
  const online = () => (p.machine === null ? st.conn : remote()?.conn) === "open";
  const stats = () => (p.machine === null ? st.usage : remote()?.usage)?.machine;
  const duration = () => hours[p.span] * 3600_000;
  const interval = () => Math.max(60_000, duration() / 240);
  const from = () => p.now - duration();
  const [data] = createResource(() => online() && from(), async since => {
    try {
      return { since, samples: await callOn(p.machine, "usage.history", { since, points: 240 }) };
    } catch { return { since, samples: null }; }
  });
  const samples = () => data()?.since === from() ? data()?.samples ?? [] : [];
  const blocked = () => samples().filter(s => resourceBlock(s.cpu, freeMiB(s), p.target ?? {})).length;
  const charts = createMemo(() => {
    const s = samples();
    const make = (label: string, read: (s: Sample) => number, max: number, fmt: (n: number) => string, limit?: number | null) =>
      ({ label, points: historyPoints(s, from(), interval(), read), max, fmt, limit });
    return [
      make("CPU", x => x.cpu, 100, percent, p.target?.maxCpu),
      make("Available RAM (GiB)", freeMiB, Math.max(1, ...s.map(x => x.memTotal / 1024 ** 2)), gib, p.target?.minFreeMiB || null),
    ];
  });
  const ticks = (x: number) => p.span === "7d" ? new Date(x).toLocaleDateString("en-GB", {weekday:"short"}) : clock(x);
  return (
    <article class="resource-machine">
      <div class="resource-bar">
        <strong>{name()}</strong>
        <Show when={online()} fallback={<span class="muted">Offline</span>}>
          <Show when={stats()}>{m => <span class="muted">{m().agents} {m().agents === 1 ? "agent" : "agents"} · {m().sessions} {m().sessions === 1 ? "session" : "sessions"}
            <Show when={m().platform === "linux"}> · {gib((m().memTotal - m().memUsed) / 1024 ** 2)} free of {gib(m().memTotal / 1024 ** 2)}</Show></span>}</Show>
        </Show>
      </div>
      <Show when={online()}>
        <Show when={stats()?.platform === "linux"} fallback={<p class="hint">{stats() ? "CPU and available memory history require Linux telemetry." : "Waiting for machine readings…"}</p>}>
          <Show when={samples().length >= 2} fallback={
            <p class="hint">{data.loading ? "Loading history…" : data()?.samples === null ? "History unavailable. Retrying in one minute." : "Collecting readings every minute. Charts appear after two readings."}</p>
          }>
            <div class="resource-charts">
              <For each={charts()}>{c => {
                const values = () => c.points.flatMap(q => q.y == null ? [] : [q.y]);
                return <div>
                  <div class="resource-bar"><b>{c.label}</b><span class="muted">
                    {c.label === "CPU" ? "Peak " + c.fmt(Math.max(...values())) : "Low " + c.fmt(Math.min(...values()))}
                  </span></div>
                  <AreaChart label={c.label + " · " + name()} points={c.points} max={c.max} fmt={c.fmt} limit={c.limit}
                    tick={v => c.label === "CPU" ? Math.round(v) + "%" : (v / 1024).toFixed(1)}
                    from={from()} to={p.now} ticks={ticks} time={v => new Date(v).toLocaleDateString() + " " + clock(v)} />
                </div>;
              }}</For>
            </div>
            <Show when={p.target?.maxCpu || p.target?.minFreeMiB}>
              <p class="hint">{blocked()} of {samples().length} recorded intervals would fail the selected CPU or RAM limits, before counting active chats.</p>
            </Show>
          </Show>
        </Show>
      </Show>
    </article>
  );
}

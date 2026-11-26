import { For, Show, createEffect, createMemo, createResource, createSignal, onCleanup } from "solid-js";
import type { JSXElement } from "solid-js";
import type { MachineStats, Sample, Spend, UsageWindow } from "@saturn/protocol";
import { machineIcon } from "../machines.ts";
import { callOn, refreshUsage, st } from "../state.ts";
import { gb, until } from "../format.ts";
import { Icon } from "../ui/Icon.tsx";
import { AreaChart, Columns } from "../ui/Chart.tsx";
import type { Bar, Point } from "../ui/Chart.tsx";
import { Segmented } from "../ui/Segmented.tsx";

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
      <For each={p.m.gpus ?? []}>
        {(g) => (
          <Fact k={g.name}>
            {g.util.toFixed(0)}%{" "}
            <span class="muted">
              · {gb(g.memUsed)} of {gb(g.memTotal)}
            </span>
            <Show when={g.power !== null}>
              <span class="muted"> · {g.power!.toFixed(0)} W</span>
            </Show>
          </Fact>
        )}
      </For>
      <Show when={p.m.power != null}>
        <Fact k="Power">{p.m.power!.toFixed(0)} W</Fact>
      </Show>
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

const HOUR = 3600_000;
const DAY = 24 * HOUR;
const HERE = "\u0000here";

type Tab = "agents" | "compute";
type Days = "today" | "7" | "30";
type Span = "1h" | "24h" | "7d";

const [tab, setTab] = createSignal<Tab>("agents");
const [days, setDays] = createSignal<Days>("7");
const [span, setSpan] = createSignal<Span>("24h");
const [picked, setPicked] = createSignal<string>(HERE);

const SPAN_MS: Record<Span, number> = { "1h": HOUR, "24h": DAY, "7d": 7 * DAY };

export function compact(n: number): string {
  if (n < 10_000) return Math.round(n).toLocaleString("en-US");
  if (n < 1e6) return `${(n / 1e3).toFixed(n < 1e5 ? 1 : 0)}K`;
  if (n < 1e9) return `${(n / 1e6).toFixed(n < 1e8 ? 1 : 0)}M`;
  return `${(n / 1e9).toFixed(1)}B`;
}

const dollars = (n: number) => `$${n < 1 && n > 0 ? n.toFixed(3) : n.toFixed(2)}`;
const dayStart = (t: number) => new Date(t).setHours(0, 0, 0, 0);
const clock = (t: number) => new Date(t).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
const weekday = (t: number) => new Date(t).toLocaleDateString("en-GB", { weekday: "short" });
const date = (t: number) => new Date(t).toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" });

/** The machines that can answer right now, the primary as null. */
function liveMachines(): (string | null)[] {
  return [
    null,
    ...Object.values(st.machines)
      .filter((m) => m.conn === "open")
      .map((m) => m.name),
  ];
}

function useTicker(ms: number): () => number {
  const [t, setT] = createSignal(Date.now());
  const id = setInterval(() => setT(Date.now()), ms);
  onCleanup(() => clearInterval(id));
  return t;
}

function Tile(p: { label: string; value: string; sub?: string }) {
  return (
    <div class="tile">
      <span class="tile-label">{p.label}</span>
      <span class="tile-value">{p.value}</span>
      <Show when={p.sub}>
        <span class="tile-sub">{p.sub}</span>
      </Show>
    </div>
  );
}

export function Plans() {
  return (
    <>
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
    </>
  );
}

interface ModelRow {
  key: string;
  agent: string;
  model: string;
  turns: number;
  fresh: number;
  cache: number;
  cost: number | null;
}

function Agents() {
  const tick = useTicker(60_000);
  const since = createMemo(() => {
    tick();
    const today = dayStart(Date.now());
    return days() === "today" ? today : today - (Number(days()) - 1) * DAY;
  });
  const [spend] = createResource(
    () => ({ since: since(), on: liveMachines(), t: tick() }),
    async ({ since, on }) => (await Promise.all(on.map((m) => callOn(m, "usage.spend", { since }).catch((): Spend[] => [])))).flat(),
  );
  const rows = () => spend.latest ?? [];
  const fresh = (s: Spend) => s.input + s.output + s.cacheWrite;
  const totals = createMemo(() => {
    let tokens = 0;
    let cache = 0;
    let turns = 0;
    let cost = 0;
    let unpriced = 0;
    for (const s of rows()) {
      tokens += fresh(s);
      cache += s.cacheRead;
      turns += s.turns;
      if (s.cost === null) unpriced += s.turns;
      else cost += s.cost;
    }
    return { tokens, cache, turns, cost, unpriced };
  });
  const bars = createMemo((): Bar[] => {
    const hourly = days() === "today";
    const n = hourly ? new Date().getHours() + 1 : Number(days());
    const start = since();
    const sums = new Array<number>(n).fill(0);
    for (const s of rows()) {
      const i = hourly ? Math.floor((s.hour - start) / HOUR) : Math.round((dayStart(s.hour) - start) / DAY);
      if (i >= 0 && i < n) sums[i] += fresh(s);
    }
    return sums.map((y, i) => {
      const t = hourly ? start + i * HOUR : start + i * DAY;
      return {
        y,
        label: hourly ? String(new Date(t).getHours()) : days() === "7" ? weekday(t) : String(new Date(t).getDate()),
        sub: hourly ? `${clock(t)}–${clock(t + HOUR)}` : date(t),
      };
    });
  });
  const models = createMemo((): ModelRow[] => {
    const by = new Map<string, ModelRow>();
    for (const s of rows()) {
      const key = `${s.agent}\u0000${s.model}`;
      const r = by.get(key) ?? { key, agent: s.agent, model: s.model, turns: 0, fresh: 0, cache: 0, cost: null };
      r.turns += s.turns;
      r.fresh += fresh(s);
      r.cache += s.cacheRead;
      if (s.cost !== null) r.cost = (r.cost ?? 0) + s.cost;
      by.set(key, r);
    }
    return [...by.values()].sort((a, b) => (b.cost ?? 0) - (a.cost ?? 0) || b.fresh - a.fresh);
  });
  const t = totals;
  return (
    <>
      <Plans />
      <h2 class="label">Spend</h2>
      <div class="filters">
        <Segmented
          label="Period"
          value={days()}
          onChange={setDays}
          options={[
            { id: "today", label: "Today" },
            { id: "7", label: "7 days" },
            { id: "30", label: "30 days" },
          ]}
        />
      </div>
      <div classList={{ "spend-body": true, stale: spend.loading }}>
        <div class="tiles">
          <Tile
            label="Cost"
            value={t().turns - t().unpriced > 0 ? dollars(t().cost) : "—"}
            sub={t().unpriced ? `${t().unpriced} ${t().unpriced === 1 ? "turn" : "turns"} without a price` : undefined}
          />
          <Tile label="Tokens" value={compact(t().tokens)} sub={t().cache ? `+ ${compact(t().cache)} read from cache` : undefined} />
          <Tile label="Turns" value={compact(t().turns)} />
        </div>
        <div class="group chart-card">
          <div class="group-row group-title">
            <b>Tokens per {days() === "today" ? "hour" : "day"}</b>
            <span class="muted small">input, output and cache writes</span>
          </div>
          <div class="group-row">
            <Columns bars={bars()} fmt={compact} label={`Tokens per ${days() === "today" ? "hour" : "day"}`} />
          </div>
        </div>
        <Show
          when={models().length}
          fallback={<div class="hint">No agent turns {days() === "today" ? "today" : "in this period"}. Chats started from Saturn count here.</div>}
        >
          <div class="group">
            <table class="spend-table">
              <thead>
                <tr>
                  <th>Agent</th>
                  <th>Model</th>
                  <th class="num">Turns</th>
                  <th class="num">Tokens</th>
                  <th class="num">Cache read</th>
                  <th class="num">Cost</th>
                </tr>
              </thead>
              <tbody>
                <For each={models()}>
                  {(r) => (
                    <tr>
                      <td>{r.agent}</td>
                      <td class="muted">{r.model}</td>
                      <td class="num">{compact(r.turns)}</td>
                      <td class="num">{compact(r.fresh)}</td>
                      <td class="num">{compact(r.cache)}</td>
                      <td class="num">{r.cost === null ? "—" : dollars(r.cost)}</td>
                    </tr>
                  )}
                </For>
              </tbody>
            </table>
          </div>
        </Show>
      </div>
    </>
  );
}

interface Series {
  title: string;
  points: Point[];
  max?: number;
  fmt: (y: number) => string;
  tick?: (y: number) => string;
}

function Compute() {
  const tick = useTicker(60_000);
  const machine = () => (picked() !== HERE && st.machines[picked()]?.conn === "open" ? picked() : null);
  const name = () => machine() ?? st.hello?.machine ?? "This machine";
  const stats = () => (machine() ? st.machines[machine()!]?.usage?.machine : st.usage?.machine);
  const range = createMemo(() => {
    tick();
    const to = Date.now();
    return { from: to - SPAN_MS[span()], to };
  });
  const [history] = createResource(
    () => ({ m: machine(), since: range().from }),
    ({ m, since }) => callOn(m, "usage.history", { since, points: 240 }).catch((): Sample[] => []),
  );
  createEffect(() => {
    if (picked() !== HERE && !st.machines[picked()]) setPicked(HERE);
  });
  const samples = () => history.latest ?? [];
  const has = (f: (s: Sample) => number | null) => samples().filter((s) => f(s) !== null).length > 1;
  const series = createMemo((): Series[] => {
    const s = samples();
    const pts = (f: (x: Sample) => number | null) => s.map((x) => ({ x: x.at, y: f(x) }));
    const memMax = Math.max(0, ...s.map((x) => x.memTotal));
    const out: Series[] = [
      { title: "CPU", points: pts((x) => x.cpu), max: 100, fmt: (y) => `${y.toFixed(0)}%` },
      { title: "Memory", points: pts((x) => x.memUsed), max: memMax || undefined, fmt: (y) => gb(y), tick: (y) => `${Math.round(y / 1024 ** 3)} GB` },
    ];
    if (has((x) => x.gpu)) out.push({ title: "GPU", points: pts((x) => x.gpu), max: 100, fmt: (y) => `${y.toFixed(0)}%` });
    if (has((x) => x.power)) out.push({ title: "Power", points: pts((x) => x.power), fmt: (y) => `${y.toFixed(0)} W` });
    else if (has((x) => x.gpuPower)) out.push({ title: "GPU power", points: pts((x) => x.gpuPower), fmt: (y) => `${y.toFixed(0)} W` });
    return out;
  });
  const machines = () => [
    { id: HERE, label: `${machineIcon(st.hello?.machine)} ${st.hello?.machine ?? "This machine"}` },
    ...Object.values(st.machines).map((m) => ({ id: m.name, label: `${machineIcon(m.name)} ${m.name}` })),
  ];
  const ticks = (x: number) => (span() === "7d" ? weekday(x) : clock(x));
  return (
    <>
      <div class="filters">
        <Segmented
          label="Period"
          value={span()}
          onChange={setSpan}
          options={[
            { id: "1h", label: "1 hour" },
            { id: "24h", label: "24 hours" },
            { id: "7d", label: "7 days" },
          ]}
        />
        <Show when={Object.keys(st.machines).length}>
          <Segmented label="Machine" value={picked()} options={machines()} onChange={setPicked} />
        </Show>
      </div>
      <div class="groups">
        <Show
          when={picked() === HERE || st.machines[picked()]?.conn === "open"}
          fallback={<Offline name={picked()} error={st.machines[picked()]?.error ?? null} />}
        >
          <Show when={stats()}>{(m) => <MachineCard m={m()} name={name()} />}</Show>
        </Show>
      </div>
      <Show
        when={samples().length > 1}
        fallback={<div class="hint">{history.loading ? "Loading…" : "Saturn keeps a reading every minute; graphs show once there are two."}</div>}
      >
        <div classList={{ "chart-cards": true, stale: history.loading }}>
          <For each={series()}>
            {(c) => {
              const ys = () => c.points.map((q) => q.y).filter((y): y is number => y !== null);
              return (
                <div class="group chart-card">
                  <div class="group-row group-title">
                    <b>{c.title}</b>
                    <span class="muted small">
                      <Show when={ys().length}>
                        now {c.fmt(ys()[ys().length - 1])} · peak {c.fmt(Math.max(...ys()))}
                      </Show>
                    </span>
                  </div>
                  <div class="group-row">
                    <AreaChart
                      points={c.points}
                      max={c.max}
                      fmt={c.fmt}
                      tick={c.tick}
                      from={range().from}
                      to={range().to}
                      ticks={ticks}
                      time={(x) => (span() === "7d" ? `${date(x)} ${clock(x)}` : clock(x))}
                      label={`${c.title} on ${name()}, ${span() === "1h" ? "last hour" : span() === "24h" ? "last 24 hours" : "last 7 days"}`}
                    />
                  </div>
                </div>
              );
            }}
          </For>
        </div>
      </Show>
    </>
  );
}

export function UsageView() {
  return (
    <div class="page">
      <div class="page-head">
        <h1>Usage</h1>
        <Segmented
          label="Usage"
          value={tab()}
          onChange={setTab}
          options={[
            { id: "agents", label: "Agents" },
            { id: "compute", label: "Compute" },
          ]}
        />
        <button class="icon-btn" onClick={() => void refreshUsage(true)} title="Refresh" aria-label="Refresh">
          <Icon name="refresh" size={15} />
        </button>
      </div>
      <Show when={tab() === "agents"} fallback={<Compute />}>
        <Agents />
      </Show>
    </div>
  );
}

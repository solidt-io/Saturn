import { For, Show, createEffect, createMemo, createResource, createSignal, onCleanup } from "solid-js";
import type { JSXElement } from "solid-js";
import type { MachineStats, PlanUsage, Sample, Spend, UsageWindow } from "@saturn/protocol";
import { machineIcon } from "../machines.ts";
import { callOn, setSt, refreshUsage, machineOf, st } from "../state.ts";
import { cacheSavings, periodStart, type UsagePeriod, modelKey, priced, processed, referenceRates, rateLabels, tokenKinds, totals as sumUsage, type Rates } from "@saturn/protocol/usage";
import { gb, until } from "../format.ts";
import { Icon, PageTitle } from "../ui/Icon.tsx";
import { AreaChart } from "../ui/Chart.tsx";
import type { Point } from "../ui/Chart.tsx";
import { Segmented } from "../ui/Segmented.tsx";
import { evenPaceUsedPercent, forecastLimits, readLimitSamples, recordLimitSample, windowPeriodMs, type LimitPoint } from "../t3/limitForecast.ts";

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
  const pace = createMemo(() => evenPaceUsedPercent(p.w.label, p.w.resetsAt));
  return (
    <div class="usage-meter" title={`${p.w.label}: ${Math.round(p.w.used)}% used`}>
      <div class="meter-top">
        <span>{p.w.label}</span>
        <span>
          <b>{Math.round(Math.max(0, 100 - p.w.used))}% left</b> · {Math.round(p.w.used)}% used
          <Show when={p.w.resetsAt}>
            <span class="muted" title={new Date(p.w.resetsAt!).toLocaleString()}>
              {" "}
              · resets in {until(p.w.resetsAt!)}
            </span>
          </Show>
        </span>
      </div>
      <div class="meter" role="meter" aria-label={`${p.w.label} used`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(p.w.used)}>
        <div class={`meter-fill tone-${l().tone}`} style={{ width: `${Math.min(100, p.w.used)}%` }} />
        <Show when={pace() !== null}>
          <span
            class="meter-pace"
            style={{ left: `${pace()!}%` }}
            title={`Even pace: ${Math.round(pace()!)}% used by now`}
          />
        </Show>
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
      <Fact k="Load average · 1 / 5 / 15 min">{p.m.load.map((x) => x.toFixed(2)).join(" / ")}</Fact>
      <Fact k="Open sessions">
        {p.m.sessions} <span class="muted">· {p.m.agents} agents</span>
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

type Tab = "agents" | "limits" | "compute";
type Days = UsagePeriod | "custom";
type Span = "1h" | "24h" | "7d";
type LimitsMode = "simple" | "detailed";

const [tab, setTab] = createSignal<Tab>("agents");
const [days, setDays] = createSignal<Days>("30");
const [customFrom, setCustomFrom] = createSignal(new Date(Date.now() - 14 * DAY).toISOString().slice(0, 10));
const [customTo, setCustomTo] = createSignal(new Date().toISOString().slice(0, 10));
const [span, setSpan] = createSignal<Span>("24h");
const [picked, setPicked] = createSignal<string>(HERE);
const [limitsMode, setLimitsMode] = createSignal<LimitsMode>(
  (localStorage.getItem("saturn.limits.mode") === "detailed" ? "detailed" : "simple") as LimitsMode,
);
const saveLimitsMode = (m: LimitsMode) => {
  setLimitsMode(m);
  try {
    localStorage.setItem("saturn.limits.mode", m);
  } catch {}
};

const PROVIDER_COLORS = ["#3b82f6", "#a855f7", "#f59e0b", "#10b981", "#ec4899", "#06b6d4", "#ef4444"];
function providerColor(name: string): string {
  const known: Record<string, string> = {
    claude: "#d97757",
    codex: "#10a37f",
    antigravity: "#4285f4",
    gemini: "#4285f4",
    pi: "#a855f7",
    vibe: "#f59e0b",
    mistral: "#f59e0b",
    opencode: "#06b6d4",
  };
  const low = name.toLowerCase();
  for (const [k, v] of Object.entries(known)) if (low.includes(k)) return v;
  let hash = 0;
  for (let i = 0; i < name.length; i++) hash = (hash * 31 + name.charCodeAt(i)) >>> 0;
  return PROVIDER_COLORS[hash % PROVIDER_COLORS.length];
}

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

export function Plans(props: { reports?: PlanUsage[]; machine?: string; provider?: string }) {
  const usage = () => (props.machine ? st.machines[props.machine]?.usage : st.usage);
  const plans = () => props.reports ?? usage()?.plans.filter((p) => !props.provider || p.provider === props.provider) ?? [];
  return (
    <>
      <h2 class="label">Plan limits</h2>
      <div class="groups">
        <For each={plans()} fallback={<div class="hint">{usage() ? "No plan limits reported." : "Loading…"}</div>}>
          {(p) => (
            <div class="group">
              <div class="group-row group-title">
                <b>{p.label}</b>
                <span class="muted small src" title={p.source}>
                  {p.source} · {clock(p.fetchedAt)}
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

const [scope, setScope] = createSignal("");
const [provider, setProvider] = createSignal("");
const [revision, refreshRows] = createSignal(0);
const pricesKey = "saturn.usage.prices";
function readPrices(): Record<string, Rates> {
  try {
    const saved = JSON.parse(localStorage.getItem(pricesKey) ?? "{}");
    return Object.fromEntries(
      Object.entries(saved).filter(([, v]) => tokenKinds.every((k) => Number.isFinite((v as Rates)?.[k]) && (v as Rates)[k] >= 0)),
    ) as Record<string, Rates>;
  } catch {
    return {};
  }
}

function resetScope() {
  setScope("");
  setProvider("");
}

function ScopeFilters(props: { providers: string[] }) {
  return (
    <>
      <Show when={Object.keys(st.machines).length}>
        <label>Environment
          <select aria-label="Usage environment" value={scope()} onChange={(e) => { setScope(e.currentTarget.value); setProvider(""); }}>
            <option value="">All environments</option>
            <option value="local">{st.hello?.machine ?? "This machine"}</option>
            <For each={Object.keys(st.machines)}>{(m) => <option value={"remote:" + m}>{m}</option>}</For>
          </select>
        </label>
      </Show>
      <label>Provider
        <select aria-label="Usage provider" value={provider()} onChange={(e) => setProvider(e.currentTarget.value)}>
          <option value="">All providers</option>
          <For each={props.providers}>{(p) => <option value={p}>{p}</option>}</For>
        </select>
      </label>
    </>
  );
}

function Agents() {
  const [metric, setMetric] = createSignal<"tokens" | "cost">("cost");
  const [shareMode, setShareMode] = createSignal(false);
  const [pinnedAgent, setPinnedAgent] = createSignal<string | null>(null);
  const [hoveredAgent, setHoveredAgent] = createSignal<string | null>(null);
  const [hoveredBucket, setHoveredBucket] = createSignal<number | null>(null);
  const [showTinyModels, setShowTinyModels] = createSignal(false);
  const [model, setModel] = createSignal("");
  let chart!: HTMLDivElement;
  const shortcut = (e: KeyboardEvent) => {
    if (e.defaultPrevented || e.isComposing || e.altKey || st.palette || st.composer || st.keysHelp ||
        (e.target instanceof Element && e.target.closest("input,textarea,select,[contenteditable=true],[role=dialog]"))) return;
    if ((e.ctrlKey || e.metaKey) && e.shiftKey) {
      const period = (["24h", "7", "30", "90"] as const)[Number(e.code.replace("Digit", "")) - 1];
      if (!period) return;
      setDays(period);
    } else {
      if (e.ctrlKey || e.metaKey || e.shiftKey) return;
      const key = e.key.toLowerCase();
      if (key === "l") {
        setTab("limits");
        e.preventDefault();
        return;
      }
      if (key !== "c" && key !== "t") return;
      setMetric(key === "c" ? "cost" : "tokens");
    }
    chart?.scrollIntoView({block:"nearest"});
    e.preventDefault();
  };
  window.addEventListener("keydown", shortcut);
  onCleanup(() => window.removeEventListener("keydown", shortcut));
  const [prices, setPrices] = createSignal(readPrices());
  function savePrice(key: string, rates?: Rates) {
    const next = { ...prices() };
    if (rates) next[key] = rates;
    else delete next[key];
    localStorage.setItem(pricesKey, JSON.stringify(next));
    setPrices(next);
  }
  const machines = () => (scope() ? [scope() === "local" ? null : scope().slice("remote:".length)] : liveMachines());
  const usageFor = (m: string | null) => (m ? st.machines[m]?.usage : st.usage);
  const tick = useTicker(60_000);
  const rangeBounds = createMemo(() => {
    const now = tick();
    if (days() === "custom") {
      const fromMs = Date.parse(customFrom() + "T00:00:00") || now - 14 * DAY;
      const toMs = (Date.parse(customTo() + "T23:59:59") || now) + 1000;
      return { from: Math.min(fromMs, toMs), to: Math.max(fromMs, toMs) };
    }
    return { from: periodStart(days() as UsagePeriod, now), to: now };
  });
  const since = () => rangeBounds().from;
  const untilBound = () => rangeBounds().to;
  const [spend] = createResource(
    () => ({ since: since(), on: machines(), t: tick(), revision: revision() }),
    async ({ since, on }) =>
      Promise.all(
        on.map(async (m) => {
          try {
            return { m, data: await callOn(m, "usage.spend", { since, bySession: true }) };
          } catch {
            return { m, data: null };
          }
        }),
      ),
  );
  const [session, setSession] = createSignal("");
  const all = createMemo(
    () =>
      spend()?.flatMap(({ m, data }) => (data ?? []).map((row) => ({ ...row, machine: m, key: row.sessionId ? JSON.stringify([m, row.sessionId]) : "" }))) ??
      [],
  );
  const sessions = createMemo(() => {
    const names = new Map<string, string>();
    for (const row of all()) {
      if (!row.sessionId || names.has(row.key) || (provider() && provider() !== row.agent)) continue;
      const title = machineOf(row.sessionId) === row.machine && st.sessions[row.sessionId]?.title;
      names.set(row.key, (row.machine ?? st.hello?.machine ?? "Local") + " · " + (title || row.sessionId));
    }
    return names;
  });
  createEffect(() => {
    if (!spend.loading && session() && !sessions().has(session())) setSession("");
  });

  const providers = () =>
    [
      ...new Set([
        ...all().map((s) => s.agent),
        ...machines().flatMap((m) => usageFor(m)?.plans.map((p) => p.provider) ?? []),
        ...(provider() ? [provider()] : []),
      ]),
    ].sort();
  const scoped = createMemo(() => all().filter((s) => (!provider() || s.agent === provider()) && (!session() || session() === s.key)));
  const choices = createMemo(() => new Map(scoped().map((s) => [modelKey(s), s.agent + " · " + s.model])));
  createEffect(() => {
    if (!spend.loading && model() && !choices().has(model())) setModel("");
  });
  const rows = createMemo(() =>
    scoped()
      .filter((s) => (!model() || modelKey(s) === model()) && s.hour <= untilBound())
      .map((s) => priced(s, prices()[modelKey(s)])),
  );
  const totals = createMemo(() => sumUsage(rows()));
  const savings = createMemo(() => cacheSavings(rows(), prices()));
  const hourly = () => days() === "today" || days() === "24h";
  const fresh = (s: Spend) => processed(s) - s.cacheRead;
  const activeAgent = () => hoveredAgent() ?? pinnedAgent();
  const stacked = createMemo(() => {
    const byHour = hourly();
    const start = since();
    const end = untilBound();
    const n = byHour
      ? Math.max(1, Math.floor((end - start) / HOUR) + 1)
      : days() === "custom"
        ? Math.max(1, Math.min(180, Math.round((dayStart(end) - dayStart(start)) / DAY) + 1))
        : Number(days());
    const totalsByAgent = new Map<string, number>();
    const buckets: { label: string; sub: string; total: number; byAgent: Record<string, number> }[] = Array.from({ length: n }, (_, i) => {
      const day = new Date(start);
      const t = byHour ? start + i * HOUR : day.setDate(day.getDate() + i);
      return {
        label: byHour ? String(new Date(t).getHours()) : n <= 7 ? weekday(t) : String(new Date(t).getDate()),
        sub: byHour ? `${clock(t)}–${clock(t + HOUR)}` : date(t),
        total: 0,
        byAgent: {},
      };
    });
    for (const s of rows()) {
      const i = byHour ? Math.floor((s.hour - start) / HOUR) : Math.round((dayStart(s.hour) - dayStart(start)) / DAY);
      if (i < 0 || i >= n) continue;
      const val = metric() === "tokens" ? processed(s) : (s.cost ?? 0);
      if (val <= 0) continue;
      buckets[i].byAgent[s.agent] = (buckets[i].byAgent[s.agent] ?? 0) + val;
      buckets[i].total += val;
      totalsByAgent.set(s.agent, (totalsByAgent.get(s.agent) ?? 0) + val);
    }
    const agents = [...totalsByAgent.entries()].sort((a, b) => b[1] - a[1]).map(([a]) => a);
    const maxTotal = Math.max(0.0001, ...buckets.map((b) => b.total));
    return { buckets, agents, totalsByAgent, maxTotal };
  });
  const models = createMemo((): ModelRow[] => {
    const by = new Map<string, ModelRow>();
    for (const s of rows()) {
      const key = modelKey(s);
      const r = by.get(key) ?? { key, agent: s.agent, model: s.model, turns: 0, fresh: 0, cache: 0, cost: null };
      r.turns += s.turns;
      r.fresh += fresh(s);
      r.cache += s.cacheRead;
      if (s.cost !== null) r.cost = (r.cost ?? 0) + s.cost;
      by.set(key, r);
    }
    return [...by.values()].sort((a, b) => (b.cost ?? 0) - (a.cost ?? 0) || b.fresh - a.fresh);
  });
  const modelPartition = createMemo(() => {
    const allModels = models();
    const sum = allModels.reduce((acc, m) => acc + (metric() === "cost" ? (m.cost ?? 0) : m.fresh + m.cache), 0);
    if (sum <= 0 || allModels.length <= 4) return { main: allModels, tiny: [] as ModelRow[] };
    const main: ModelRow[] = [];
    const tiny: ModelRow[] = [];
    for (const m of allModels) {
      const v = metric() === "cost" ? (m.cost ?? 0) : m.fresh + m.cache;
      if (v / sum >= 0.01) main.push(m);
      else tiny.push(m);
    }
    return { main: main.length ? main : allModels, tiny: main.length ? tiny : [] };
  });
  const t = totals;
  return (
    <>
      <div class="filters usage-period">
        <Segmented
          label="Period"
          value={days()}
          onChange={setDays}
          options={[
            { id: "today", label: "Today" },
            { id: "24h", label: "24h" },
            { id: "7", label: "7d" },
            { id: "30", label: "30d" },
            { id: "90", label: "90d" },
            { id: "custom", label: "Custom" },
          ]}
        />
        <Show when={days() === "custom"}>
          <input type="date" aria-label="From date" value={customFrom()} onInput={(e) => setCustomFrom(e.currentTarget.value)} />
          <span class="muted small">to</span>
          <input type="date" aria-label="To date" value={customTo()} onInput={(e) => setCustomTo(e.currentTarget.value)} />
        </Show>
      </div>
      <Show when={spend()?.some((x) => !x.data) || (!scope() && Object.values(st.machines).some((m) => m.conn !== "open"))}>
        <p class="hint">Some environments are unavailable. Totals include responding machines only.</p>
      </Show>
      <div class="usage-filters">
        <ScopeFilters providers={providers()} />
        <Show when={sessions().size}>
          <label>Thread
            <select aria-label="Usage session" value={session()} onChange={(e) => setSession(e.currentTarget.value)}>
              <option value="">All threads</option>
              <For each={Array.from(sessions())}>{([key, label]) => <option value={key}>{label}</option>}</For>
            </select>
          </label>
        </Show>
        <label>Model
          <select aria-label="Usage model" value={model()} onChange={(e) => setModel(e.currentTarget.value)}>
            <option value="">All models</option>
          <For each={Array.from(choices())}>{([key, label]) => <option value={key} selected={model() === key}>{label}</option>}</For>
          </select>
        </label>
        <button class="btn small" disabled={!scope() && !provider() && !session() && !model()}
          onClick={() => { resetScope(); setSession(""); setModel(""); setPinnedAgent(null); }}>Clear filters</button>
      </div>
      <div classList={{ "spend-body": true, stale: spend.loading }}>
        <div class="tiles usage-summary">
          <Tile
            label="Estimated cost"
            value={t().turns - t().unpriced > 0 ? dollars(t().cost) : "—"}
            sub={t().unpriced ? `${t().unpriced} ${t().unpriced === 1 ? "record" : "records"} without a price` : undefined}
          />
          <Tile label="Processed tokens" value={compact(t().processed)} sub={compact(t().cacheRead) + " read from cache"} />
          <Tile label="Cache hit" value={t().hit === null ? "—" : (t().hit! * 100).toFixed(1) + "%"} sub="Share of input tokens" />
          <Tile label="Cache savings" value={savings().amount === null ? "—" : dollars(savings().amount!)}
            sub={savings().missing ? compact(savings().missing) + " cached tokens without rates" : "Compared with full input price"} />
          <Tile label="Usage records" value={compact(t().turns)} />
        </div>
        <div ref={chart} class="group chart-card">
          <div class="group-row group-title">
            <h2 class="label">{metric() === "cost" ? "Estimated cost" : "Tokens"} by agent · {hourly() ? "hourly" : "daily"}</h2>
            <div style={{ display: "flex", "align-items": "center", gap: "6px" }}>
              <button
                type="button"
                classList={{ "btn": true, small: true, primary: shareMode() }}
                aria-pressed={shareMode()}
                title="Switch between amounts and percentage shares"
                onClick={() => setShareMode((v) => !v)}
              >
                % share
              </button>
              <Segmented
                label="Usage metric"
                value={metric()}
                onChange={setMetric}
                options={[
                  { id: "cost", label: "Cost" },
                  { id: "tokens", label: "Tokens" },
                ]}
              />
            </div>
          </div>
          <div class="group-row" style={{ "flex-direction": "column", "align-items": "stretch", gap: "10px" }}>
            <Show
              when={stacked().buckets.some((b) => b.total > 0)}
              fallback={<span class="hint">{spend.loading ? "Loading usage…" : t().turns && metric() === "cost" ? "No cost to plot. Select Tokens to see activity." : "No usage for this period and filter selection."}</span>}
            >
              <div class="u-legend">
                <For each={stacked().agents}>
                  {(ag) => (
                    <button
                      type="button"
                      classList={{ "u-legend-item": true, on: pinnedAgent() === ag, dim: !!activeAgent() && activeAgent() !== ag }}
                      onMouseEnter={() => setHoveredAgent(ag)}
                      onMouseLeave={() => setHoveredAgent(null)}
                      onClick={() => setPinnedAgent((cur) => (cur === ag ? null : ag))}
                    >
                      <span class="u-legend-dot" style={{ background: providerColor(ag) }} />
                      <span>{ag}</span>
                      <span class="muted">
                        {metric() === "cost" ? dollars(stacked().totalsByAgent.get(ag) ?? 0) : compact(stacked().totalsByAgent.get(ag) ?? 0)}
                      </span>
                    </button>
                  )}
                </For>
              </div>
              <div class="u-bars" onMouseLeave={() => setHoveredBucket(null)}>
                <For each={stacked().buckets}>
                  {(b, i) => {
                    const fmt = (v: number) => (metric() === "cost" ? dollars(v) : compact(v));
                    const active = () => hoveredBucket() === null || hoveredBucket() === i();
                    return (
                      <div
                        classList={{ "u-bar-col": true, dim: !active() }}
                        onMouseEnter={() => setHoveredBucket(i())}
                        title={`${b.sub}: ${fmt(b.total)}`}
                      >
                        <div class="u-bar-track">
                          <Show when={b.total > 0}>
                            <div
                              class="u-bar-stack"
                              style={{ height: shareMode() ? "100%" : `${Math.max(3, (b.total / stacked().maxTotal) * 100)}%` }}
                            >
                              <For each={stacked().agents}>
                                {(ag) => {
                                  const v = () => b.byAgent[ag] ?? 0;
                                  const pct = () => (b.total > 0 ? (v() / b.total) * 100 : 0);
                                  return (
                                    <Show when={v() > 0}>
                                      <div
                                        classList={{ "u-bar-fill": true, dim: !!activeAgent() && activeAgent() !== ag }}
                                        style={{
                                          height: `${pct()}%`,
                                          background: providerColor(ag),
                                          "border-top": `1.5px solid ${providerColor(ag)}`,
                                        }}
                                      />
                                    </Show>
                                  );
                                }}
                              </For>
                            </div>
                          </Show>
                        </div>
                        <span class="u-bar-label">{i() % Math.max(1, Math.ceil(stacked().buckets.length / 12)) === 0 ? b.label : ""}</span>
                      </div>
                    );
                  }}
                </For>
              </div>
              <Show when={hoveredBucket() !== null && stacked().buckets[hoveredBucket()!]}>
                {(b) => (
                  <div class="u-bar-tip">
                    <b>{b().sub}</b>
                    <span>{metric() === "cost" ? dollars(b().total) : compact(b().total) + " tokens"}</span>
                    <For each={stacked().agents.filter((ag) => (b().byAgent[ag] ?? 0) > 0)}>
                      {(ag) => {
                        const v = b().byAgent[ag] ?? 0;
                        const share = b().total > 0 ? Math.round((v / b().total) * 100) : 0;
                        return (
                          <span class="u-tip-chip">
                            <i style={{ background: providerColor(ag) }} />
                            {ag}: {metric() === "cost" ? dollars(v) : compact(v)} ({share}%)
                          </span>
                        );
                      }}
                    </For>
                  </div>
                )}
              </Show>
            </Show>
          </div>
        </div>
        <details class="usage-breakdown">
          <summary>Token breakdown</summary>
          <div class="tiles">
            <For each={tokenKinds}>{(k) => <Tile label={rateLabels[k]} value={compact(t()[k])} />}</For>
          </div>
        </details>
        <Show when={models().length}>
          <div class="group">
            <h2 class="group-row group-title label">Usage by model</h2>
            <div class="usage-table-scroll">
              <table class="spend-table">
                <thead>
                  <tr>
                    <th>Agent</th>
                    <th>Model</th>
                    <th class="num">Records</th>
                    <th class="num">Non-cached + writes</th>
                    <th class="num">Cache read</th>
                    <th class="num">Cost</th>
                  </tr>
                </thead>
                <tbody>
                  <For each={showTinyModels() ? models() : modelPartition().main}>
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
            <Show when={modelPartition().tiny.length > 0}>
              <div class="group-row">
                <button class="linkish small" onClick={() => setShowTinyModels((v) => !v)}>
                  {showTinyModels() ? "Hide models under 1%" : `Show ${modelPartition().tiny.length} smaller model${modelPartition().tiny.length === 1 ? "" : "s"} (<1%)`}
                </button>
              </div>
            </Show>
            <details class="usage-prices">
              <summary>Model prices</summary>
              <p class="hint">
                USD per million tokens. For known Codex models with no reported cost, estimates use standard short-context rates and 30-minute cache writes (Dec
                2026). Actual charges vary by tier and context. Overrides apply across environments on this device.
              </p>
              <For each={models()}>
                {(r) => (
                  <form
                    class="filters"
                    onSubmit={(e) => {
                      e.preventDefault();
                      const data = new FormData(e.currentTarget);
                      savePrice(r.key, Object.fromEntries(tokenKinds.map((k) => [k, Number(data.get(k))])) as Rates);
                    }}
                  >
                    <b>
                      {r.agent} · {r.model}
                    </b>
                    <For each={tokenKinds}>
                      {(k) => (
                        <label>
                          {rateLabels[k]}
                          <input
                            type="number"
                            step="any"
                            min="0"
                            max="1000000"
                            required
                            name={k}
                            value={prices()[r.key]?.[k] ?? referenceRates(r)?.[k] ?? ""}
                          />
                        </label>
                      )}
                    </For>
                    <button class="btn">Apply</button>
                    <button type="button" class="btn" disabled={!prices()[r.key]} onClick={() => savePrice(r.key)}>
                      Reset
                    </button>
                  </form>
                )}
              </For>
            </details>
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

function LimitForecastChart(p: {
  history: readonly LimitPoint[];
  projected: readonly LimitPoint[];
  now: number;
  since: number;
  until: number;
  color: string;
  emptyAt: number | null;
}) {
  const W = 560;
  const H = 136;
  const PAD_L = 34;
  const PAD_R = 12;
  const PAD_T = 12;
  const PAD_B = 22;
  const span = Math.max(1, p.until - p.since);
  const xOf = (t: number) => PAD_L + ((t - p.since) / span) * (W - PAD_L - PAD_R);
  const yOf = (v: number) => PAD_T + (1 - Math.max(0, Math.min(100, v)) / 100) * (H - PAD_T - PAD_B);
  const pathOf = (pts: readonly LimitPoint[]) =>
    pts.map((pt, i) => `${i === 0 ? "M" : "L"}${xOf(pt.at).toFixed(1)},${yOf(pt.value).toFixed(1)}`).join(" ");
  const areaOf = (pts: readonly LimitPoint[]) => {
    if (pts.length < 2) return "";
    const base = yOf(0).toFixed(1);
    return `${pathOf(pts)} L${xOf(pts[pts.length - 1].at).toFixed(1)},${base} L${xOf(pts[0].at).toFixed(1)},${base} Z`;
  };
  const nowX = () => xOf(p.now);
  return (
    <svg class="limit-chart" viewBox={`0 0 ${W} ${H}`} role="img" aria-label="Remaining quota forecast">
      <For each={[0, 50, 100]}>
        {(v) => (
          <>
            <line x1={PAD_L} y1={yOf(v)} x2={W - PAD_R} y2={yOf(v)} class="limit-grid" />
            <text x={PAD_L - 6} y={yOf(v) + 3.5} text-anchor="end" class="limit-axis">
              {v}%
            </text>
          </>
        )}
      </For>
      <Show when={p.history.length > 1}>
        <path d={areaOf(p.history)} fill={p.color} fill-opacity="0.14" />
        <path d={pathOf(p.history)} fill="none" stroke={p.color} stroke-width="2" />
      </Show>
      <Show when={p.projected.length > 1}>
        <path d={pathOf(p.projected)} fill="none" stroke={p.color} stroke-width="2" stroke-dasharray="5 4" stroke-opacity="0.75" />
      </Show>
      <line x1={nowX()} y1={PAD_T} x2={nowX()} y2={H - PAD_B} class="limit-now" />
      <text x={nowX()} y={H - 5} text-anchor="middle" class="limit-axis">
        Now
      </text>
      <Show when={p.emptyAt && p.emptyAt > p.now && p.emptyAt <= p.until}>
        <circle cx={xOf(p.emptyAt!)} cy={yOf(0)} r="4" fill="var(--red)" />
        <text x={Math.min(W - PAD_R - 4, xOf(p.emptyAt!))} y={PAD_T + 10} text-anchor="end" class="limit-empty-label">
          Runs out {date(p.emptyAt!)}
        </text>
      </Show>
      <text x={PAD_L} y={H - 5} text-anchor="start" class="limit-axis">
        {date(p.since)}
      </text>
      <text x={W - PAD_R} y={H - 5} text-anchor="end" class="limit-axis">
        {date(p.until)}
      </text>
    </svg>
  );
}

function LimitsTab() {
  const tick = useTicker(60_000);
  const machines = () => (scope() ? [scope() === "local" ? null : scope().slice("remote:".length)] : liveMachines());
  const usageFor = (m: string | null) => (m ? st.machines[m]?.usage : st.usage);
  // Keep unverified and failed reports separate, even at identical quota levels.
  const reports = createMemo(() => {
    const groups = new Map<string, {plan:PlanUsage; hosts:string[]}>();
    for (const machine of machines()) {
      const host = machine ?? st.hello?.machine ?? "Local";
      for (const plan of usageFor(machine)?.plans ?? []) {
        if (provider() && provider() !== plan.provider) continue;
        const key = JSON.stringify(plan.accountKey && !plan.error
          ? ["account", plan.provider, plan.accountKey]
          : ["host", machine, plan.provider]);
        const group = groups.get(key) ?? {plan,hosts:[]};
        if (!group.hosts.includes(host)) group.hosts.push(host);
        if (plan.fetchedAt > group.plan.fetchedAt) group.plan = plan;
        groups.set(key,group);
      }
    }
    return [...groups.values()].map(({plan,hosts}) => ({
      ...plan, source: machines().length === 1 ? plan.source : hosts.join(", ") + " · " + plan.source,
    }));
  });
  // Persist readings so detailed forecasts build real history over time.
  createEffect(() => {
    for (const plan of reports()) {
      if (plan.error) continue;
      for (const w of plan.windows) {
        const key = `${plan.provider}:${plan.accountKey ?? plan.label}:${w.label}`;
        recordLimitSample(key, {
          at: plan.fetchedAt || Date.now(),
          remaining: Math.max(0, 100 - w.used),
          resetsAt: w.resetsAt ?? null,
        });
      }
    }
  });

  const [spend] = createResource(
    () => ({ on: machines(), t: tick(), revision: revision() }),
    async ({ on }) => {
      const since = Date.now() - 7 * DAY;
      const results = await Promise.all(on.map((m) => callOn(m, "usage.spend", { since }).catch(() => [] as Spend[])));
      return results.flat();
    },
  );

  return (
    <>
      <div class="filters">
        <Segmented<LimitsMode>
          label="Limits view"
          value={limitsMode()}
          onChange={saveLimitsMode}
          options={[
            { id: "simple", label: "Simple" },
            { id: "detailed", label: "Detailed" },
          ]}
        />
      </div>
      <div class="usage-filters">
        <ScopeFilters providers={[...new Set([
          ...machines().flatMap(m => usageFor(m)?.plans.map(p => p.provider) ?? []),
          ...(provider() ? [provider()] : []),
        ])].sort()} />
        <button class="btn small" disabled={!scope() && !provider()} onClick={resetScope}>Clear filters</button>
      </div>
      <div class="groups">
        <For each={reports()} fallback={<div class="hint">{provider() || scope() ? "No limits reported for these filters. Clear filters to see all plans." : "No plan limits reported yet. Sign in to a provider to see its limits."}</div>}>
          {(plan) => {
            const now = tick();
            const color = providerColor(plan.provider);
            const usageSpans = createMemo(() =>
              (spend() ?? [])
                .filter((s) => s.agent.toLowerCase().includes(plan.provider.toLowerCase()))
                .map((s) => ({ from: s.hour, to: s.hour + HOUR, amount: Math.max(1, processed(s)) })),
            );
            const primaryWin = () => plan.windows.find((w) => /week|7d/i.test(w.label)) ?? plan.windows[0];
            const forecast = createMemo(() => {
              const w = primaryWin();
              if (!w) return null;
              const periodMs = windowPeriodMs(w.label) ?? 7 * DAY;
              const key = `${plan.provider}:${plan.accountKey ?? plan.label}:${w.label}`;
              const samples = readLimitSamples(key);
              const since = now - Math.min(periodMs, 7 * DAY);
              const untilT = w.resetsAt && w.resetsAt > now ? w.resetsAt + HOUR : now + Math.min(periodMs, 7 * DAY);
              return forecastLimits({
                accounts: [
                  {
                    key,
                    now: { at: now, remaining: Math.max(0, 100 - w.used), resetsAt: w.resetsAt ?? null },
                    periodMs,
                    samples,
                  },
                ],
                usage: usageSpans(),
                now,
                since,
                until: untilT,
                burnHours: periodMs <= 24 * HOUR ? 4 : 24,
              });
            });

            const verdict = () => {
              const f = forecast();
              const w = primaryWin();
              if (!f || !w) return "No limit data yet.";
              if (w.used >= 100) return w.resetsAt ? `Limit reached · resets in ${until(w.resetsAt)}` : "Limit reached.";
              if (f.emptyAt && (!w.resetsAt || f.emptyAt < w.resetsAt)) {
                return `At this pace, runs out in ${until(f.emptyAt)}${w.resetsAt ? ` (resets in ${until(w.resetsAt)})` : ""}.`;
              }
              if (w.resetsAt) return `On track to last until reset in ${until(w.resetsAt)}.`;
              return `${Math.round(Math.max(0, 100 - w.used))}% remaining.`;
            };

            return (
              <div class="group">
                <div class="group-row group-title">
                  <div style={{ display: "flex", "align-items": "center", gap: "8px" }}>
                    <span class="u-legend-dot" style={{ background: color }} />
                    <b>{plan.label}</b><span class="muted small">{plan.source} · {clock(plan.fetchedAt)}</span>
                  </div>
                  <span class="muted small">{verdict()}</span>
                </div>
                <Show when={!plan.error} fallback={<div class="group-row error-text">{plan.error}</div>}>
                  <For each={plan.windows}>
                    {(w) => (
                      <div class="group-row">
                        <Meter w={w} />
                      </div>
                    )}
                  </For>
                  <Show when={limitsMode() === "detailed" && forecast()}>
                    {(f) => (
                      <div class="group-row" style={{ "flex-direction": "column", "align-items": "stretch", gap: "6px" }}>
                        <div class="muted small" style={{ display: "flex", "justify-content": "space-between" }}>
                          <span>{primaryWin()?.label} projection</span>
                          <span>Burn rate: {f().burnPerHour.toFixed(2)}%/hr</span>
                        </div>
                        <LimitForecastChart
                          history={f().history}
                          projected={f().projected}
                          now={now}
                          since={f().history[0]?.at ?? now - 3 * DAY}
                          until={f().projected.at(-1)?.at ?? now + 3 * DAY}
                          color={color}
                          emptyAt={f().emptyAt}
                        />
                      </div>
                    )}
                  </Show>
                </Show>
              </div>
            );
          }}
        </For>
      </div>
    </>
  );
}

export function UsageView() {
  return (
    <div class="page usage-page">
      <div class="page-head">
        <PageTitle icon="usage">Usage</PageTitle>
        <button
          class="icon-btn"
          onClick={() => {
            refreshRows((n) => n + 1);
            void refreshUsage(true);
            for (const m of liveMachines()) if (m) void callOn(m, "usage.get", { refresh: true }).catch(() => {});
          }}
          title="Refresh"
          aria-label="Refresh"
        >
          <Icon name="refresh" size={15} />
        </button>
        <button class="icon-btn" aria-label="Close usage" onClick={() => setSt("view","terminal")}><Icon name="x" /></button>
        <div class="usage-navigation">
          <Segmented
            label="Usage sections"
            value={tab()}
            onChange={setTab}
            options={[
              { id: "agents", label: "Overview" },
              { id: "limits", label: "Limits" },
              { id: "compute", label: "Machines" },
            ]}
          />
          <span class="muted small">{tab() === "agents" ? "Estimated spend and token activity" : tab() === "limits" ? "Plan quotas, reset times and forecasts" : "CPU, memory and power history"}</span>
        </div>
      </div>
      <Show when={tab() === "agents"}>
        <Agents />
      </Show>
      <Show when={tab() === "limits"}>
        <LimitsTab />
      </Show>
      <Show when={tab() === "compute"}>
        <Compute />
      </Show>
    </div>
  );
}

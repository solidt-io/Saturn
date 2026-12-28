import { For, Show, createEffect, createMemo, createResource, createSignal, onCleanup } from "solid-js";
import type { JSXElement } from "solid-js";
import type { MachineStats, PlanUsage, Sample, Spend, UsageWindow } from "@saturn/protocol";
import { machineIcon } from "../machines.ts";
import { callOn, setSt, refreshUsage, machineOf, st } from "../state.ts";
import { cacheSavings, periodStart, type UsagePeriod, modelKey, priced, processed, referenceRates, rateLabels, tokenKinds, totals as sumUsage, type Rates } from "@saturn/protocol/usage";
import { gb, until } from "../format.ts";
import { Icon, PageTitle } from "../ui/Icon.tsx";
import { AreaChart } from "../ui/Chart.tsx";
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
          <b>{Math.round(p.w.used)}% used</b> · {Math.round(100 - p.w.used)}% left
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

type Tab = "agents" | "compute";
type Days = UsagePeriod;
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

function Agents() {
  const [metric, setMetric] = createSignal<"tokens" | "cost">("tokens");
  const [model, setModel] = createSignal("");
  let limits!: HTMLDivElement;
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
        limits.scrollIntoView({block:"start"});
        e.preventDefault();
        return;
      }
      if (key !== "c" && key !== "t") return;
      setMetric(key === "c" ? "cost" : "tokens");
    }
    chart.scrollIntoView({block:"nearest"});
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
  // Keep unverified and failed reports separate, even at identical quota levels.
  const reports = createMemo(() => {
    const groups = new Map<string, {plan:PlanUsage; hosts:string[]}>();
    for (const machine of machines()) {
      const host = machine ?? st.hello?.machine ?? "Local";
      for (const plan of usageFor(machine)?.plans ?? []) {
        if (provider() && provider() !== plan.provider) continue;
        const key = JSON.stringify(plan.accountKey && !plan.error
          ? ["account", plan.accountKey]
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
  const tick = useTicker(60_000);
  const since = createMemo(() => periodStart(days(), tick()));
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
    scoped().filter((s) => !model() || modelKey(s) === model())
      .map((s) => priced(s, prices()[modelKey(s)])),
  );
  const totals = createMemo(() => sumUsage(rows()));
  const savings = createMemo(() => cacheSavings(rows(), prices()));
  const hourly = () => days() === "today" || days() === "24h";
  const fresh = (s: Spend) => processed(s) - s.cacheRead;
  const bars = createMemo((): Bar[] => {
    const byHour = hourly();
    const n = byHour ? Math.floor((Date.now() - since()) / HOUR) + 1 : Number(days());
    const start = since();
    const sums = new Array<number>(n).fill(0);
    for (const s of rows()) {
      const i = byHour ? Math.floor((s.hour - start) / HOUR) : Math.round((dayStart(s.hour) - start) / DAY);
      if (i >= 0 && i < n) sums[i] += metric() === "tokens" ? processed(s) : (s.cost ?? 0);
    }
    return sums.map((y, i) => {
      const day = new Date(start);
      const t = byHour ? start + i * HOUR : day.setDate(day.getDate() + i);
      return {
        y,
        label: byHour ? String(new Date(t).getHours()) : days() === "7" ? weekday(t) : String(new Date(t).getDate()),
        sub: byHour ? `${clock(t)}–${clock(t + HOUR)}` : date(t),
      };
    });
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
  const t = totals;
  return (
    <>
      <div class="filters">
        <select aria-label="Usage environment" value={scope()} onChange={(e) => setScope(e.currentTarget.value)}>
          <option value="">All environments</option>
          <option value="local">{st.hello?.machine ?? "This machine"}</option>
          <For each={Object.keys(st.machines)}>{(m) => <option value={"remote:" + m}>{m}</option>}</For>
        </select>
        <select aria-label="Usage provider" value={provider()} onChange={(e) => setProvider(e.currentTarget.value)}>
          <option value="">All providers</option>
          <For each={providers()}>{(p) => <option value={p}>{p}</option>}</For>
        </select>
        <button class="btn" onClick={() => limits.scrollIntoView({block:"start"})}>Plan limits ↓</button>
      </div>
      <Show when={spend()?.some((x) => !x.data) || (!scope() && Object.values(st.machines).some((m) => m.conn !== "open"))}>
        <p class="hint">Some environments are unavailable. Totals include responding machines only.</p>
      </Show>
      <h2 class="label">Activity</h2>
      <Show when={sessions().size}>
        <div class="filters">
          <select aria-label="Usage session" value={session()} onChange={(e) => setSession(e.currentTarget.value)}>
            <option value="">All sessions</option>
            <For each={Array.from(sessions())}>{([key, label]) => <option value={key}>{label}</option>}</For>
          </select>
        </div>
      </Show>
      <div class="filters">
        <select aria-label="Usage model" value={model()} onChange={(e) => setModel(e.currentTarget.value)}>
          <option value="">All models</option>
          <For each={Array.from(choices())}>{([key, label]) => <option value={key} selected={model() === key}>{label}</option>}</For>
        </select>
        <Segmented
          label="Period"
          value={days()}
          onChange={setDays}
          options={[
            { id: "today", label: "Today" },
            { id: "24h", label: "24 hours" },
            { id: "7", label: "7 days" },
            { id: "30", label: "30 days" },
            { id: "90", label: "90 days" },
          ]}
        />
      </div>
      <div classList={{ "spend-body": true, stale: spend.loading }}>
        <div ref={chart} class="group chart-card">
          <div class="group-row group-title">
            <b>
              {metric() === "tokens" ? "Processed tokens" : "Estimated cost"} per {hourly() ? "hour" : "day"}
            </b>
            <Segmented
              label="Usage metric"
              value={metric()}
              onChange={setMetric}
              options={[
                { id: "tokens", label: "Tokens" },
                { id: "cost", label: "Cost" },
              ]}
            />
          </div>
          <div class="group-row">
            <Show when={metric() === "tokens" || t().turns > t().unpriced} fallback={<span class="hint">No priced usage in this period.</span>}>
              <AreaChart points={bars().map((b,x) => ({x, y:b.y}))} from={0} to={Math.max(1,bars().length-1)}
                ticks={x => bars()[Math.round(x)]?.label ?? ""} time={x => bars()[x]?.sub ?? ""} fmt={metric() === "tokens" ? compact : dollars} label={metric() === "tokens" ? "Processed tokens" : "Estimated cost"} />
            </Show>
          </div>
        </div>
        <div class="tiles">
          <Tile
            label="API estimate"
            value={t().turns - t().unpriced > 0 ? dollars(t().cost) : "—"}
            sub={t().unpriced ? `${t().unpriced} ${t().unpriced === 1 ? "record" : "records"} without a price` : undefined}
          />
          <Tile label="Processed tokens" value={compact(t().processed)} sub={compact(t().cacheRead) + " read from cache"} />
          <Tile label="Cache hit" value={t().hit === null ? "—" : (t().hit! * 100).toFixed(1) + "%"} sub="Share of input tokens" />
          <Tile label="Cache savings" value={savings().amount === null ? "—" : dollars(savings().amount!)}
            sub={savings().missing ? compact(savings().missing) + " cached tokens without rates" : "Compared with full input price"} />
          <Tile label="Usage records" value={compact(t().turns)} />
        </div>
        <div class="tiles">
          <For each={tokenKinds}>{(k) => <Tile label={rateLabels[k]} value={compact(t()[k])} />}</For>
        </div>
        <Show
          when={models().length}
          fallback={<div class="hint">No agent usage {days() === "today" ? "today" : "in this period"}. Chats started from Saturn count here.</div>}
        >
          <div class="group">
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
      <div ref={limits} class="usage-limits">
        <Plans reports={reports()} />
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
        <PageTitle icon="usage">Usage</PageTitle>
        <button class="icon-btn" aria-label="Close usage" onClick={() => setSt("view","terminal")}><Icon name="x" /></button>
        <Segmented
          label="Usage"
          value={tab()}
          onChange={setTab}
          options={[
            { id: "agents", label: "Agents" },
            { id: "compute", label: "Compute" },
          ]}
        />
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
      </div>
      <Show when={tab() === "agents"} fallback={<Compute />}>
        <Agents />
      </Show>
    </div>
  );
}

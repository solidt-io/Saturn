import { For, Show, createMemo, createSignal, onCleanup, onMount } from "solid-js";

export interface Point {
  x: number;
  y: number | null;
}

const H = 120;
const AXIS = 20;
const LEFT = 48;
const TOP = 6;

/** The smallest of 1, 2, 2.5 or 5 times a power of ten that is at least v. */
export function niceMax(v: number): number {
  if (v <= 0) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  return ([1, 2, 2.5, 5, 10].find((m) => m * p >= v) ?? 10) * p;
}

function useWidth(): [() => number, (el: HTMLDivElement) => void] {
  const [w, setW] = createSignal(0);
  let el: HTMLDivElement | undefined;
  let ro: ResizeObserver | undefined;
  onMount(() => {
    if (!el) return;
    const box = el;
    ro = new ResizeObserver(() => setW(box.clientWidth));
    ro.observe(box);
    setW(box.clientWidth);
  });
  onCleanup(() => ro?.disconnect());
  return [w, (e) => (el = e)];
}

const px = (e: PointerEvent) => e.clientX - (e.currentTarget as Element).getBoundingClientRect().left;

interface Frame {
  /** Formats a y value for the tooltip, and for ticks unless tick is given. */
  fmt: (y: number) => string;
  tick?: (y: number) => string;
  label: string;
}

function YAxis(p: { max: number; width: number; fmt: (y: number) => string }) {
  const y = (v: number) => TOP + H - (v / p.max) * H;
  return (
    <For each={[0, p.max / 2, p.max]}>
      {(v) => (
        <>
          <line class="chart-grid" x1={LEFT} x2={p.width} y1={y(v)} y2={y(v)} />
          <text x={LEFT - 6} y={y(v) + 3} text-anchor="end">
            {p.fmt(v)}
          </text>
        </>
      )}
    </For>
  );
}

function Tip(p: { left: number; value: string; sub: string }) {
  return (
    <div class="chart-tip" style={{ left: `${p.left}px` }}>
      <b>{p.value}</b>
      <span>{p.sub}</span>
    </div>
  );
}

/** One series over time as a 2px line on a faint wash; gaps where y is null. Hover or arrow keys read a point. */
export function AreaChart(p: Frame & { points: Point[]; max?: number; limit?: number | null; from: number; to: number; time: (x: number) => string; ticks: (x: number) => string }) {
  const [width, measure] = useWidth();
  const [at, setAt] = createSignal<number | null>(null);
  const max = createMemo(() => p.max ?? niceMax(Math.max(0, ...p.points.map((q) => q.y ?? 0))));
  const sx = (x: number) => LEFT + ((x - p.from) / Math.max(1, p.to - p.from)) * (width() - LEFT - 4);
  const sy = (y: number) => TOP + H - (Math.min(y, max()) / max()) * H;
  const runs = createMemo(() => {
    const out: Point[][] = [];
    let cur: Point[] = [];
    for (const q of p.points) {
      if (q.y === null) {
        if (cur.length) out.push(cur);
        cur = [];
      } else cur.push(q);
    }
    if (cur.length) out.push(cur);
    return out;
  });
  const line = (r: Point[]) => r.map((q, i) => `${i ? "L" : "M"}${sx(q.x).toFixed(1)},${sy(q.y!).toFixed(1)}`).join("");
  const area = (r: Point[]) => `${line(r)}L${sx(r[r.length - 1].x).toFixed(1)},${TOP + H}L${sx(r[0].x).toFixed(1)},${TOP + H}Z`;
  const ticks = createMemo(() => {
    const n = Math.max(2, Math.min(6, Math.floor(width() / 120)));
    return Array.from({ length: n }, (_, i) => p.from + ((p.to - p.from) * (i + 0.5)) / n);
  });
  const near = (px: number) => {
    let best: number | null = null;
    let d = Infinity;
    p.points.forEach((q, i) => {
      const dd = Math.abs(sx(q.x) - px);
      if (q.y !== null && dd < d) [best, d] = [i, dd];
    });
    return best;
  };
  const step = (dir: number) => {
    const ok = p.points.map((q, i) => (q.y === null ? -1 : i)).filter((i) => i >= 0);
    if (!ok.length) return;
    const cur = at() ?? ok[ok.length - 1];
    const k = ok.indexOf(cur);
    setAt(ok[Math.max(0, Math.min(ok.length - 1, (k < 0 ? ok.length - 1 : k) + dir))]);
  };
  const hit = () => (at() === null ? null : p.points[at()!]);
  return (
    <div class="chart" ref={measure}>
      <Show when={width() > LEFT}>
        <svg
          width={width()}
          height={TOP + H + AXIS}
          role="img"
          aria-label={p.label}
          tabIndex={0}
          onPointerMove={(e) => setAt(near(px(e)))}
          onPointerLeave={() => setAt(null)}
          onBlur={() => setAt(null)}
          onKeyDown={(e) => {
            if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
              e.preventDefault();
              step(e.key === "ArrowLeft" ? -1 : 1);
            }
          }}
        >
          <YAxis max={max()} width={width()} fmt={p.tick ?? p.fmt} />
          <For each={ticks()}>
            {(x) => (
              <text x={sx(x)} y={TOP + H + 14} text-anchor="middle">
                {p.ticks(x)}
              </text>
            )}
          </For>
          <For each={runs()}>
            {(r) => (
              <>
                <path class="chart-area" d={area(r)} />
                <path class="chart-line" d={line(r)} />
              </>
            )}
          </For>
          <Show when={p.limit != null && p.limit <= max()}>
            <line x1={LEFT} x2={width()} y1={sy(p.limit!)} y2={sy(p.limit!)} stroke="var(--orange)" stroke-dasharray="5 4" />
          </Show>
          <Show when={hit()}>
            {(q) => (
              <>
                <line class="chart-cross" x1={sx(q().x)} x2={sx(q().x)} y1={TOP} y2={TOP + H} />
                <circle class="chart-dot" cx={sx(q().x)} cy={sy(q().y!)} r={4} />
              </>
            )}
          </Show>
        </svg>
        <Show when={hit()}>{(q) => <Tip left={sx(q().x)} value={p.fmt(q().y!)} sub={p.time(q().x)} />}</Show>
      </Show>
    </div>
  );
}

export interface Bar {
  label: string;
  /** Shown in the tooltip under the value. */
  sub: string;
  y: number;
}

/** Columns from one baseline, at most 24px wide with a rounded top. Hover or arrow keys read a column. */
export function Columns(p: Frame & { bars: Bar[] }) {
  const [width, measure] = useWidth();
  const [at, setAt] = createSignal<number | null>(null);
  const max = createMemo(() => niceMax(Math.max(0, ...p.bars.map((b) => b.y))));
  const slot = () => (width() - LEFT - 4) / Math.max(1, p.bars.length);
  const bw = () => Math.max(2, Math.min(24, slot() - 2));
  const cx = (i: number) => LEFT + slot() * (i + 0.5);
  const every = () => Math.max(1, Math.ceil(36 / slot()));
  const col = (i: number, y: number) => {
    const h = (Math.min(y, max()) / max()) * H;
    if (h <= 0) return "";
    const r = Math.min(4, h, bw() / 2);
    const [x0, x1, base] = [cx(i) - bw() / 2, cx(i) + bw() / 2, TOP + H];
    const top = base - h;
    return `M${x0},${base}L${x0},${top + r}Q${x0},${top} ${x0 + r},${top}L${x1 - r},${top}Q${x1},${top} ${x1},${top + r}L${x1},${base}Z`;
  };
  const step = (dir: number) => {
    if (!p.bars.length) return;
    const cur = at() ?? p.bars.length - 1;
    setAt(Math.max(0, Math.min(p.bars.length - 1, cur + (at() === null ? 0 : dir))));
  };
  return (
    <div class="chart" ref={measure}>
      <Show when={width() > LEFT}>
        <svg
          width={width()}
          height={TOP + H + AXIS}
          role="img"
          aria-label={p.label}
          tabIndex={0}
          onPointerMove={(e) => {
            const i = Math.floor((px(e) - LEFT) / slot());
            setAt(i >= 0 && i < p.bars.length ? i : null);
          }}
          onPointerLeave={() => setAt(null)}
          onBlur={() => setAt(null)}
          onKeyDown={(e) => {
            if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
              e.preventDefault();
              step(e.key === "ArrowLeft" ? -1 : 1);
            }
          }}
        >
          <YAxis max={max()} width={width()} fmt={p.tick ?? p.fmt} />
          <For each={p.bars}>
            {(b, i) => (
              <>
                <path classList={{ "chart-col": true, on: at() === i() }} d={col(i(), b.y)} />
                <Show when={i() % every() === (p.bars.length - 1) % every()}>
                  <text x={cx(i())} y={TOP + H + 14} text-anchor="middle">
                    {b.label}
                  </text>
                </Show>
              </>
            )}
          </For>
        </svg>
        <Show when={at() !== null && p.bars[at()!]}>{(b) => <Tip left={cx(at()!)} value={p.fmt(b().y)} sub={b().sub} />}</Show>
      </Show>
    </div>
  );
}

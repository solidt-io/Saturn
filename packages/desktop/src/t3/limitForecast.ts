// Adapted from Better T3 packages/shared/src/limitForecast.ts.

const HOUR = 3_600_000;
const EMPTY = 0.5;
const MAX_STEPS = 4_000;
const STORAGE_KEY = "saturn.limitHistory.v1";
const MAX_HISTORY_AGE_MS = 14 * 24 * HOUR;
const MAX_SAMPLES_PER_KEY = 400;

export interface LimitSample {
  readonly at: number;
  readonly remaining: number;
  readonly resetsAt: number | null;
}

export interface LimitPoint {
  readonly at: number;
  readonly value: number;
}

export interface ForecastAccount {
  readonly key: string;
  readonly now: LimitSample;
  readonly periodMs: number | null;
  readonly samples: readonly LimitSample[];
}

export interface UsageSpan {
  readonly from: number;
  readonly to: number;
  readonly amount: number;
}

export interface LimitForecast {
  readonly capacity: number;
  readonly current: number;
  readonly burnPerHour: number;
  readonly history: readonly LimitPoint[];
  readonly measuredFrom: number;
  readonly projected: readonly LimitPoint[];
  readonly emptyAt: number | null;
  readonly nextReset: { readonly at: number; readonly restores: number } | null;
}

const clamp = (v: number) => Math.max(0, Math.min(100, v));

const SPANS: [RegExp, number][] = [
  [/5h|session|hour/i, 5 * HOUR],
  [/day|24h|daily/i, 24 * HOUR],
  [/week|7d/i, 7 * 24 * HOUR],
  [/month|30d/i, 30 * 24 * HOUR],
];

export function windowPeriodMs(label: string): number | null {
  const exact = label.match(/\b(\d+)\s*(h|d|hours?|days?)\b/i);
  if (exact && Number(exact[1]) > 0) return Number(exact[1]) * (/^d/i.test(exact[2]!) ? 24 : 1) * HOUR;
  for (const [re, ms] of SPANS) {
    if (re.test(label)) return ms;
  }
  return null;
}

/** Returns 0..100 percent elapsed in the window (where an even pace puts used%), or null if unknown. */
export function evenPaceUsedPercent(label: string, resetsAt: number | null | undefined, now = Date.now()): number | null {
  const period = windowPeriodMs(label);
  if (!period || !resetsAt || resetsAt <= now) return null;
  const remainingFraction = Math.max(0, Math.min(1, (resetsAt - now) / period));
  return Math.max(0, Math.min(100, (1 - remainingFraction) * 100));
}

function readStore(): Record<string, LimitSample[]> {
  try {
    const raw = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "{}") as Record<string, LimitSample[]>;
    return raw && typeof raw === "object" ? raw : {};
  } catch {
    return {};
  }
}

export function recordLimitSample(key: string, sample: LimitSample): void {
  const store = readStore();
  const list = (Array.isArray(store[key]) ? store[key] : []).filter((s) => sample.at - s.at <= MAX_HISTORY_AGE_MS);
  const last = list.at(-1);
  if (last && sample.at <= last.at) return;
  if (last && sample.at - last.at < 5 * 60_000 && Math.abs(last.remaining - sample.remaining) < 0.5 && last.resetsAt === sample.resetsAt) {
    return;
  }
  list.push(sample);
  store[key] = list.slice(-MAX_SAMPLES_PER_KEY);
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(store));
  } catch {}
}

export function readLimitSamples(key: string): LimitSample[] {
  const store = readStore();
  return Array.isArray(store[key]) ? store[key] : [];
}

function spentBetween(usage: readonly UsageSpan[], from: number, to: number): number {
  let total = 0;
  for (const span of usage) {
    const overlap = Math.min(to, span.to) - Math.max(from, span.from);
    if (overlap > 0 && span.to > span.from) {
      total += (span.amount * overlap) / (span.to - span.from);
    }
  }
  return total;
}

const TELLING_SHARE = 0.25;

function estimateBefore(anchor: LimitSample, periodMs: number | null, usage: readonly UsageSpan[], since: number): LimitPoint[] {
  if (anchor.resetsAt === null || periodMs === null || periodMs <= 0) {
    return anchor.remaining >= 100 ? [{ at: since, value: 100 }] : [];
  }
  const start = anchor.resetsAt - periodMs;
  const used = 100 - anchor.remaining;
  if (start >= anchor.at) return [];
  const spent = spentBetween(usage, start, anchor.at);
  if (spent <= 0) {
    return used <= 0
      ? [{ at: Math.max(since, start), value: 100 }]
      : [
          {
            at: Math.max(since, start),
            value: since <= start ? 100 : clamp(100 - (used * (since - start)) / Math.max(1, anchor.at - start)),
          },
        ];
  }
  const points: LimitPoint[] = [];
  let windowStart = start;
  let windowEnd = anchor.at;
  while (windowEnd > since && points.length < MAX_STEPS) {
    const begin = windowStart;
    if (begin < start && (anchor.at - start < periodMs * TELLING_SHARE || (used * spentBetween(usage, begin, windowEnd)) / spent >= 100)) {
      break;
    }
    const cuts = new Set([Math.max(since, begin), windowEnd]);
    for (const { from, to } of usage) {
      if (from > begin && from < windowEnd && from > since) cuts.add(from);
      if (to > begin && to < windowEnd && to > since) cuts.add(to);
    }
    const inWindow = [...cuts]
      .sort((a, b) => a - b)
      .map((at) => ({ at, value: clamp(100 - (used * spentBetween(usage, begin, at)) / spent) }));
    points.unshift(...inWindow);
    windowEnd = begin;
    windowStart = begin - periodMs;
  }
  if (points.at(-1)?.at === anchor.at) points.pop();
  return points;
}

function accountTrack(account: ForecastAccount, usage: readonly UsageSpan[], since: number) {
  const readings = [...account.samples.filter((s) => s.at < account.now.at && s.at >= since), account.now];
  const first = readings[0]!;
  const track = estimateBefore(first, account.periodMs, usage, since);
  readings.forEach((reading, idx) => {
    const prev = readings[idx - 1];
    if (prev?.resetsAt != null && prev.resetsAt > prev.at && prev.resetsAt <= reading.at) {
      track.push({ at: prev.resetsAt, value: prev.remaining }, { at: prev.resetsAt, value: 100 });
    } else if (prev && reading.remaining > prev.remaining + EMPTY) {
      track.push({ at: reading.at, value: prev.remaining });
    }
    track.push({ at: reading.at, value: clamp(reading.remaining) });
  });
  return { track, measuredFrom: first.at };
}

export function limitValueAt(points: readonly LimitPoint[], at: number, side: "before" | "after" = "after"): number | null {
  let low = 0;
  let high = points.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    const pt = points[mid]!;
    if (side === "after" ? pt.at <= at : pt.at < at) low = mid + 1;
    else high = mid;
  }
  const left = points[low - 1];
  const right = points[low];
  if (side === "after" ? left?.at === at : right?.at === at) {
    return (side === "after" ? left : right)!.value;
  }
  if (!left || !right) return null;
  return left.value + ((right.value - left.value) * (at - left.at)) / (right.at - left.at);
}

function sumTracks(tracks: readonly (readonly LimitPoint[])[], from: number, to: number): LimitPoint[] {
  const times = new Set([from, to]);
  for (const track of tracks) for (const { at } of track) if (at > from && at < to) times.add(at);
  const total = (at: number, side: "before" | "after") => tracks.reduce((sum, tr) => sum + (limitValueAt(tr, at, side) ?? 0), 0);
  return [...times]
    .sort((a, b) => a - b)
    .flatMap((at): LimitPoint[] => {
      const after = total(at, "after");
      const before = at === from ? after : total(at, "before");
      return Math.abs(before - after) < 1e-6 ? [{ at, value: after }] : [{ at, value: before }, { at, value: after }];
    });
}

function drained(track: readonly LimitPoint[], from: number, to: number): number {
  let total = 0;
  for (let i = 1; i < track.length; i++) {
    const left = track[i - 1]!;
    const right = track[i]!;
    if (right.value >= left.value) continue;
    if (left.at === right.at) {
      if (left.at > from && left.at <= to) total += left.value - right.value;
      continue;
    }
    const overlap = Math.min(to, right.at) - Math.max(from, left.at);
    if (overlap > 0) total += ((left.value - right.value) * overlap) / (right.at - left.at);
  }
  return total;
}

export function forecastLimits(opts: {
  accounts: readonly ForecastAccount[];
  usage: readonly UsageSpan[];
  now: number;
  since: number;
  until: number;
  burnHours: number;
  factor?: number;
}): LimitForecast {
  const { accounts, usage, now, since, until, burnHours, factor = 1 } = opts;
  const reach = Math.min(since, now) - burnHours * HOUR;
  const past = accounts.map((acc) => accountTrack({ ...acc, now: { ...acc.now, at: now } }, usage, reach));
  const known = Math.max(...past.map(({ track }) => track[0]?.at ?? now), reach);
  const from = Math.min(now, Math.max(since, known));

  const rateAt = (at: number) => {
    const start = Math.max(known, at - burnHours * HOUR);
    if (at - start < HOUR / 4) return 0;
    return past.reduce((sum, { track }) => sum + drained(track, start, at), 0) / ((at - start) / HOUR);
  };
  const burnPerHour = rateAt(now);
  const rate = burnPerHour * factor;

  const state = accounts.map((acc) => ({
    left: clamp(acc.now.remaining),
    resetsAt: acc.now.resetsAt !== null && acc.now.resetsAt > now ? acc.now.resetsAt : null,
    periodMs: acc.periodMs,
    line: [{ at: now, value: clamp(acc.now.remaining) }] as LimitPoint[],
  }));
  const upcoming = state.flatMap(({ resetsAt }) => (resetsAt === null ? [] : [resetsAt]));
  let emptyAt: number | null = null;
  let nextReset: LimitForecast["nextReset"] = null;
  let at = now;

  for (let step = 0; step < MAX_STEPS && at < until; step++) {
    const spending = state.filter((a) => a.left > EMPTY).sort((a, b) => (a.resetsAt ?? Infinity) - (b.resetsAt ?? Infinity))[0];
    if (!spending && emptyAt === null && state.length > 0) emptyAt = at;
    const burning = spending && rate > 0 ? spending : undefined;
    if (burning && burning.resetsAt === null && burning.periodMs !== null && burning.left >= 100) {
      burning.resetsAt = at + burning.periodMs;
    }
    const reset = Math.min(...state.map(({ resetsAt }) => resetsAt ?? Infinity));
    const spent = burning ? at + (burning.left / rate) * HOUR : Infinity;
    const next = Math.min(until, reset, spent);
    for (const acc of state) {
      if (acc === burning) acc.left = next === spent ? 0 : Math.max(0, acc.left - (rate * (next - at)) / HOUR);
      acc.line.push({ at: next, value: acc.left });
      if (acc.resetsAt !== null && acc.resetsAt <= next) {
        const restores = 100 - acc.left;
        if (upcoming.includes(acc.resetsAt) && restores > EMPTY) {
          if (nextReset === null) nextReset = { at: next, restores };
          else if (nextReset.at === next) nextReset = { at: next, restores: nextReset.restores + restores };
        }
        acc.left = 100;
        acc.line.push({ at: next, value: 100 });
        acc.resetsAt = acc.periodMs === null ? null : acc.resetsAt + acc.periodMs;
      }
    }
    at = next;
  }

  return {
    capacity: accounts.length * 100,
    current: state.reduce((sum, { line }) => sum + line[0]!.value, 0),
    burnPerHour,
    history: sumTracks(
      past.map(({ track }) => track),
      from,
      now,
    ),
    measuredFrom: Math.max(from, ...past.map(({ measuredFrom }) => Math.min(now, measuredFrom))),
    projected: sumTracks(
      state.map(({ line }) => line),
      now,
      until,
    ),
    emptyAt,
    nextReset,
  };
}

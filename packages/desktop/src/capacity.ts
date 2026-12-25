import type { Methods, WorkerTarget, Sample } from "@saturn/protocol";

type Limits = Pick<WorkerTarget, "maxCpu" | "minFreeMiB" | "limit">;
export function resourceBlock(cpu: number | null, freeMiB: number | null, target: Limits) {
  if (target.maxCpu != null) {
    if (cpu == null) return "CPU unknown";
    if (cpu >= target.maxCpu) return "CPU at or above limit";
  }
  if (target.minFreeMiB) {
    if (freeMiB == null) return "Memory unknown";
    if (freeMiB < target.minFreeMiB) return "Below memory minimum";
  }
  return null;
}

export function capacityStatus(load: Methods["workers.capacity"]["result"], target: Limits) {
  const slots = (target.limit ?? 4) - load.active;
  if (slots <= 0) return "Active chat limit reached";
  return resourceBlock(load.cpu, load.freeMiB, target) ?? `${slots} open slot${slots === 1 ? "" : "s"}`;
}

export function freeMiB(s: Sample) {
  return Math.max(0, Math.floor((s.memTotal - s.memUsed) / 1024 ** 2));
}

export function historyPoints(samples: Sample[], from: number, interval: number, read: (s: Sample) => number) {
  return samples.flatMap((s, i) => {
    const point = { x: Math.max(s.at, from), y: read(s) };
    return i && s.at - samples[i - 1].at > interval * 1.6 ? [{ x: s.at - interval, y: null }, point] : [point];
  });
}

export type ChatCandidate = {
  id: string;
  load: Methods["workers.capacity"]["result"];
  limits: Limits;
  assignments: number;
};

// Keep the same pressure bands and utilization ordering as the Hub's worker scheduler.
function pressure({cpu, freeMiB}: ChatCandidate["load"]) {
  const memory = freeMiB == null ? 1 : freeMiB < 1024 ? 4 : freeMiB < 4096 ? 2 : 0;
  return Math.floor((cpu ?? 50) / 20) + memory;
}

export function selectChatHost(candidates: ChatCandidate[]) {
  const limit = (c: ChatCandidate) => c.limits.limit ?? 4;
  return candidates
    .filter(c => c.load.active < limit(c) && !resourceBlock(c.load.cpu, c.load.freeMiB, c.limits))
    .sort((a, b) => a.load.active * limit(b) - b.load.active * limit(a)
      || pressure(a.load) - pressure(b.load)
      || a.assignments * limit(b) - b.assignments * limit(a))[0];
}

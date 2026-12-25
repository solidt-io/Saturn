import { createSignal } from "solid-js";
import type { Project } from "@saturn/protocol";
import { agentsOf, callOn, connOf, machineOf, st, toast } from "./state.ts";
import { selectChatHost, type ChatCandidate } from "./capacity.ts";

interface Policy {
  alwaysOn: boolean;
  enabled: boolean;
  limit: number;
  maxCpu: number | null;
  minFreeMiB: number;
}
const defaults: Policy = { alwaysOn: false, enabled: true, limit: 4, maxCpu: null, minFreeMiB: 0 };
const key = (machine: string | null) => "saturn.placement." + JSON.stringify([
  st.hello?.machine, machine, machine ? st.machines[machine]?.url : null,
]);
const [version, invalidate] = createSignal(0);
export function placement(machine: string | null): Policy {
  version();
  try {
    return { ...defaults, ...JSON.parse(localStorage.getItem(key(machine)) ?? "{}") };
  } catch { return defaults; }
}
export function configurePlacement(machine: string | null, change: Partial<Policy>) {
  try {
    localStorage.setItem(key(machine), JSON.stringify({...placement(machine), ...change}));
    invalidate(n => n + 1);
  } catch { toast("Could not save chat placement settings.", "error"); }
}

const assignments = new Map<string, number>();
export function recordPlacement(id: string) {
  const host = key(machineOf(id));
  assignments.set(host, (assignments.get(host) ?? 0) + 1);
}

export async function chooseDestination(projects: Project[], agent: string, model: string, driver: string, base: string) {
  const probe = async (project: Project): Promise<ChatCandidate | null> => {
    const id = project.id;
    const machine = machineOf(id);
    const limits = placement(machine);
    const def = agentsOf(id).find(a => a.name === agent && a.chat === driver && a.installed !== false);
    if (!limits.enabled || connOf(id) !== "open" || !def || (model && def.models.length && !def.models.includes(model))) return null;
    const [initial, refs] = await Promise.all([
      callOn(machine, "workers.capacity", {}),
      callOn(machine, "projects.branches", {id}),
    ]);
    if (refs.default === undefined || !refs.branches.includes(base)) return null;
    // The daemon needs two CPU observations at least a second apart.
    let load = initial;
    if (limits.maxCpu != null && initial.cpu == null) {
      await new Promise(resolve => setTimeout(resolve, 1100));
      load = await callOn(machine, "workers.capacity", {});
    }
    return { id, load, limits, assignments: assignments.get(key(machine)) ?? 0 };
  };
  const candidates = await Promise.all(projects.map(async project => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      return await Promise.race([probe(project), new Promise<null>(resolve => {
        timer = setTimeout(() => resolve(null), 4000);
      })]);
    } catch { return null; }
    finally { clearTimeout(timer); }
  }));
  const best = selectChatHost(candidates.filter((c): c is ChatCandidate => !!c));
  if (!best) throw new Error("No eligible machine has capacity. Check the environment settings, agent, model and base branch, or choose a machine manually.");
  return best.id;
}

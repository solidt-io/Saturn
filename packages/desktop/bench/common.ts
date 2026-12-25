import { readFileSync, readdirSync, readlinkSync } from "node:fs";

export const quantile = (xs: number[], q: number) => [...xs].sort((a, b) => a - b)[Math.min(xs.length - 1, Math.floor(xs.length * q))];

export const frames = (xs: number[]) => ({ fps: 1000 / (xs.reduce((a, b) => a + b, 0) / xs.length), p50: quantile(xs, 0.5), p95: quantile(xs, 0.95), p99: quantile(xs, 0.99), max: Math.max(...xs) });

/** Graphics memory from the DRM driver, which PSS leaves out; one client can hold several descriptors. */
function gpuMemory(pid: number, clients: Set<string>): number {
  let kb = 0;
  for (const fd of readdirSync(`/proc/${pid}/fdinfo`)) {
    let info = "";
    try {
      info = readFileSync(`/proc/${pid}/fdinfo/${fd}`, "utf8");
    } catch {}
    const id = /^drm-client-id:\s+(\d+)/m.exec(info)?.[1];
    if (!id || clients.has(id)) continue;
    clients.add(id);
    for (const m of info.matchAll(/^drm-resident-(?:vram|gtt):\s+(\d+) KiB/gm)) kb += Number(m[1]);
  }
  return kb / 1024;
}

export function memory(root: number): Record<string, number> {
  const parents = new Map<number, number>();
  for (const d of readdirSync("/proc")) {
    if (!/^\d+$/.test(d)) continue;
    try {
      const stat = readFileSync(`/proc/${d}/stat`, "utf8");
      parents.set(Number(d), Number(stat.slice(stat.lastIndexOf(")") + 2).split(" ")[1]));
    } catch {}
  }
  const mine = (pid: number): boolean => pid === root || (parents.has(pid) && parents.get(pid)! > 1 && mine(parents.get(pid)!));
  const mb: Record<string, number> = { total: 0, gpu: 0 };
  const clients = new Set<string>();
  for (const pid of parents.keys()) {
    if (!mine(pid)) continue;
    try {
      const pss = Number(/^Pss:\s+(\d+)/m.exec(readFileSync(`/proc/${pid}/smaps_rollup`, "utf8"))![1]) / 1024;
      const exe = readlinkSync(`/proc/${pid}/exe`).split("/").pop()!;
      mb[exe] = (mb[exe] ?? 0) + pss;
      mb.total += pss;
      mb.gpu += gpuMemory(pid, clients);
    } catch {}
  }
  return mb;
}

export function transcript(n: number): string {
  const lines: string[] = [];
  for (let i = 0; i < n; i++) {
    const user = i % 2 === 0;
    const text = user
      ? `Can you look at step ${i} and tell me why the session list is reloaded when a machine reconnects?`
      : `The reload in step ${i} comes from **reconcile**, which runs once per connection.\n\n- It compares \`sessions.list\` with the store\n- It keeps rows that did not change\n- It drops tabs whose session is gone\n\n` +
        (i % 6 === 1 ? "```ts\nexport function keep(id: string): boolean {\n  const s = sessions.get(id);\n  return !!s && !s.archived;\n}\n```\n\n" : "") +
        "So the fix is to wait until every machine has answered before the tabs are restored.";
    lines.push(JSON.stringify(user
      ? { type: "user", uuid: `u${i}`, message: { role: "user", content: text } }
      : { type: "assistant", uuid: `a${i}`, message: { id: `m${i}`, role: "assistant", content: [{ type: "text", text }] } }));
  }
  return lines.join("\n") + "\n";
}

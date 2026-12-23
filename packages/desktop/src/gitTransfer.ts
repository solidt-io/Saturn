import type { GitSnapshot, TransferOps } from "@saturn/protocol";
import { callOn } from "./state.ts";

function rpc<K extends keyof TransferOps>(machine: string | null, op: K, args: TransferOps[K][0]) {
  return callOn(machine, "workspace.transfer", {op, ...args}) as Promise<TransferOps[K][1]>;
}

export interface Route {
  from: string | null;
  to: string | null;
  id: string;
  project: string;
  repo: string;
  branch: string;
}

export async function prepareSnapshot(route: Route) {
  const {from, to, id, project, repo, branch} = route;
  const have = await rpc(to, "have", {project, repo, branch});
  const snapshot = await rpc(from, "prepare", {id, have});
  return {route, snapshot};
}

export const release = (machine: string | null, token: string) => rpc(machine, "drop", {token}).catch(() => {});

export async function copySnapshot(route: Route, snapshot: GitSnapshot, progress: (n:number) => void) {
  const {from, to, project, repo} = route;
  const token = await rpc(to, "begin", {});
  try {
    let offset = 0;
    while (offset < snapshot.size) {
      const part = await rpc(from, "read", {token:snapshot.token, offset});
      if (!(part.size > 0 && offset + part.size <= snapshot.size)) throw new Error("Invalid Git transfer length.");
      await rpc(to, "append", {token, offset, data:part.data});
      offset += part.size;
      progress(Math.round(offset * 100 / snapshot.size));
    }
    await rpc(to, "import", {token, project, repo, tip:snapshot.tip});
  } finally { void release(to, token); }
}

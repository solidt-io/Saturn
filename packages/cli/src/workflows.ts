import type { RpcClient } from "./rpc.ts";

const USAGE = `usage: saturn workflow list|reload
       saturn workflow runs --session <id>
       saturn workflow preview-upgrade <package> --approve <hash> [--editable]
       saturn workflow get|cancel|resume <run-id>
       saturn workflow preview|run <workflow-id> --session <id> --prompt <text>
           [--request-id <id>] [--revision <n>] [--preview-id <hash>] [--worktree]
           [--test-run <id> [--failure-index <n>]]`;

export function workflowRequest(args: string[]): { method: string; params: Record<string, unknown> } {
  if (args.length === 1 && args[0] === "list") return { method: "workflows.list", params: {} };
  if (args.length === 1 && args[0] === "reload") return { method: "workflows.reload", params: {} };
  if (
    args.length >= 4 &&
    args[0] === "preview-upgrade" &&
    args[2] === "--approve" &&
    (args.length === 4 || (args.length === 5 && args[4] === "--editable"))
  ) {
    return {
      method: "workflows.previewUpgrade",
      params: { op: "upgrade", id: args[1], approval: args[3], editable: args.length === 5 },
    };
  }
  if (args.length === 2 && (args[0] === "get" || args[0] === "cancel" || args[0] === "resume")) {
    if (!args[1] || args[1].startsWith("-")) throw new Error(USAGE);
    const method = args[0] === "get" ? "workflows.get" : args[0] === "cancel" ? "workflows.cancel" : "workflows.resume";
    return { method, params: { runId: args[1] } };
  }
  if (args.length === 3 && args[0] === "runs" && args[1] === "--session" && args[2]) {
    return { method: "workflows.runs", params: { sessionId: args[2] } };
  }
  if (args.length >= 2 && (args[0] === "preview" || args[0] === "run")) {
    const params: Record<string, unknown> = { id: args[1] };
    for (let i = 2; i < args.length; i++) {
      const key = args[i]!;
      const name =
        key === "--session"
          ? "sessionId"
          : key === "--prompt"
            ? "prompt"
            : key === "--request-id"
              ? "requestId"
              : key === "--revision"
                ? "revision"
                : key === "--preview-id"
                  ? "previewId"
                  : key === "--test-run"
                    ? "testRunId"
                    : key === "--failure-index"
                      ? "failureIndex"
                      : key === "--worktree"
                        ? "worktree"
                        : null;
      if (!name) throw new Error(USAGE);
      if (name in params) throw new Error(USAGE);
      if (name === "worktree") {
        params.worktree = true;
        continue;
      }
      const raw = args[++i];
      if (!raw || !raw.trim()) throw new Error(USAGE);
      params[name] = name === "revision" || name === "failureIndex" ? Number(raw) : raw;
    }
    if (typeof params.sessionId !== "string" || typeof params.prompt !== "string") throw new Error(USAGE);
    return { method: args[0] === "run" ? "workflows.run" : "workflows.preview", params };
  }
  throw new Error(USAGE);
}

export async function workflowCommand(
  args: string[],
  client: RpcClient,
  out: { write(s: string): void },
): Promise<number> {
  const { method, params } = workflowRequest(args);
  const result = (await client.call(method, params)) as Record<string, unknown>;
  out.write(`${JSON.stringify(result, null, 2)}\n`);
  return method === "workflows.reload" && typeof result.error === "string" ? 1 : 0;
}

import type { RpcClient } from "./rpc.ts";

const USAGE = `usage: saturn mcp profile inspect --parent <session>
       saturn mcp profile set session|role|project <profile> --parent <session> [--revision <n>]
       saturn mcp profile reset session|role|project --parent <session> [--revision <n>]
       saturn mcp profile role <role> --parent <session> [--revision <n>]
       saturn mcp profile reset-role --parent <session> [--revision <n>]
       saturn mcp profile decide <approval-id> allow|deny --parent <session>`;

export function profileRequest(args: string[], parent: string): { method: string; params: Record<string, unknown> } {
  if (!parent.trim()) throw new Error(USAGE);
  let rest = args;
  let revision: number | undefined;
  if (args.length >= 2 && args[args.length - 2] === "--revision") {
    rest = args.slice(0, -2);
    revision = Number(args[args.length - 1]);
    if (!Number.isInteger(revision) || revision < 0) throw new Error(USAGE);
  }
  const params: Record<string, unknown> = { sessionId: parent };
  let method: string;
  if (rest.length === 1 && rest[0] === "inspect" && revision === undefined) {
    method = "mcp.inspect";
  } else if (
    rest.length >= 2 &&
    (rest[1] === "session" || rest[1] === "role" || rest[1] === "project") &&
    ((rest[0] === "reset" && rest.length === 2) || (rest[0] === "set" && rest.length === 3))
  ) {
    params.scope = rest[1];
    params.profile = rest[0] === "set" ? rest[2] : null;
    method = "mcp.configure";
  } else if ((rest[0] === "role" && rest.length === 2) || (rest[0] === "reset-role" && rest.length === 1)) {
    params.role = rest[0] === "role" ? rest[1] : null;
    method = "mcp.role";
  } else if (
    rest.length === 3 &&
    rest[0] === "decide" &&
    (rest[2] === "allow" || rest[2] === "deny") &&
    revision === undefined
  ) {
    params.id = rest[1];
    params.allow = rest[2] === "allow";
    method = "mcp.decide";
  } else {
    throw new Error(USAGE);
  }
  if (revision !== undefined) params.revision = revision;
  return { method, params };
}

export async function profileCommand(
  args: string[],
  parent: string,
  client: RpcClient,
  out: { write(s: string): void },
): Promise<number> {
  const { method, params } = profileRequest(args, parent);
  const result = await client.call(method, params);
  out.write(`${JSON.stringify(result, null, 2)}\n`);
  return 0;
}

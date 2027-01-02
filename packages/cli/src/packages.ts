import { createHash } from "node:crypto";
import { readFileSync, statSync } from "node:fs";
import type { RpcClient } from "./rpc.ts";

const HELP = `usage: saturn package new <id> [panel|storage|planner|component|workflow|mcp|provider]
       saturn package list|inspect <id>
       saturn package install|upgrade <id> [--editable] [--workspace ID] [--reconnect ID] [--approve HASH]
       saturn package enable|disable|pin|unpin|rollback|uninstall <id> [--approve HASH]
       saturn package profile standard|minimal [--approve HASH]
       saturn package run <id> <command> [--workspace ID] [--session ID] [--args JSON] [--revision N]
       saturn package storage list|backup <store>
       saturn package storage restore <store> <backup> <revision>
       saturn package storage export <store> <format> <version>
       saturn package storage transfer <source> <target> <format> <version> [--approve HASH]
       saturn package storage delete <store> [--backup ID] [--approve HASH]`;

function flags(value: Record<string, unknown>, rest: string[], allowed: string[]): void {
  for (let i = 0; i < rest.length; i++) {
    const flag = rest[i]!;
    if (!allowed.includes(flag)) throw new Error(HELP);
    const key =
      flag === "--session" ? "sessionId" : flag === "--approve" ? "approval" : flag === "--backup" ? "backupId" : flag.slice(2);
    if (key in value) throw new Error(HELP);
    if (key === "editable") {
      value.editable = true;
      continue;
    }
    const text = rest[++i];
    if (!text || text.startsWith("--")) throw new Error(HELP);
    if (key === "args") value.args = JSON.parse(text);
    else if (key === "revision") value.revision = Number(text);
    else value[key] = text;
  }
}

export function packageRequest(args: string[]): { method: string; params: Record<string, unknown> } {
  if (args.length === 1 && args[0] === "list") return { method: "packages.list", params: {} };
  if (args.length === 2 && args[0] === "inspect") return { method: "packages.inspect", params: { id: args[1] } };
  if (args.length === 2 && args[0] === "storage" && args[1] === "list") return { method: "storage.list", params: {} };
  if (args.length === 3 && args[0] === "storage" && args[1] === "backup") {
    return { method: "storage.backup", params: { id: args[2] } };
  }
  if (args.length === 5 && args[0] === "storage" && args[1] === "restore") {
    return { method: "storage.restore", params: { id: args[2], backupId: args[3], revision: Number(args[4]) } };
  }
  if (args.length === 5 && args[0] === "storage" && args[1] === "export") {
    return { method: "storage.export", params: { id: args[2], format: args[3], version: Number(args[4]) } };
  }
  if (args.length >= 6 && args[0] === "storage" && args[1] === "transfer") {
    const params: Record<string, unknown> = {
      id: args[3],
      sourceId: args[2],
      format: args[4],
      version: Number(args[5]),
    };
    flags(params, args.slice(6), ["--approve"]);
    return { method: "storage.previewImport", params };
  }
  if (args.length >= 3 && args[0] === "storage" && args[1] === "delete") {
    const params: Record<string, unknown> = { id: args[2] };
    flags(params, args.slice(3), ["--backup", "--approve"]);
    return { method: "storage.previewDelete", params };
  }
  if (args.length >= 3 && args[0] === "run") {
    const params: Record<string, unknown> = { id: args[1], command: args[2] };
    flags(params, args.slice(3), ["--session", "--workspace", "--args", "--revision"]);
    return { method: "packages.run", params };
  }
  if (
    args.length >= 2 &&
    ["install", "enable", "disable", "upgrade", "rollback", "pin", "unpin", "uninstall", "profile"].includes(args[0]!)
  ) {
    const params: Record<string, unknown> =
      args[0] === "profile" ? { profile: args[1], op: args[0] } : { id: args[1], op: args[0] };
    flags(params, args.slice(2), ["--workspace", "--editable", "--reconnect", "--approve"]);
    return { method: typeof params.approval === "string" ? "packages.apply" : "packages.preview", params };
  }
  throw new Error(HELP);
}

export async function packageCommand(
  args: string[],
  client: RpcClient,
  out: { write(s: string): void },
): Promise<number> {
  const { method, params } = packageRequest(args);
  let result: unknown;
  if (method === "storage.previewDelete" || method === "storage.previewImport") {
    const approval = params.approval;
    delete params.approval;
    const preview = await client.call(method, params);
    const checksum = createHash("sha256").update(JSON.stringify(preview)).digest("hex");
    if (typeof approval === "string") {
      if (approval !== checksum) throw new Error("Storage changed. Review the current deletion preview.");
      if (method === "storage.previewDelete") result = await client.call("storage.delete", { confirmation: preview });
      else {
        params.confirmation = preview;
        result = await client.call("storage.import", params);
      }
    } else {
      result = { preview, approval: checksum };
    }
  } else {
    result = await client.call(method, params);
  }
  out.write(`${JSON.stringify(result, null, 2)}\n`);
  return 0;
}

const PROVIDER_USAGE = "usage: saturn provider list [--refresh] | check <id> [--cases FILE]";

export async function providerCommand(
  args: string[],
  client: RpcClient,
  out: { write(s: string): void },
): Promise<number> {
  let method: string;
  let params: Record<string, unknown>;
  if (args[0] === "list") {
    if (args.length !== 1 && !(args.length === 2 && args[1] === "--refresh")) throw new Error(PROVIDER_USAGE);
    method = "agents.list";
    params = { refresh: args.length === 2 };
  } else if (args[0] === "check" && args[1]) {
    params = { id: args[1] };
    if (args.length === 2) {
      method = "packages.checkProvider";
    } else if (args.length === 4 && args[2] === "--cases") {
      const file = args[3]!;
      const st = statSync(file);
      if (!st.isFile()) throw new Error("Expected a JSON file");
      const data = readFileSync(file);
      if (data.length > 65536) throw new Error("Provider cases exceed 64 KiB");
      const cases = JSON.parse(data.toString("utf8"));
      if (!Array.isArray(cases) || cases.length === 0) throw new Error("Expected a non-empty array of provider cases");
      params.cases = cases;
      method = "packages.checkProvider";
    } else {
      throw new Error(PROVIDER_USAGE);
    }
  } else {
    throw new Error(PROVIDER_USAGE);
  }
  const result = await client.call(method, params);
  out.write(`${JSON.stringify(result, null, 2)}\n`);
  return 0;
}

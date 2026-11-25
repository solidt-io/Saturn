import { createInterface } from "node:readline";
import type { Readable, Writable } from "node:stream";
import type { SaturnClient } from "@saturn/protocol/client";
import type { Task } from "@saturn/protocol";

const VERSIONS = ["2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_WAIT = 3000;

type Json = Record<string, unknown>;

interface Tool {
  name: string;
  description: string;
  inputSchema: Json;
  run(args: Json): Promise<string>;
}

export function taskText(t: Task): string {
  const head = `Task ${t.id} (${[t.agent, t.model].filter(Boolean).join(" ")}, "${t.title}"): ${t.status}`;
  if (t.status === "waiting") return `${head}. It waits for the user to approve: ${t.waitingFor.join("; ")}. The user is shown this in Saturn. Call wait again later.`;
  if (t.status === "running") return `${head}. Call wait again to keep waiting.`;
  return t.result ? `${head}\n\n${t.result}` : head;
}

const str = (v: unknown): string => (typeof v === "string" ? v : "");

/**
 * An MCP server over stdio that lets an agent hand work to other agents through saturnd. Each task is a chat session
 * of its own, which the user sees as a card in the chat of the session that started it.
 */
export function serveMcp(c: SaturnClient, parent: string, input: Readable = process.stdin, output: Writable = process.stdout): Promise<void> {
  const send = (m: Json): void => void output.write(JSON.stringify({ jsonrpc: "2.0", ...m }) + "\n");
  const tasks = async (): Promise<string> => {
    const list = await c.call("tasks.list", { parent });
    return list.length ? list.map(taskText).join("\n\n---\n\n") : "No tasks yet.";
  };

  const tools = async (): Promise<Tool[]> => {
    const agents = (await c.call("agents.list", {})).filter((a) => a.chat && a.installed !== false);
    const names = agents.map((a) => a.name);
    const listing = agents.map((a) => `${a.name}${a.models.length ? ` (models: ${a.models.join(", ")})` : ""}`).join("; ");
    const task = { type: "string", description: "The task id that delegate returned." };
    return [
      {
        name: "delegate",
        description:
          "Start another coding agent on a task in this project. It works in the background in a conversation of its own, which the user sees as a card in this chat. " +
          `Returns a task id at once; call wait with it to get the agent's answer. Write the prompt as a full brief: the agent sees nothing of this conversation. Agents: ${listing || "none installed"}.`,
        inputSchema: {
          type: "object",
          properties: {
            agent: { type: "string", enum: names, description: "Which agent does the work." },
            prompt: { type: "string", description: "The whole task: goal, context, files, and what to report back." },
            model: { type: "string", description: "A model of that agent. Leave out for its default." },
            title: { type: "string", description: "A short title for the card." },
            branch: { type: "string", description: "Work on this branch in a git worktree of its own. Leave out to share this session's folder." },
          },
          required: ["agent", "prompt"],
        },
        run: async (a) => {
          const t = await c.call("tasks.start", { parent, agent: str(a.agent), prompt: str(a.prompt), model: str(a.model) || undefined, title: str(a.title) || undefined, branch: str(a.branch) || undefined });
          // The chat card looks for this phrase (TASK_STARTED).
          return `Started task ${t.id} with ${t.agent}. Call wait with task "${t.id}" for its answer.`;
        },
      },
      {
        name: "wait",
        description: "Wait for a task to finish and return the agent's answer. Returns early if the task needs the user to approve something.",
        inputSchema: {
          type: "object",
          properties: { task, timeout_seconds: { type: "number", description: `How long to wait, at most ${MAX_WAIT}. Default 600.` } },
          required: ["task"],
        },
        run: async (a) => {
          const wait = Math.min(MAX_WAIT, Math.max(1, Number(a.timeout_seconds) || 600));
          return taskText(await c.call("tasks.get", { id: str(a.task), wait }));
        },
      },
      {
        name: "status",
        description: "Show where a task is without waiting, or every task this conversation started when no task is given.",
        inputSchema: { type: "object", properties: { task } },
        run: async (a) => (str(a.task) ? taskText(await c.call("tasks.get", { id: str(a.task) })) : tasks()),
      },
      {
        name: "send",
        description: "Send a follow-up message to a task's agent, for instance to answer its question or ask for changes. Call wait afterwards.",
        inputSchema: { type: "object", properties: { task, message: { type: "string" } }, required: ["task", "message"] },
        run: async (a) => {
          const t = await c.call("tasks.send", { id: str(a.task), text: str(a.message) });
          return `Sent to task ${t.id}. Call wait for the answer.`;
        },
      },
      {
        name: "stop",
        description: "Stop a task's agent. Its conversation is kept, so the user can still read it.",
        inputSchema: { type: "object", properties: { task }, required: ["task"] },
        run: async (a) => taskText(await c.call("tasks.stop", { id: str(a.task) })),
      },
    ];
  };

  const handle = async (m: Json): Promise<void> => {
    const id = m.id;
    const params = (m.params ?? {}) as Json;
    if (id === undefined || id === null) return;
    try {
      switch (m.method) {
        case "initialize": {
          const asked = str(params.protocolVersion);
          send({
            id,
            result: {
              protocolVersion: VERSIONS.includes(asked) ? asked : VERSIONS[0],
              capabilities: { tools: {} },
              serverInfo: { name: "saturn", version: "0.1.0" },
              instructions: "Saturn runs other coding agents as background tasks: delegate starts one, wait returns its answer.",
            },
          });
          return;
        }
        case "ping":
          send({ id, result: {} });
          return;
        case "tools/list":
          send({ id, result: { tools: (await tools()).map(({ run: _, ...t }) => t) } });
          return;
        case "tools/call": {
          const tool = (await tools()).find((t) => t.name === params.name);
          if (!tool) {
            send({ id, error: { code: -32602, message: `unknown tool ${str(params.name)}` } });
            return;
          }
          try {
            send({ id, result: { content: [{ type: "text", text: await tool.run((params.arguments ?? {}) as Json) }] } });
          } catch (e) {
            send({ id, result: { content: [{ type: "text", text: (e as Error).message }], isError: true } });
          }
          return;
        }
        default:
          send({ id, error: { code: -32601, message: `method not found: ${str(m.method)}` } });
      }
    } catch (e) {
      send({ id, error: { code: -32603, message: (e as Error).message } });
    }
  };

  return new Promise((resolve) => {
    const rl = createInterface({ input });
    rl.on("line", (line) => {
      if (!line.trim()) return;
      try {
        void handle(JSON.parse(line) as Json);
      } catch {
        send({ id: null, error: { code: -32700, message: "parse error" } });
      }
    });
    rl.on("close", () => resolve());
  });
}

import { pushFixture } from "./pushFixture.ts";
import { afterAll, beforeAll, describe, expect, it } from "bun:test";
import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createInterface } from "node:readline";
import { Readable } from "node:stream";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { SaturnClient } from "@saturn/protocol/client";
import { delegatedTask } from "@saturn/protocol";
import type { ChatApproval, ChatItem, ChatState, ForgeState, Project, TestRun } from "@saturn/protocol";
import { readToken, saturn, spawnDaemon } from "./saturnd.ts";

import { useTestSockets } from "./sockets.ts";

useTestSockets();

const root = mkdtempSync(join(tmpdir(), "saturn-it-"));
const repo = join(root, "demo");
const home = join(root, "home");
const config = join(home, "config");
const fake = join(import.meta.dirname, "fake-claude.mjs");
const fakeAcp = join(import.meta.dirname, "fake-acp.mjs");
const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
let daemon: { port: number; close(): Promise<void> };
let client: SaturnClient;
let project: Project;

const hasDocker = (() => {
  try {
    execFileSync("docker", ["compose", "version"], { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
})();

/** `saturn mcp --parent <id>` over stdio, the MCP server chats get. */
function mcpServer(parent: string) {
  const proc = Bun.spawn([saturn, "mcp", "--parent", parent], {
    env: { ...process.env, SATURN_URL: `ws://127.0.0.1:${daemon.port}` },
    stdin: "pipe",
    stdout: "pipe",
  });
  const lines = createInterface({ input: Readable.fromWeb(proc.stdout as never) })[Symbol.asyncIterator]();
  let n = 0;
  const rpc = async (method: string, params: object = {}): Promise<Record<string, any>> => {
    proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: ++n, method, params }) + "\n");
    return JSON.parse((await lines.next()).value as string);
  };
  const tool = async (name: string, args: object): Promise<Record<string, any>> => (await rpc("tools/call", { name, arguments: args })).result;
  const close = async (): Promise<void> => {
    proc.stdin.end();
    await proc.exited;
  };
  return { rpc, tool, close };
}

function sh(cwd: string, ...args: string[]): void {
  execFileSync("git", args, { cwd, stdio: "ignore" });
}

beforeAll(async () => {
  process.env.SATURN_HOME = home;
  process.env.CLAUDE_CONFIG_DIR = join(root, "claude");
  // Set before the daemon starts: a saturnd binary only sees the env it was started with.
  process.env.SATURN_IT_FORGE = "secret";
  mkdirSync(config, { recursive: true });
  writeFileSync(
    join(config, "config.toml"),
    `[daemon]\nshell = "/bin/sh"\nname = "it"\n\n[agents.echo]\nrun = "echo agent: {prompt}"\n\n[agents.claude]\nrun = "${fake} --model {model} {prompt}"\nchat = "claude"\n\n[agents.fake]\nrun = "${fake} --model {model} {prompt}"\nchat = "claude"\n\n[agents.acpfake]\nrun = "${fakeAcp} {prompt}"\nchat = "acp"\nacp = "${fakeAcp} --acp"\nresume = "${fakeAcp} --resume {ref}"\nmodels = ["m1", "m2"]\n\n[agents.acpimg]\nrun = "${fakeAcp} {prompt}"\nchat = "acp"\nacp = "${fakeAcp} --acp --images"\nresume = "${fakeAcp} --resume {ref}"\n\n[settle]\nrun = "head -c 33"\n\n[update]\nrepo = "${repo}"\nagents = false\n`,
  );

  mkdirSync(join(repo, "src"), { recursive: true });
  writeFileSync(join(repo, "src/a.js"), "export const x = 1;\n");
  writeFileSync(
    join(repo, "saturn.toml"),
    `setup = ["touch .setup-ran"]\n\n[commands]\nhello = "echo hello"\n\n[tests.unit]\nrun = "echo 'src/a.js:1: boom'; echo 'Tests:       1 failed, 2 passed, 3 total'; exit 1"\n`,
  );
  writeFileSync(join(repo, ".gitignore"), ".setup-ran\n");
  sh(repo, "init", "-q", "-b", "main");
  sh(repo, "add", "-A");
  sh(repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init");

  daemon = await spawnDaemon();
  client = new SaturnClient(`ws://127.0.0.1:${daemon.port}`, readToken(home), false);
  await client.connect();
  project = await client.call("projects.add", { paths: [repo], name: "demo" });
});

afterAll(async () => {
  client?.close();
  await daemon?.close();
  rmSync(root, { recursive: true, force: true });
});

describe("saturnd", () => {
  it("rejects a wrong token", async () => {
    const bad = new SaturnClient(`ws://127.0.0.1:${daemon.port}`, "nope", false);
    await expect(bad.connect()).rejects.toThrow();
    bad.close();
  });

  it("previews tracked and untracked workspace changes without staging them", async () => {
    const {id} = await client.call("sessions.create",{projectId:project.id,kind:"shell"});
    const path = "src/a.js";
    const original = readFileSync(join(repo,path));
    const extra = "src/new [1].js";
    try {
      writeFileSync(join(repo,path),"export const x = 2;\n");
      writeFileSync(join(repo,extra),"new\n");
      const changes = await client.call("sessions.changes",{id});
      expect(changes).toMatchObject({total:2,files:[{path,added:1,removed:1},{path:extra,newFile:true}]});
      expect(await client.call("sessions.changes",{id,path})).toContain("-export const x = 1;\n+export const x = 2;");
      expect(await client.call("sessions.changes",{id,path:extra})).toBe("+new\n");
      expect(await client.call("sessions.changes",{id,path:"src/*"}).catch(()=>null)).toBeNull();
      sh(repo,"diff","--cached","--exit-code");
    } finally {
      writeFileSync(join(repo,path),original);
      rmSync(join(repo,extra),{force:true});
      await client.call("sessions.archive",{id,archived:true});
    }
  });

  it("keeps agent edits when the editor has a stale revision", async () => {
    const session = await client.call("sessions.create", { projectId: project.id, kind: "shell" });
    const target = {sessionId: session.id, path: "editor.txt"};
    const path = join(repo, target.path);
    try {
      writeFileSync(path, "old");
      const {revision} = await client.call("editor.read", target);
      writeFileSync(path, "agent");
      expect(await client.call("editor.search",{sessionId:session.id,query:"AGENT"})).toContainEqual({path:"editor.txt",line:1,text:"agent"});
      expect(await client.call("editor.search",{sessionId:session.id,query:"export const"})).toContainEqual({path:"src/a.js",line:1,text:"export const x = 1;"});
      await expect(client.call("editor.save", {...target, revision, text:"mine"})).rejects.toThrow("changed on disk");
      expect(readFileSync(path, "utf8")).toBe("agent");
      await expect(client.call("editor.read", {...target,path:join(config,"config.toml")})).rejects.toThrow("working directory");
    } finally {
      rmSync(path, {force:true});
      await client.call("sessions.kill", {id:session.id});
    }
  });

  it("answers hello", async () => {
    const h = await client.call("hello", {});
    expect(h.machine).toBe("it");
  });

  it("reports pressure without disclosing command lines or process identifiers",async()=>{
    const {machine}=await client.call("usage.get",{refresh:false});
    expect(machine.pressure).toBeDefined();
    const pressure=machine.pressure!;
    for(const flag of [pressure.memory,pressure.cpu,pressure.io,pressure.disk])expect(typeof flag).toBe("boolean");
    expect(pressure.threads.length).toBeLessThanOrEqual(3);
    for(const row of pressure.threads)expect(Object.keys(row).sort()).toEqual(["cpu","rss","sessionId"]);
  });

  it("looks up what an update channel points at, without installing it", async () => {
    sh(repo, "tag", "-f", "nightly");
    const head = execFileSync("git", ["rev-parse", "HEAD"], { cwd: repo }).toString().trim();
    const s = await client.call("update.status", { check: true });
    expect(s.channel).toBe("nightly");
    expect(s.latest?.commit).toBe(head);
    expect(s.error).toBeNull();
    // A saturnd started from a checkout is no installed build, so it has nothing to update.
    expect(s.current).toBeNull();
    expect(s.available).toBe(false);
    expect(s.agents).toEqual([]);

    const pr = await client.call("update.status", { channel: "pr:7" });
    expect(pr.channel).toBe("pr:7");
    expect(pr.latest).toBeNull();
    expect(pr.error).toContain("refs/pull/7/head");
    expect(readFileSync(join(config, "config.toml"), "utf8")).toContain('channel = "pr:7"');
    expect(client.call("update.status", { channel: "--upload-pack=x" })).rejects.toThrow("Not a branch name");
    expect((await client.call("update.status", { channel: "main" })).latest?.commit).toBe(head);
  });

  it("hands out the pairing link the phone scans", async () => {
    const p = await client.call("pair.link", {});
    expect(p.url).toBe(`ws://127.0.0.1:${daemon.port}`);
    expect(p.localOnly).toBe(true);
    expect(p.link).toBe(`saturn://pair?url=${encodeURIComponent(p.url)}&token=${encodeURIComponent(readToken(home))}`);
    expect(p.svg).toStartWith("<?xml");
  });

  it("runs a shell and streams output to attached clients", async () => {
    const s = await client.call("sessions.create", { projectId: project.id, kind: "shell" });
    expect(s.cwd).toBe(repo);
    let out = "";
    const seen = new Promise<void>((resolve) => {
      client.on("pty.data", ({ id, data }) => {
        if (id !== s.id) return;
        out += data;
        if (out.includes("sum=42")) resolve();
      });
    });
    await client.call("pty.attach", { id: s.id, cols: 80, rows: 24 });
    await client.call("pty.input", { id: s.id, data: "echo sum=$((40+2))\n" });
    await seen;
    await client.call("sessions.kill", { id: s.id });
  });

  it("starts an agent with the prompt as one argument", async () => {
    const s = await client.call("compose.start", { projectId: project.id, agent: "echo", model: "", prompt: `fix "it"; now` });
    expect(s.kind).toBe("agent");
    expect(s.title).toContain("fix");
    await new Promise((r) => setTimeout(r, 400));
    const { scrollback } = await client.call("pty.attach", { id: s.id, cols: 80, rows: 24 });
    expect(scrollback).toContain(`agent: fix "it"; now`);
  });

  it("streams files larger than one websocket message and rejects incomplete uploads", async () => {
    const data = process.env.SATURN_TEST_FILE ? readFileSync(process.env.SATURN_TEST_FILE) : Buffer.alloc(17 * 1024 ** 2 + 19, 53);
    const files = [{ name: "recording.mp4", size: data.length }];
    const request = { projectId: project.id, agent: "echo", model: "", prompt: "" };
    const partial = await client.call("upload.begin", { files });
    await expect(client.call("compose.start", { ...request, upload: partial })).rejects.toThrow("incomplete");
    const upload = await client.call("upload.begin", { files });
    const size = 2 * 1024 ** 2;
    for (let offset = 0; offset < data.length; offset += size) {
      await client.call("upload.chunk", { upload, index: 0, offset, data: data.subarray(offset, offset + size).toString("base64") });
    }
    const s = await client.call("compose.start", { ...request, upload });
    expect(s.title).toBe("recording.mp4");
    await Bun.sleep(400);
    const { scrollback } = await client.call("pty.attach", { id: s.id, cols: 400, rows: 24 });
    const path = scrollback.match(/- file: (\S+)/)?.[1] ?? "";
    expect(readFileSync(path).equals(data)).toBe(true);
    await client.call("sessions.kill", { id: s.id });
  }, 60000);

  it("puts attached files in the session's tmp folder and gives the agent their paths", async () => {
    const data = Buffer.from("hello file").toString("base64");
    const s = await client.call("compose.start", { projectId: project.id, agent: "echo", model: "", prompt: "", files: [{ name: "notes.txt", data }] });
    expect(s.title).toBe("notes.txt");
    await new Promise((r) => setTimeout(r, 400));
    const { scrollback } = await client.call("pty.attach", { id: s.id, cols: 400, rows: 24 });
    const path = scrollback.match(/- file: (\S+)/)?.[1] ?? "";
    expect(path).toEndWith(`tmp/${s.id}/files/notes.txt`);
    expect(readFileSync(path, "utf8")).toBe("hello file");
    await client.call("sessions.kill", { id: s.id });
    const big = Buffer.alloc(10 * 1024 * 1024 + 1).toString("base64");
    // On a connection of its own: Bun's WebSocket client sometimes drops the connection after sending a message this big.
    const upload = new SaturnClient(`ws://127.0.0.1:${daemon.port}`, readToken(home), false);
    await upload.connect();
    await expect(upload.call("compose.start", { projectId: project.id, agent: "echo", model: "", prompt: "x", files: [{ name: "big.bin", data: big }] })).rejects.toThrow(/limit is 10 MB/);
    upload.close();
  }, 30000);

  it("resumes a limited night chat twice and consumes a single retry once", async () => {
    const { Database } = await import("bun:sqlite");
    const db = new Database(join(home, "state", "saturn.db"), {readwrite:true, create:false});
    db.run("pragma busy_timeout = 5000");
    const ids: string[] = [];
    async function untilReady(id: string) {
      for (let i=0; i<400; i++) {
        const c = await client.call("chat.get", {id});
        if (c.ready && !c.busy && c.items.at(-1)?.kind === "assistant") return c;
        await Bun.sleep(100);
      }
      throw Error("Session did not resume");
    }
    async function limit(id: string) {
      await client.call("chat.send", {id, text:"simulate quota"});
      for (let i=0; i<100 && !(await client.call("chat.limited", {})).includes(id); i++) await Bun.sleep(50);
      // Advance the stored deadline in the isolated daemon, leaving the real scheduler in charge.
      const change = db.query("update kv set value=json_set(value,'$.reset',0) where key=?").run("limited:"+id);
      expect(change.changes).toBe(1);
    }
    try {
      for (const mode of ["night", "once"] as const) {
        const {id} = await client.call("compose.start", {projectId:project.id, agent:"fake", model:"", view:"chat", prompt:"start"});
        ids.push(id);
        await untilReady(id);
        await client.call("chat.resume", {id,mode});
        await limit(id);
      }
      for (const id of ids) {
        const c = await untilReady(id);
        expect(c.items.at(-1)).toMatchObject({text:expect.stringContaining("Continue the interrupted task")});
      }
      expect((await client.call("chat.resume",{id:ids[1]})).mode).toBe("off");
      await limit(ids[0]);
      const c = await untilReady(ids[0]);
      expect(c.items.filter(it=>it.kind==="user" && it.text.startsWith("Continue the interrupted task"))).toHaveLength(2);
      expect((await client.call("chat.resume",{id:ids[0]})).mode).toBe("night");
    } finally {
      db.close();
      for (const id of ids) await client.call("sessions.kill",{id});
    }
  }, 90000);

  it("uploads into an existing read-only chat and stores resume preferences", async () => {
    let id = "";
    const idle = () => new Promise<void>(resolve => client.on("chat.status", e => {
      if (e.sessionId === id && !e.busy) resolve();
    }));
    const first = idle();
    const s = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "hello", view: "chat", access: "readonly" });
    id = s.id;
    await first;
    expect(s.access).toBe("readonly");
    expect(await client.call("chat.resume", {id})).toEqual({mode:"off", retryAt:null});
    await client.call("chat.resume", {id, mode:"night"});
    expect((await client.call("chat.resume", {id})).mode).toBe("night");
    await client.call("chat.resume", {id, mode:"off"});
    const stopped = idle();
    await client.call("chat.send", {id, text:"simulate quota"});
    await stopped;
    expect(await client.call("chat.limited", {})).toContain(id);
    expect((await client.call("chat.resume", {id})).retryAt).toBeGreaterThan(Date.now());
    const bytes = Buffer.alloc(17 * 1024 ** 2 + 5, 65);
    const upload = await client.call("upload.begin", {files:[{name:"notes.zip",size:bytes.length}]});
    const size = 2 * 1024 ** 2;
    for (let offset = 0; offset < bytes.length; offset += size) {
      await client.call("upload.chunk", {upload,index:0,offset,data:bytes.subarray(offset, offset+size).toString("base64")});
    }
    const second = idle();
    await client.call("chat.send", {id, text:"", upload});
    await second;
    const item = (await client.call("chat.get", {id})).items.at(-1);
    const path = item?.kind === "assistant" ? item.text.split("Attached file: ").at(-1)! : "";
    expect(await client.call("chat.limited", {})).not.toContain(id);
    expect(path).toContain("/"+id+"/files/");
    expect(readFileSync(path).equals(bytes)).toBe(true);
    await client.call("sessions.kill", {id});
  }, 30000);

  it("chats with an agent, asks before tools, and switches to its CLI and back", async () => {
    let chat: ChatState | null = null;
    let deltas = "";
    const idle = (sid: () => string | undefined) =>
      new Promise<void>((resolve) => client.on("chat.status", (e) => e.sessionId === sid() && !e.busy && resolve()));
    let sid: string | undefined;
    client.on("chat.delta", (e) => {
      if (e.sessionId === sid) deltas += e.text;
    });
    const first = idle(() => sid);
    const s = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "hello", view: "chat" });
    sid = s.id;
    expect(s).toMatchObject({ view: "chat", driver: "claude", status: "running" });
    await first;
    chat = await client.call("chat.get", { id: s.id });
    expect(chat.items.map((i) => [i.kind, "text" in i ? i.text : ""])).toEqual([
      ["user", "hello"],
      ["assistant", "echo: hello"],
    ]);
    expect(deltas).toBe("echo: hello");
    expect((await client.call("sessions.list", {})).find((x) => x.id === s.id)).toMatchObject({ model: "m", modelLabel: "Opus 5.5 · medium effort" });

    const asked = new Promise<string>((resolve) => client.on("chat.status", (e) => e.sessionId === sid && e.approvals[0] && resolve(e.approvals[0].id)));
    const second = idle(() => sid);
    await client.call("chat.send", { id: s.id, text: "use a tool" });
    const approval = await asked;
    expect((await client.call("chat.statuses", {})).find((x) => x.sessionId === sid)).toMatchObject({ busy: true, approvals: [{ id: approval }] });
    await client.call("chat.approve", { id: s.id, approval, decision: "allow" });
    await second;
    expect((await client.call("chat.statuses", {})).some((x) => x.sessionId === sid)).toBe(false);
    chat = await client.call("chat.get", { id: s.id });
    expect(chat.items.at(-1)).toMatchObject({ kind: "assistant", text: "ran it" });

    const ref = (await client.call("sessions.list", {})).find((x) => x.id === s.id)!.ref!;
    expect(ref).toMatch(/^[0-9a-f-]{36}$/);
    const term = await client.call("sessions.view", { id: s.id, view: "terminal" });
    expect(term.command.join(" ")).toContain(`--resume ${ref}`);
    let out = "";
    for (let i = 0; i < 40 && !out.includes("resumed=true"); i++) {
      await new Promise((r) => setTimeout(r, 100));
      out = (await client.call("pty.attach", { id: s.id, cols: 80, rows: 24 })).scrollback;
    }
    expect(out).toContain(`fake cli on ${ref} resumed=true`);
    await expect(client.call("chat.send", { id: s.id, text: "x" })).rejects.toThrow(/terminal/);

    await client.call("sessions.view", { id: s.id, view: "chat" });
    chat = await client.call("chat.get", { id: s.id });
    expect(chat.items.map((i) => ("text" in i ? i.text : i.kind))).toEqual(["hello", "echo: hello", "use a tool", "ran it"]);
  });

  it("asks the user the agent's questions and keeps secret answers out of the chat", async () => {
    let sid: string | undefined;
    const idle = () => new Promise<void>((resolve) => client.on("chat.status", (e) => e.sessionId === sid && !e.busy && resolve()));
    const first = idle();
    const s = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "hello", view: "chat" });
    sid = s.id;
    await first;
    const asked = new Promise<ChatApproval>((resolve) => client.on("chat.status", (e) => e.sessionId === sid && e.approvals[0] && resolve(e.approvals[0])));
    const done = idle();
    await client.call("chat.send", { id: s.id, text: "ask me a question" });
    const a = await asked;
    expect(a.title).toBe("Which color?");
    expect(a.questions).toEqual([
      { id: "0", header: "Color", question: "Which color?", options: [{ label: "Red", description: "warm" }, { label: "Blue", description: "cold" }], multi: false, other: true, secret: false },
      { id: "1", header: "Token", question: "Your GitHub token?", options: [], multi: false, other: true, secret: true },
    ]);
    await client.call("chat.answer", { id: s.id, approval: a.id, answers: { "0": ["Blue"], "1": ["ghp_s3cret"] }, secret: ["1"] });
    await done;
    const chat = await client.call("chat.get", { id: s.id });
    expect(chat.approvals).toEqual([]);
    const shown = JSON.stringify(chat.items);
    expect(shown).not.toContain("ghp_s3cret");
    expect(chat.items.at(-1)).toMatchObject({ kind: "assistant", text: 'answered "Which color?"="Blue", "Your GitHub token?"="••••••"' });
    expect(chat.items.find((i) => i.kind === "tool")).toMatchObject({ name: "AskUserQuestion", output: expect.stringContaining('"Your GitHub token?"="••••••"') });

    const again = new Promise<string>((resolve) => client.on("chat.status", (e) => e.sessionId === sid && e.approvals[0] && resolve(e.approvals[0].id)));
    const skipped = idle();
    await client.call("chat.send", { id: s.id, text: "another question" });
    await client.call("chat.approve", { id: s.id, approval: await again, decision: "deny" });
    await skipped;
    expect((await client.call("chat.get", { id: s.id })).items.at(-1)).toMatchObject({ kind: "assistant", text: "skipped" });
  });

  it("rejects malformed or oversized microphone audio before starting inference", async () => {
    await expect(client.call("voice.transcribe", { data: "AAAA" })).rejects.toThrow("Invalid 16 kHz");
    await expect(client.call("voice.transcribe", { data: "A".repeat(2560004) })).rejects.toThrow("one minute");
  });

  it("pushes encrypted notifications when a chat waits on you and when it is done", async () => {
    const { server, got, next, b64, uaPub, secret } = await pushFixture();
    const { key } = await client.call("push.key", {});
    expect(key).toMatch(/^[A-Za-z0-9_-]{87}$/);
    const endpoint = `http://127.0.0.1:${server.port}/up1`;
    await expect(client.call("push.register", { endpoint, p256dh: "nope", auth: b64(secret), name: "phone" })).rejects.toThrow();
    await client.call("push.register", { endpoint, p256dh: b64(uaPub), auth: b64(secret), name: "phone" });
    await client.call("push.test", { endpoint });
    expect(got[0].auth).toMatch(new RegExp(`^vapid t=[\\w-]+\\.[\\w-]+\\.[\\w-]+, k=${key}$`));
    expect(await next()).toMatchObject({ kind: "test", title: "Saturn" });

    let sid: string | undefined;
    const idle = new Promise<void>((resolve) => client.on("chat.status", (e) => e.sessionId === sid && !e.busy && resolve()));
    const s = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "hello", view: "chat" });
    sid = s.id;
    await idle;
    expect(await next()).toEqual({ kind: "done", session: s.id, title: s.title, body: "echo: hello" });
    const asked = new Promise<string>((resolve) => client.on("chat.status", (e) => e.sessionId === sid && e.approvals[0] && resolve(e.approvals[0].id)));
    await client.call("chat.send", { id: s.id, text: "use a tool" });
    const approval = await asked;
    expect(await next()).toMatchObject({ kind: "approval", session: s.id, body: expect.stringContaining("Waiting for you.") });
    await client.call("chat.approve", { id: s.id, approval, decision: "allow" });
    expect(await next()).toMatchObject({ kind: "dismiss", session: s.id });
    expect(await next()).toMatchObject({ kind: "done", session: s.id, body: "ran it" });

    await client.call("push.register", {endpoint,p256dh:b64(uaPub),auth:b64(secret),name:"phone",previews:false});
    await client.call("chat.send", {id:s.id,text:"private content"});
    expect(await next()).toEqual({kind:"done",session:s.id,title:"Saturn",body:"A chat finished a turn."});
    // A phone that uninstalled the app answers 410, and saturnd forgets it.
    const gone = `http://127.0.0.1:${server.port}/gone`;
    await client.call("push.register", { endpoint: gone, p256dh: b64(uaPub), auth: b64(secret), name: "old phone" });
    await expect(client.call("push.test", { endpoint: gone })).rejects.toThrow(/gone/);
    await expect(client.call("push.test", { endpoint: gone })).rejects.toThrow(/not registered/);
    await client.call("push.unregister", { endpoint });
    await expect(client.call("push.test", { endpoint })).rejects.toThrow(/not registered/);
    server.stop(true);
  });

  it("chats with an ACP agent, asks before tools, and reopens its session after a restart", async () => {
    let sid: string | undefined;
    const idle = () => new Promise<void>((resolve) => client.on("chat.status", (e) => e.sessionId === sid && !e.busy && resolve()));
    const texts = async (): Promise<string[]> => (await client.call("chat.get", { id: sid! })).items.map((i) => ("text" in i ? i.text : `${i.kind}:${i.status}`));
    const first = idle();
    const s = await client.call("compose.start", { projectId: project.id, agent: "acpfake", model: "m2", prompt: "hello", view: "chat" });
    sid = s.id;
    expect(s).toMatchObject({ view: "chat", driver: "acp", model: "m2", modelLabel: null });
    await first;
    expect(await texts()).toEqual(["hello", "echo: hello (m2)"]);

    const asked = new Promise<string>((resolve) => client.on("chat.status", (e) => e.sessionId === sid && e.approvals[0] && resolve(e.approvals[0].id)));
    const second = idle();
    await client.call("chat.send", { id: s.id, text: "use a tool" });
    const approval = await asked;
    expect((await client.call("chat.get", { id: s.id })).approvals[0].title).toBe("Shell: touch x");
    await client.call("chat.approve", { id: s.id, approval, decision: "always" });
    await second;
    const third = idle();
    await client.call("chat.send", { id: s.id, text: "which mcp" });
    await third;
    const all = ["hello", "echo: hello (m2)", "use a tool", "tool:done", "ran it (always)", "which mcp", "mcp: saturn"];
    expect(await texts()).toEqual(all);

    const ref = (await client.call("sessions.list", {})).find((x) => x.id === s.id)!.ref!;
    const term = await client.call("sessions.view", { id: s.id, view: "terminal" });
    expect(term.command.join(" ")).toContain(`--resume ${ref}`);
    await client.call("sessions.view", { id: s.id, view: "chat" });
    let back: string[] = [];
    for (let i = 0; i < 40 && back.length < all.length; i++) {
      await new Promise((r) => setTimeout(r, 100));
      back = await texts();
    }
    expect(back).toEqual(all);
    const fourth = idle();
    await client.call("chat.send", { id: s.id, text: "again" });
    await fourth;
    expect((await texts()).at(-1)).toBe("echo: again (m2)");
  });

  it("switches a chat to another agent and back, keeping each thread", async () => {
    let sid: string | undefined;
    const idle = () => new Promise<void>((resolve) => client.on("chat.status", (e) => e.sessionId === sid && !e.busy && resolve()));
    const texts = async (): Promise<string[]> => (await client.call("chat.get", { id: sid! })).items.map((i) => ("text" in i ? i.text : i.kind));
    const session = async () => (await client.call("sessions.list", {})).find((x) => x.id === sid)!;
    const first = idle();
    const s = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", effort: "high", prompt: "hello", view: "chat" });
    sid = s.id;
    await first;
    const claudeRef = (await session()).ref!;
    expect(claudeRef).toMatch(/^[0-9a-f-]{36}$/);

    const before = await texts();
    const switched = await client.call("chat.switch", { id: sid, agent: "acpfake" });
    expect(switched).toMatchObject({ agent: "acpfake", driver: "acp", ref: null, model: null, modelLabel: null, effort: null, refs: { fake: claudeRef } });
    expect(await texts()).toEqual(before);
    expect((await client.call("chat.get", { id: sid })).busy).toBe(false);

    const second = idle();
    await client.call("chat.send", { id: sid, text: "what next?" });
    await second;
    const after = await texts();
    expect(after.slice(0, -1)).toEqual([...before, "what next?"]);
    // The fake agent echoes the wire prompt, including the private context.
    expect(after.at(-1)).toContain("echo: hello");
    expect(after.at(-1)).toEndWith("what next? (m1)");
    const acpRef = (await session()).ref!;
    expect(acpRef).toMatch(/^[0-9a-f-]{36}$/);

    const back = await client.call("chat.switch", { id: sid, agent: "fake", model: "m" });
    expect(back).toMatchObject({ agent: "fake", driver: "claude", ref: claudeRef, refs: { acpfake: acpRef } });
    expect(await texts()).toEqual(after);
    const third = idle();
    await client.call("chat.send", { id: sid, text: "and more" });
    await third;
    const resumed = await texts();
    expect(resumed.slice(0, -1)).toEqual([...after, "and more"]);
    expect(resumed.at(-1)).toContain("> what next?");
    expect(resumed.at(-1)).toEndWith("and more");
    const fourth = idle();
    await client.call("chat.send", { id: sid, text: "again" });
    await fourth;
    const all = await texts();
    expect(all.at(-1)).toBe("echo: again");
    await client.call("sessions.archive", { id: sid, archived: true });
    await client.call("sessions.archive", { id: sid, archived: false });
    expect(await texts()).toEqual(all);
    await expect(client.call("chat.switch", { id: sid, agent: "echo" })).rejects.toThrow(/no chat view/);
  });

  it("shows the images an agent reads and links to, and what it left in the background", async () => {
    const png = { mediaType: "image/png", data: PNG };
    const quiet = (sid: () => string) => new Promise<void>((resolve) => client.on("chat.status", (e) => e.sessionId === sid() && !e.busy && resolve()));
    let sid = "";
    const first = quiet(() => sid);
    const s = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "picture please", view: "chat" });
    sid = s.id;
    await first;
    const chat = await client.call("chat.get", { id: sid });
    const tool = chat.items.find((i) => i.kind === "tool")!;
    expect(tool).toMatchObject({ name: "Read", status: "done", output: "" });
    expect(await client.call("images.get", { id: tool.images![0] })).toMatchObject({ mediaType: "image/png" });
    expect(chat).toMatchObject({ busy: false, background: 1 });
    expect((await client.call("chat.statuses", {})).find((x) => x.sessionId === sid)).toMatchObject({ busy: false, background: 1 });

    writeFileSync(join(s.cwd, "shot.png"), Buffer.from(PNG, "base64"));
    writeFileSync(join(s.cwd, "secret.txt"), "no");
    expect(await client.call("images.file", { id: sid, path: "shot.png" })).toEqual(png);
    expect(await client.call("images.file", { id: sid, path: join(s.cwd, "shot.png") })).toEqual(png);
    await expect(client.call("images.file", { id: sid, path: "secret.txt" })).rejects.toThrow();
    await expect(client.call("images.file", { id: sid, path: "gone.png" })).rejects.toThrow();
    rmSync(join(s.cwd, "shot.png"));
    rmSync(join(s.cwd, "secret.txt"));

    // Claude goes on by itself when a background command ends.
    const states: string[] = [];
    client.on("chat.status", (e) => e.sessionId === sid && states.push(`${e.busy} ${e.background}`));
    await client.call("chat.send", { id: sid, text: "wake up" });
    for (let i = 0; i < 80 && (await client.call("chat.get", { id: sid })).items.at(-1)!.kind !== "notice"; i++) {
      const last = (await client.call("chat.get", { id: sid })).items.at(-1)!;
      if ("text" in last && last.text === "the command ended") break;
      await Bun.sleep(50);
    }
    await Bun.sleep(100);
    expect(states.filter((x, i) => x !== states[i - 1])).toEqual(["true 1", "false 1", "false 0", "true 0", "false 0"]);
    await client.call("sessions.archive", { id: sid, archived: true });
  });

  it("sends images to chat agents and keeps them in the history", async () => {
    const png = { mediaType: "image/png", data: PNG };
    const bytes = Buffer.from(PNG, "base64").length;
    // A fast driver can finish before compose.start returns and before we subscribe.
    const done = async (id: string, turns = 1) => {
      for (let attempt = 0; attempt < 160; attempt++) {
        const chat = await client.call("chat.get", { id });
        const last = chat.items.at(-1);
        if (chat.ready && !chat.busy && (last?.kind === "notice" ||
            (last?.kind === "assistant" && chat.items.filter(item => item.kind === "user").length >= turns))) return;
        await Bun.sleep(50);
      }
      throw Error("Image turn did not finish in " + id);
    };
    const users = async (sid: string) => (await client.call("chat.get", { id: sid })).items.filter((i) => i.kind === "user");

    await expect(client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "x", images: [png], view: "terminal" })).rejects.toThrow(/chat view/);
    await expect(client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "x", images: [{ mediaType: "text/plain", data: "eA==" }], view: "chat" })).rejects.toThrow(/PNG/);

    let sid = "";
    const s = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "look", images: [png], view: "chat" });
    sid = s.id;
    await done(sid);
    let chat = await client.call("chat.get", { id: sid });
    expect(chat.items.at(-1)).toMatchObject({ kind: "assistant", text: `echo: look [image/png ${bytes}b]` });
    const [id] = (await users(sid))[0].images!;
    expect(await client.call("images.get", { id })).toEqual(png);
    await expect(client.call("images.get", { id: "../saturn.db" })).rejects.toThrow(/gone/);

    await client.call("chat.send", { id: sid, text: "", images: [png, png] });
    await done(sid, 2);
    expect((await client.call("chat.get", { id: sid })).items.at(-1)).toMatchObject({ text: `echo:  [image/png ${bytes}b, image/png ${bytes}b]` });
    await expect(client.call("chat.send", { id: sid, text: "", images: [] })).rejects.toThrow(/write a message/);

    // Read back from Claude's transcript, where the images are inline base64.
    await client.call("sessions.view", { id: sid, view: "terminal" });
    await client.call("sessions.view", { id: sid, view: "chat" });
    expect((await users(sid)).map((u) => [u.text, u.images])).toEqual([
      ["look", [id]],
      ["", [id, id]],
    ]);

    if (Bun.which("ffmpeg") && Bun.which("ffprobe")) {
      const clip = join(root, "sample.mp4");
      execFileSync("ffmpeg", ["-v", "error", "-f", "lavfi", "-i", "color=c=red:s=320x240:d=30:r=5", "-c:v", "mpeg4", clip]);
      await client.call("snapshots.write", {session:sid, name:"sample.mp4", marks:[2000], data:readFileSync(clip).toString("base64")});
      await client.call("snapshots.write", {session:sid, name:"invalid.mp4", data:Buffer.from("broken").toString("base64")});
      await expect(client.call("snapshots.send",{session:sid,name:"invalid.mp4",microphone:false,cleanup:true})).rejects.toThrow();
      expect((await client.call("snapshots.list",{session:sid})).some(s=>s.name==="invalid.mp4")).toBe(true);
      expect(await client.call("snapshots.send", {session:sid, name:"sample.mp4", microphone:false, cleanup:true})).toBe(true);
      expect((await client.call("snapshots.list",{session:sid})).some(s=>s.name==="sample.mp4")).toBe(true);
      await done(sid, 3);
      const recording = (await users(sid)).at(-1)!;
      expect(recording.text).toContain("2.20s");
      expect(recording.text).toContain("28.50s");
      expect(recording.text).toContain("Drawing times: 2.00s");
      expect(recording.text).toContain("sample.mp4");
      expect(recording.images).toHaveLength(11);
      const original = join(home, "state", "tmp", sid, "snapshots", "sample.mp4");
      expect(readFileSync(original)).toEqual(readFileSync(clip));
      const marks = Array.from({ length: 75 }, (_, i) => 100 + i * 200);
      const data = execFileSync("ffmpeg", ["-v", "error", "-i", clip, "-frames:v", "1", "-f", "image2pipe", "-vcodec", "mjpeg", "-"]).toString("base64");
      await client.call("snapshots.write", { session: sid, name: "many.mp4", marks, data: readFileSync(clip).toString("base64") });
      for (const drawingIndex of marks.keys()) {
        await client.call("snapshots.drawing", { session: sid, name: "many.mp4", drawingIndex, data });
      }
      await client.call("snapshots.send", { session: sid, name: "many.mp4", microphone: false });
      await done(sid, 4);
      const many = (await users(sid)).at(-1)!;
      expect(many.text).toContain("75 JPEGs");
      expect(many.images!.length).toBeGreaterThanOrEqual(75);
      const gallery = join(home, "state", "tmp", sid, "snapshots", "many.mp4.drawings");
      expect(readFileSync(join(gallery, "000075-14900ms.jpg")).toString("base64")).toBe(data);
      expect((await client.call("snapshots.list", {session:sid})).some(s => s.name.endsWith(".jpg"))).toBe(false);
      await client.call("sessions.settle", { id: sid });
      expect(existsSync(gallery)).toBe(false);
      expect(existsSync(original)).toBe(false);
      expect(existsSync(original + ".marks.json")).toBe(false);
    }

    const acp = await client.call("compose.start", { projectId: project.id, agent: "acpimg", model: "", prompt: "see", images: [png], view: "chat" });
    await done(acp.id);
    expect((await client.call("chat.get", { id: acp.id })).items.map((i) => ("text" in i ? i.text : i.kind))).toEqual(["see", `echo: see [image/png ${bytes}b]`]);
    await client.call("sessions.view", { id: acp.id, view: "terminal" });
    await client.call("sessions.view", { id: acp.id, view: "chat" });
    let replayed: Awaited<ReturnType<typeof users>> = [];
    for (let i = 0; i < 40 && !replayed.length; i++) {
      await new Promise((r) => setTimeout(r, 100));
      replayed = await users(acp.id);
    }
    expect(replayed.map((u) => [u.text, u.images])).toEqual([["see", [id]]]);

    const plain = await client.call("compose.start", { projectId: project.id, agent: "acpfake", model: "m1", prompt: "see", images: [png], view: "chat" });
    await done(plain.id);
    expect((await client.call("chat.get", { id: plain.id })).items.at(-1)).toMatchObject({ kind: "notice", text: expect.stringContaining("does not take images") });
  }, 30000);

  it("lets a chat hand tasks to other agents over MCP", async () => {
    const parent = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "lead", view: "chat" });
    const { rpc, tool, close } = mcpServer(parent.id);
    const call = async (name: string, args: object): Promise<string> => (await tool(name, args)).content[0].text;

    expect((await rpc("initialize", { protocolVersion: "2025-03-26" })).result.protocolVersion).toBe("2025-03-26");
    const tools = (await rpc("tools/list")).result.tools;
    expect(tools.map((t: { name: string }) => t.name)).toEqual(expect.arrayContaining(["delegate", "wait", "status", "send", "stop"]));
    expect(tools[0].inputSchema.properties.agent.enum).toContain("fake");
    expect(await call("status", {})).toBe("No tasks yet.");

    const started = await call("delegate", { agent: "fake", prompt: "do the thing", title: "Thing" });
    const id = delegatedTask({ kind: "tool", id: "t", name: "mcp__saturn__delegate", summary: "", detail: "", output: started, status: "done" } satisfies ChatItem)!;
    expect(id).toBeTruthy();
    expect(await call("wait", { task: id, timeout_seconds: 20 })).toContain('"Thing"): done\n\necho: do the thing');
    const child = (await client.call("sessions.list", {})).find((s) => s.id === id)!;
    expect(child).toMatchObject({ parentId: parent.id, cwd: parent.cwd, view: "chat", agent: "fake" });

    await call("send", { task: id, message: "again" });
    expect(await call("wait", { task: id, timeout_seconds: 20 })).toContain("echo: again");
    expect((await client.call("tasks.list", { parent: parent.id })).map((t) => t.status)).toEqual(["done"]);

    const grand = await client.call("tasks.start", { parent: id, agent: "fake", prompt: "deeper" });
    await expect(client.call("tasks.start", { parent: grand.id, agent: "fake", prompt: "too deep" })).rejects.toThrow(/two levels/);
    expect((await rpc("tools/call", { name: "delegate", arguments: { agent: "echo", prompt: "x" } })).result).toMatchObject({ isError: true });

    expect(await call("stop", { task: id })).toContain("stopped");
    await call("send", { task: id, message: "back" });
    expect(await call("wait", { task: id, timeout_seconds: 20 })).toContain("echo: back");

    await client.call("sessions.archive", { id: parent.id, archived: true });
    expect(await call("status", { task: id })).toContain("stopped");
    expect((await client.call("tasks.get", { id: grand.id })).status).toBe("stopped");
    await close();
  }, 30_000);

  it("finds an agent started inside a shell and opens its conversation as a chat", async () => {
    const s = await client.call("sessions.create", { projectId: project.id, kind: "shell" });
    await client.call("pty.input", { id: s.id, data: `${fake}\n` });
    let found = s;
    for (let i = 0; i < 80 && !found.ref; i++) {
      await new Promise((r) => setTimeout(r, 100));
      found = (await client.call("sessions.list", {})).find((x) => x.id === s.id)!;
    }
    expect(found).toMatchObject({ view: "terminal", driver: "claude", ref: "00000000-0000-4000-8000-00000000c11", access: "ask" });

    const chat = await client.call("sessions.view", { id: s.id, view: "chat" });
    expect(chat).toMatchObject({ view: "chat", kind: "agent", agent: "claude" });
    const items = (await client.call("chat.get", { id: s.id })).items;
    expect(items.map((i) => ("text" in i ? i.text : i.kind))).toEqual(["hello from the cli", "hi there"]);

    const r = await client.call("sessions.settle", { id: s.id, notes: "x" });
    expect(readFileSync(r.path, "utf8")).toContain("> hello from the cli\n\nhi there");
  });

  it("gives terminal sessions of chat agents a known session id", async () => {
    const s = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "hi", view: "terminal", access: "full" });
    expect(s.ref).toMatch(/^[0-9a-f-]{36}$/);
    expect(s.command.join(" ")).toContain(`--session-id ${s.ref} --dangerously-skip-permissions --model m hi`);
    await client.call("sessions.kill", { id: s.id });
  });

  it("starts agents in auto mode unless told otherwise", async () => {
    const s = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "hi", view: "terminal" });
    expect(s.access).toBe("auto");
    expect(s.command.join(" ")).toContain(`--session-id ${s.ref} --permission-mode auto --model m hi`);
    await client.call("sessions.kill", { id: s.id });
  });

  it("runs tests and reports file:line", async () => {
    const s = await client.call("sessions.create", { projectId: project.id, kind: "shell" });
    const done = new Promise<TestRun>((resolve) => {
      client.on("test.changed", (r) => {
        if (r.sessionId === s.id && r.status !== "running") resolve(r);
      });
    });
    const started = await client.call("tests.run", { sessionId: s.id, name: "unit" });
    expect(started.status).toBe("running");
    const r = await done;
    expect(r).toMatchObject({ status: "failed", passed: 2, failed: 1 });
    expect(r.failures[0]).toMatchObject({ file: "src/a.js", line: 1 });
    const list = await client.call("tests.list", { sessionId: s.id });
    expect(list[0].id).toBe(r.id);
  });

  it("puts a new branch in a hidden worktree and runs setup there", async () => {
    const s = await client.call("sessions.create", { projectId: project.id, kind: "shell", branch: "feat/x" });
    expect(s.branch).toBe("feat/x");
    expect(s.cwd.startsWith(join(root, "home", "data", "worktrees"))).toBe(true);
    expect(readFileSync(join(s.cwd, ".git"), "utf8")).toContain("gitdir:");
    for (let i = 0; i < 40 && !existsSync(join(s.cwd, ".setup-ran")); i++) await new Promise((r) => setTimeout(r, 100));
    expect(existsSync(join(s.cwd, ".setup-ran"))).toBe(true);
    const again = await client.call("sessions.create", { projectId: project.id, kind: "shell", branch: "feat/x" });
    expect(again.cwd).toBe(s.cwd);
  });

  it("gives each session a worktree of its own, removes it once archived and brings it back", async () => {
    const start = () => client.call("compose.start", { projectId: project.id, agent: "echo", model: "", prompt: "Fix the login test", worktree: true });
    const a = await start();
    const b = await start();
    expect([a.branch, b.branch]).toEqual(["saturn/fix-the-login-test", "saturn/fix-the-login-test-2"]);
    expect(a.cwd).not.toBe(b.cwd);
    expect(a.cwd.startsWith(join(root, "home", "data", "worktrees"))).toBe(true);
    for (let i = 0; i < 40 && !existsSync(join(a.cwd, ".setup-ran")); i++) await new Promise((r) => setTimeout(r, 100));
    writeFileSync(join(b.cwd, "wip.txt"), "not committed");

    const listed = await client.call("worktrees.list", {});
    expect(listed).toMatchObject({ cleanup: true, idleDays: 7 });
    expect(listed.list.find((w) => w.path === a.cwd)).toMatchObject({ branch: a.branch, sessions: 1, merged: true, dirty: false });
    expect(listed.list.find((w) => w.path === b.cwd)).toMatchObject({ dirty: true });

    await client.call("sessions.archive", { id: a.id, archived: true });
    await client.call("sessions.archive", { id: b.id, archived: true });
    for (let i = 0; i < 40 && existsSync(a.cwd); i++) await new Promise((r) => setTimeout(r, 100));
    expect(existsSync(a.cwd)).toBe(false);
    expect(existsSync(join(b.cwd, "wip.txt"))).toBe(true);

    await client.call("sessions.restart", { id: a.id });
    expect(readFileSync(join(a.cwd, ".git"), "utf8")).toContain("gitdir:");
    expect(execFileSync("git", ["branch", "--show-current"], { cwd: a.cwd, encoding: "utf8" }).trim()).toBe(a.branch!);
    // Disable the automatic sweep before archiving so it cannot race the manual one.
    await client.call("worktrees.set", { cleanup: false, idleDays: 7 });
    await client.call("sessions.archive", { id: a.id, archived: true });
    rmSync(join(b.cwd, "wip.txt"));
    const { removed } = await client.call("worktrees.clean", {});
    await client.call("worktrees.set", { cleanup: true, idleDays: 7 });
    expect(removed).toContain(b.cwd);
  });

  it("turns the worktree cleanup off in config.toml", async () => {
    const off = await client.call("worktrees.set", { cleanup: false, idleDays: 0 });
    expect(off).toMatchObject({ cleanup: false, idleDays: 0 });
    expect(readFileSync(join(config, "config.toml"), "utf8")).toContain("[worktrees]");
    await client.call("worktrees.set", { cleanup: true, idleDays: 7 });
  });

  it("renames, archives and lists sessions", async () => {
    const s = await client.call("sessions.create", { projectId: project.id, kind: "shell" });
    await client.call("sessions.rename", { id: s.id, title: "mine" });
    await client.call("sessions.archive", { id: s.id, archived: true });
    const live = await client.call("sessions.list", {});
    const archived = await client.call("sessions.list", { archived: true });
    expect(live.some((x) => x.id === s.id)).toBe(false);
    expect(archived.find((x) => x.id === s.id)?.title).toBe("mine");
  });

  it("tells which origin each repo has, so machines can show it as one project", async () => {
    const dir = join(root, "with-origin");
    mkdirSync(dir);
    execFileSync("git", ["init", "-q", "-b", "main"], { cwd: dir, stdio: "ignore" });
    execFileSync("git", ["remote", "add", "origin", "git@github.com:x/with-origin.git"], { cwd: dir });
    const p = await client.call("projects.add", { paths: [dir] });
    expect(p.repos[0].remote).toBe("git@github.com:x/with-origin.git");
    expect(await client.call("projects.remove", { id: p.id })).toBeNull();
  });

  it("removes a duplicate project and tells clients its sessions are archived", async () => {
    const dup = await client.call("projects.add", { paths: [repo], name: "demo again" });
    const s = await client.call("sessions.create", { projectId: dup.id, kind: "shell" });
    const gone = new Promise<void>((resolve) => {
      client.on("session.changed", (x) => {
        if (x.id === s.id && x.archived) resolve();
      });
    });
    expect(await client.call("projects.remove", { id: dup.id })).toBeNull();
    await gone;
    const ids = (await client.call("projects.list", {})).map((x) => x.id);
    expect(ids).not.toContain(dup.id);
    expect(ids).toContain(project.id);
    expect(existsSync(repo)).toBe(true);
  });

  it("sets up a wiki as a git repo and commits on sync", async () => {
    const dir = join(root, "wiki");
    const w = await client.call("wiki.setup", { path: dir, syncAt: "03:30", maintainerRun: "echo {prompt}", maintainerAt: "03:00" });
    expect(w).toMatchObject({ path: dir, exists: true, sync: { at: "03:30" }, maintainer: { prAuto: false, run: "echo {prompt}", at: "03:00" } });
    expect(existsSync(join(dir, ".git"))).toBe(true);
    const synced = await client.call("wiki.sync", {});
    expect(synced.sync.lastResult).toBe("committed");
    const projects = await client.call("projects.list", {});
    expect(projects.some((p) => p.id === "wiki")).toBe(true);
    const cfg = readFileSync(join(config, "config.toml"), "utf8");
    expect(cfg).toContain("03:30");
    expect(cfg).toContain("[agents.echo]");
  });

  it("creates a named project with an isolated board and working folder", async () => {
    await expect(client.call("projects.create", {name: "  "})).rejects.toThrow("project name");
    const fresh = await client.call("projects.create", {name: "  Release notes  "});
    try {
      expect(fresh.name).toBe("Release notes");
      expect(fresh.repos[0].path).toBe(join(home,"data","workspaces","release-notes"));
      expect(existsSync(fresh.repos[0].path)).toBe(true);
      await expect(client.call("projects.create",{name:"Release-Notes"})).rejects.toThrow("already used");
      const item = await client.call("board.create", {project:fresh.id,title:"First draft"});
      expect(item.ref).toBe("release-notes/first-draft");
      expect((await client.call("board.list",{project:project.id})).some(t=>t.ref===item.ref)).toBe(false);
      await client.call("board.remove", {ref:item.ref});
    } finally { await client.call("projects.remove",{id:fresh.id}); }
    const linked = await client.call("projects.create",{name:"Linked folder",paths:[repo]});
    expect(linked.repos[0].path).toBe(repo);
    await client.call("projects.remove",{id:linked.id});
  });

  it("round trips work item properties and records changes without rewriting notes", async () => {
    const {ref,path}=await client.call("board.create",{project:"demo",title:"Metadata",module:"App",labels:["UX","API","ux"],priority:"high",workType:"feature",due:"2028-02-29",body:"My notes"});
    try {
      expect(readFileSync(path,"utf8")).toContain("labels: [UX, API]");
      expect(await client.call("board.get",{ref})).toMatchObject({module:"App",due:"2028-02-29",priority:"high",workType:"feature",labels:["UX","API"]});
      await expect(client.call("board.update",{ref,due:"2027-02-29"})).rejects.toThrow("due date");
      await expect(client.call("board.update",{ref,module:"bad\nstatus: done"})).rejects.toThrow("name");
      expect(await client.call("board.update",{ref,priority:"",status:"doing",module:"",labels:[],due:""})).toMatchObject({body:"My notes",module:null,priority:null,labels:[],due:null});
      const history=await client.call("board.history",{ref});
      expect(history).toHaveLength(2);
      expect(history[0].changes.join(" ")).toContain("high → None");
      expect(history[1].changes).toEqual(["Created task"]);
    } finally {await client.call("board.remove",{ref});}
  });

  it("keeps a board of markdown tasks that agents read and update over MCP", async () => {
    const tasksDir = join(root, "wiki", "projects", "demo", "tasks");
    const main = await client.call("board.create", {
      project: "demo",
      title: "Terminal provider",
      body: "Why it matters.",
      blockedBy: ["dinero-access"],
      subtasks: ["PTY adapter", "Tests"],
    });
    expect(main).toMatchObject({ ref: "demo/terminal-provider", status: "backlog", column: "blocked", waitingOn: ["demo/dinero-access"] });
    const dep = await client.call("board.create", { project: project.id, title: "Dinero access", status: "ready" });
    expect(dep.ref).toBe("demo/dinero-access");
    await client.call("board.update", { ref: dep.ref, status: "done" });
    expect((await client.call("board.get", { ref: main.ref })).column).toBe("backlog");

    const file = join(tasksDir, "terminal-provider.md");
    expect(readFileSync(file, "utf8")).toContain("## Subtasks\n\n- [ ] PTY adapter\n- [ ] Tests\n");
    appendFileSync(file, "- [ ] Written by hand\n");
    expect((await client.call("board.get", { ref: main.ref })).subtasks.map((s) => s.text)).toEqual(["PTY adapter", "Tests", "Written by hand"]);

    const sent = await client.call("board.send", { ref: main.ref, index: 0, agent: "fake", model: "m" });
    expect(sent.task.status).toBe("doing");
    expect(sent.task.subtasks[0].sessionId).toBe(sent.session.id);
    expect(sent.session.prompt).toContain("Subtask: PTY adapter");
    await expect(client.call("board.send", { ref: main.ref, index: 0, agent: "fake" })).rejects.toThrow(/already has/);

    const { rpc, tool, close } = mcpServer(sent.session.id);
    await rpc("initialize", { protocolVersion: "2025-06-18" });
    const names = (await rpc("tools/list")).result.tools.map((t: { name: string }) => t.name);
    expect(names).toEqual(expect.arrayContaining(["tasks_list", "task_read", "task_create", "task_update", "task_review"]));

    const initial=await client.call("design.read",{projectId:project.id});
    expect(initial?.version).toBe(0);
    expect(await client.call("design.read",{projectId:project.id,version:0})).toBeNull();
    const draft=await client.call("design.save",{projectId:project.id,version:0,strokes:[[[5,10],[35,80]]]});
    expect(JSON.parse((await tool("design_read",{})).content[0].text)).toEqual(draft);
    expect((await tool("design_update",{version:1,html:'<button id="submit">Ship</button>',purposes:{submit:"Save form"}})).content[0].text).toContain("version 2");
    expect(await tool("design_update",{version:1,html:"lost update"})).toMatchObject({isError:true});
    const updated=await client.call("design.read",{projectId:project.id});
    expect(updated?.strokes).toEqual(draft.strokes);
    expect(updated?.purposes.submit).toBe("Save form");
    expect((await tool("design_propose",{version:2,css:"button {color:red}"})).content[0].text).toContain("for review");
    expect(await tool("design_propose",{version:1,css:"stale"})).toMatchObject({isError:true});
    const [proposal]=await client.call("design.proposals",{projectId:project.id});
    expect(proposal.session).toBe(sent.session.id);
    const selection={projectId:project.id,proposal:proposal.id};
    expect(await client.call("design.preview",selection)).toEqual({...updated!,css:"button {color:red}"});
    expect(await client.call("design.dismiss",selection)).toBe(true);
    expect(await client.call("design.proposals",{projectId:project.id})).toEqual([]);
    expect(JSON.parse((await tool("design_history",{})).content[0].text)).toEqual([1]);
    expect(JSON.parse((await tool("design_read",{revision:1})).content[0].text)).toEqual(draft);
    expect(await tool("design_read",{revision:99})).toMatchObject({isError:true});
    expect(await client.call("design.read",{projectId:project.id})).toEqual(updated);
    await expect(client.call("design.save",{projectId:project.id,version:2,strokes:[[[1201,0]]]})).rejects.toThrow("Invalid sketch");
    expect((await tool("task_read", {})).content[0].text).toContain("0. PTY adapter (sent to an agent)");
    expect(await tool("task_update", { status: "done" })).toMatchObject({ isError: true });
    expect((await tool("task_create", { title: "Dinero webhook", subtasks: "a, b" })).content[0].text).toContain("demo/dinero-webhook");
    expect((await tool("tasks_list", {})).content[0].text).toContain('demo/dinero-webhook "Dinero webhook": backlog');
    expect((await tool("task_review", { note: "adapter in src/pty.ts" })).content[0].text).toContain("Marked for review");
    await close();

    const reviewed = await client.call("board.get", { ref: main.ref });
    expect(reviewed.subtasks[0]).toMatchObject({ review: true, done: false });
    expect(readFileSync(file, "utf8")).toContain("  > fake: adapter in src/pty.ts");
    const ticked = await client.call("board.subtask", { ref: main.ref, index: 0, done: true });
    expect(ticked.subtasks[0]).toMatchObject({ review: false, done: true });
    expect((await client.call("board.list", { project: "demo" })).map((t) => t.id)).toEqual(["dinero-access", "dinero-webhook", "terminal-provider"]);
    await client.call("board.remove", { ref: "demo/dinero-webhook" });
    expect(existsSync(join(tasksDir, "dinero-webhook.md"))).toBe(false);
  });

  it("settles a session into the project wiki and finds it again", async () => {
    const s = await client.call("compose.start", { projectId: project.id, agent: "echo", model: "", prompt: "tune the zebra cache" });
    await new Promise((r) => setTimeout(r, 300));
    const dry = await client.call("sessions.settle", { id: s.id, dryRun: true });
    expect(dry.path).toBe(join(root, "wiki", "projects", "demo", "sessions", `${new Date().toISOString().slice(0, 10)}-tune-the-zebra-cache.md`));
    expect(dry.summarizer).toBe("head -c 33");
    expect(existsSync(dry.path)).toBe(false);
    const done = new Promise<{ summarized: boolean }>((resolve) => {
      client.on("session.settled", (e) => {
        if (e.id === s.id) resolve(e);
      });
    });
    const r = await client.call("sessions.settle", { id: s.id, notes: "Picked LRU." });
    expect(r.session).toMatchObject({ archived: true, summaryPath: dry.path });
    expect(r.session.settledAt).toBeGreaterThan(0);
    expect((await done).summarized).toBe(true);
    const md = readFileSync(dry.path, "utf8");
    expect(md).toContain("Picked LRU.\n\nYou are closing a finished coding");
    expect(md).toContain("agent: tune the zebra cache");
    const hits = await client.call("sessions.search", { query: "zebra" });
    expect(hits.map((h) => h.session.id)).toEqual([s.id]);
    const byBody = await client.call("sessions.search", { query: "closing finished" });
    expect(byBody.map((h) => h.session.id)).toContain(s.id);
  });

  it("lists pull requests from a Forgejo instance and opens one for review", async () => {
    const reviews: string[] = [];
    const server = createServer((req, res) => {
      const base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
      const routes: Record<string, unknown> = {
        "/api/v1/user": { login: "me" },
        "/api/v1/user/repos?limit=50": [{ full_name: "o/demo", html_url: `${base}/o/demo`, clone_url: `${base}/o/demo.git`, updated_at: "2026-11-24T00:00:00Z", default_branch: "main" }],
        "/api/v1/repos/issues/search?type=pulls&state=open&review_requested=true&limit=50": [
          { number: 7, title: "Speed up cache", html_url: `${base}/o/demo/pulls/7`, user: { login: "ann" }, updated_at: "2026-11-24T00:00:00Z", labels: [], repository: { full_name: "o/demo" }, pull_request: {} },
        ],
        "/api/v1/repos/issues/search?type=pulls&state=open&created=true&limit=50": [],
        "/api/v1/repos/issues/search?type=issues&state=open&assigned=true&limit=50": [
          { number: 3, title: "Docs typo", html_url: `${base}/o/demo/issues/3`, user: { login: "bo" }, updated_at: "2026-11-23T00:00:00Z", labels: [], repository: { full_name: "o/demo" } },
        ],
        "/api/v1/repos/o/demo/commits/main/status": { state: "success", total_count: 1 },
        "/api/v1/repos/o/demo/issues/7/comments?limit=50&page=1": [{body:"Why cache?",user:{login:"bo"}}],
        "/api/v1/repos/o/demo/pulls/7/reviews?limit=50&page=1": [{state:"APPROVED",user:{login:"amy"},comments_count:0}],
        "/api/v1/repos/o/demo/pulls/7/commits?limit=50&page=1": [{sha:"abc",commit:{message:"Cache data",author:{name:"ann"}}}],
        "/api/v1/repos/o/demo/collaborators?limit=50&page=1": [{login:"ann"},{login:"bo",full_name:"Bo"}],
        "/api/v1/repos/o/demo/teams?limit=50&page=1": [{name:"infra"}],
        "/api/v1/repos/o/demo/pulls/7": { requested_reviewers:[{login:"bo"}], requested_reviewers_teams:[{name:"infra"}],body:"Cache **data**", head: { ref: "feat/cache", sha: "abc", repo: { full_name: "o/demo" } }, base: { ref: "main" }, additions: 1, deletions: 0 },
        "/api/v1/repos/o/demo/commits/abc/status": { state: "pending", total_count: 1 },
      };
      if (req.url?.endsWith("/requested_reviewers")) {
        let body="";
        req.on("data",d=>body+=d);
        req.on("end",()=>{reviews.push(req.method+" "+body);res.writeHead(204).end()});
        return;
      }
      if (req.method === "POST") {
        let body = "";
        req.on("data", (d) => (body += d));
        req.on("end", () => {
          reviews.push(`${req.url} ${req.headers.authorization} ${body}`);
          res.writeHead(200, { "content-type": "application/json" }).end("{}");
        });
        return;
      }
      if (req.url === "/api/v1/repos/o/demo/pulls/7.diff") {
        res.end("diff --git a/src/a.js b/src/a.js\n");
        return;
      }
      const r = routes[req.url ?? ""];
      res.writeHead(r ? 200 : 404, { "content-type": "application/json" }).end(JSON.stringify(r ?? { message: "not found" }));
    });
    await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
    const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    appendFileSync(join(config, "config.toml"), `\n[forge.github]\nenabled = false\n\n[forge.home]\nkind = "forgejo"\nurl = "${url}"\ntoken_env = "SATURN_IT_FORGE"\n`);

    const bare = join(root, "origin.git");
    execFileSync("git", ["clone", "-q", "--bare", repo, bare]);
    const other = join(root, "other");
    execFileSync("git", ["clone", "-q", bare, other]);
    sh(other, "checkout", "-q", "-b", "feat/cache");
    writeFileSync(join(other, "src/a.js"), "export const x = 1;\nexport const cache = new Map();\n");
    sh(other, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qam", "cache");
    sh(other, "push", "-q", "origin", "feat/cache");
    sh(repo, "remote", "add", "origin", `${url}/o/demo.git`);
    sh(repo, "config", `url.${bare}.insteadOf`, `${url}/o/demo.git`);

    const done = new Promise<ForgeState>((resolve) => {
      client.on("forge.changed", (st) => {
        if (!st.loading) resolve(st);
      });
    });
    expect((await client.call("forge.get", { refresh: true })).loading).toBe(true);
    const st = await done;
    expect(st.accounts).toEqual([{ id: "home", kind: "forgejo", host: new URL(url).host, user: "me", error: null }]);
    expect(st.repos[0]).toMatchObject({ name: "o/demo", projectId: project.id, attention: 4, ci: "success" });
    expect(st.items.map((i) => `${i.kind}#${i.number}`)).toEqual(["review#7", "issue#3"]);

    const path = join(root, "wiki");
    const wiki = await client.call("wiki.setup", { path, prAuto: true, maintainerAt: null, maintainerRun: "echo --model {model} {prompt}", maintainerModel: "wiki-test" });
    expect(wiki.maintainer.prAuto).toBe(true);
    const bot = await client.call("wiki.maintain", {});
    expect(wiki.maintainer.model).toBe("wiki-test");
    expect(bot.model).toBe("wiki-test");
    expect(bot.command.join(" ")).toContain("--model wiki-test");
    expect(bot.command.join(" ")).toContain('"o/demo",7,"review"');
    expect(bot.command.join(" ")).not.toContain('"o/demo",3');
    await client.call("wiki.setup", { path, prAuto: false, maintainerRun: null });
    await expect(client.call("wiki.maintain", {})).rejects.toThrow("no maintainer command");

    const task = await client.call("board.create", { project: project.id, title: "Speed up cache", status: "doing" });
    const linked = await client.call("board.update", { ref: task.ref, pr: "#7" });
    expect(linked).toMatchObject({ status: "doing", column: "ci", pr: { repo: "o/demo", number: 7, ci: "pending" } });
    expect(readFileSync(linked.path, "utf8")).toContain("pr: 7\n");
    expect(await client.call("board.update", { ref: task.ref, pr: "" })).toMatchObject({ column: "doing", pr: null });
    await client.call("board.remove", { ref: task.ref });

    const ref={forge:"home",repo:"o/demo",number:7};
    const detail=await client.call("forge.detail",ref);
    expect(detail.body).toBe("Cache **data**");
    expect(detail.reviewers.map(r=>r.login)).toEqual(["bo","infra"]);
    const choices=await client.call("forge.reviewerCandidates",ref);
    expect(choices.candidates.map(c=>c.login)).toEqual(["bo","infra"]);
    const change={...ref,requested:true,reviewers:choices.candidates};
    await expect(client.call("forge.setReviewers",{...change,number:8})).rejects.toThrow("no longer");
    await expect(client.call("forge.setReviewers",{...change,number:3})).rejects.toThrow("pull request");
    await expect(client.call("forge.setReviewers",{...change,reviewers:[{login:"Ann",team:false}]})).rejects.toThrow("author");
    await client.call("forge.setReviewers",change);
    await client.call("forge.setReviewers",{...change,requested:false});
    expect(reviews.splice(0)).toEqual(['POST {"reviewers":["bo"],"team_reviewers":["infra"]}', 'DELETE {"reviewers":["bo"],"team_reviewers":["infra"]}']);
    expect(detail.warnings).toEqual([]);
    expect(detail.commits[0].message).toBe("Cache data");
    expect(detail.comments.map(c=>c.author)).toEqual(["bo","amy"]);
    expect(await client.call("forge.patch",ref)).toContain("diff --git");
    await expect(client.call("forge.workspace",{...ref,number:8})).rejects.toThrow("no longer");
    const workspace=await client.call("forge.workspace",ref);
    expect(workspace.diff).toContain("+export const cache");
    expect(workspace.dirty).toBe(false);
    expect(workspace.session.cwd).not.toBe(repo);
    const file=join(workspace.session.cwd,"src/a.js");
    expect(readFileSync(file,"utf8")).toContain("export const cache");
    appendFileSync(file,"// local edit");
    const again=await client.call("forge.workspace",ref);
    expect(again.dirty).toBe(true);
    expect(again.session.id).toBe(workspace.session.id);
    expect(readFileSync(file,"utf8")).toContain("// local edit");
    expect(readFileSync(join(repo,"src/a.js"),"utf8")).not.toContain("export const cache");

    const opened = await client.call("forge.open", { forge: "home", repo: "o/demo", number: 7, mode: "review" });
    expect(opened).toMatchObject({ projectId: project.id, branch: "feat/cache" });
    expect(opened.session.cwd.startsWith(join(root, "home", "data", "worktrees"))).toBe(true);
    expect(readFileSync(opened.diffFile!, "utf8")).toContain("+export const cache = new Map();");

    await client.call("forge.approve", { forge: "home", repo: "o/demo", number: 7 });
    expect(reviews).toEqual([`/api/v1/repos/o/demo/pulls/7/reviews token secret {"event":"APPROVED","body":""}`]);
    await expect(client.call("forge.open", { forge: "home", repo: "o/demo", number: 99, mode: "shell" })).rejects.toThrow("not in the Forge cache");
    await new Promise((r) => setTimeout(r, 300));
    server.close();
  });
  it("clones a git URL into a new project", async () => {
    const bare = join(root, "shared.git");
    execFileSync("git", ["clone", "-q", "--bare", repo, bare]);
    const dir = join(root, "clones", "shared");
    const p = await client.call("projects.clone", { url: `file://${bare}`, dir });
    expect(p).toMatchObject({ name: "shared", repos: [{ name: "shared", path: dir }] });
    expect(existsSync(join(dir, "src/a.js"))).toBe(true);
    expect((await client.call("projects.list", {})).map((x) => x.id)).toContain(p.id);
    // The same repo again is the project it already is; another repo in its place is refused.
    expect((await client.call("projects.clone", { url: `file://${bare}/`, dir })).id).toBe(p.id);
    const refused = (url: string, at?: string) => client.call("projects.clone", { url, dir: at }).then(() => "cloned", (e: Error) => e.message);
    expect(await refused(`file://${join(root, "origin.git")}`, dir)).toMatch(/is not a clone of/);
    expect(await refused("not a url")).toMatch(/is not a git URL/);
    const gone = join(root, "clones", "gone");
    expect(await refused(`file://${join(root, "gone.git")}`, gone)).toMatch(/fatal/);
    expect(existsSync(gone)).toBe(false);
  });
  it.skipIf(!hasDocker)("gives each checkout its own compose project and ports", async () => {
    const main = await client.call("sessions.create", { projectId: project.id, kind: "shell" });
    const wt = await client.call("sessions.create", { projectId: project.id, branch: "svc-branch", kind: "shell" });
    for (const dir of [main.cwd, wt.cwd]) {
      writeFileSync(join(dir, "compose.yaml"), 'services:\n  web:\n    image: saturn-it-never-pulled\n    ports:\n      - "${WEB_PORT:-8080}:80"\n');
      writeFileSync(join(dir, "saturn.local.toml"), "[services]\nports = { WEB_PORT = 18080 }\n");
    }
    const a = await client.call("services.get", { sessionId: main.id });
    const b = await client.call("services.get", { sessionId: wt.id });
    expect(a).toMatchObject({ compose: join(repo, "compose.yaml"), project: "saturn-demo-main", slot: 0, env: { WEB_PORT: "18080" }, error: null });
    expect(a.services).toEqual([{ name: "web", state: "missing", status: "not created", health: null, image: null, ports: [], cpu: null, mem: null, errors: 0 }]);
    expect(b).toMatchObject({ project: "saturn-demo-svc-branch", slot: 1, env: { SATURN_SLOT: "1", WEB_PORT: "18180" } });

    const echo = await client.call("sessions.create", { projectId: project.id, branch: "svc-branch", kind: "command", command: "echo port=$WEB_PORT" });
    await new Promise((r) => setTimeout(r, 500));
    expect((await client.call("pty.attach", { id: echo.id, cols: 80, rows: 10 })).scrollback).toContain("port=18180");
    for (const s of [main, wt, echo]) await client.call("sessions.kill", { id: s.id });
    for (const dir of [main.cwd, wt.cwd]) rmSync(join(dir, "compose.yaml"));
  });

  it("brings terminals back after saturnd restarts: agents on their conversation, shells fresh", async () => {
    const agent = await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "hi", view: "terminal" });
    const shell = await client.call("sessions.create", { projectId: project.id, kind: "shell" });
    const ref = agent.ref!;
    expect(ref).toMatch(/^[0-9a-f-]{36}$/);
    await new Promise((r) => setTimeout(r, 400));

    client.close();
    await daemon.close();
    daemon = await spawnDaemon();
    client = new SaturnClient(`ws://127.0.0.1:${daemon.port}`, readToken(home), false);
    await client.connect();

    const list = await client.call("sessions.list", {});
    expect(list.find((x) => x.id === agent.id)).toMatchObject({ status: "running", ref });
    expect(list.find((x) => x.id === shell.id)!.status).toBe("running");
    let back = "";
    for (let i = 0; i < 40 && !back.includes("resumed=true"); i++) {
      await new Promise((r) => setTimeout(r, 100));
      back = (await client.call("pty.attach", { id: agent.id, cols: 200, rows: 24 })).scrollback;
    }
    expect(back).toContain("restarted");
    expect(back).toContain(`fake cli on ${ref} resumed=true`);
    for (const s of [agent, shell]) await client.call("sessions.kill", { id: s.id });
  });
});

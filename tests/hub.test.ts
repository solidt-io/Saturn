import { Database } from "bun:sqlite";
import { pushFixture } from "./pushFixture.ts";
import { expect, test } from "bun:test";
import { mkdirSync, writeFileSync, mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { SaturnClient } from "@saturn/protocol/client";
import { readToken, spawnDaemon } from "./saturnd.ts";
import { useTestSockets } from "./sockets.ts";

useTestSockets();

test("Hub members edit shared issues without getting daemon access", async () => {
  const root = mkdtempSync(join(tmpdir(), "saturn-hub-"));
  const old = process.env.SATURN_HOME;
  const previousClaude = process.env.CLAUDE_CONFIG_DIR;
  process.env.CLAUDE_CONFIG_DIR = join(root, "fake-claude");
  const cleanup: (() => Promise<void>)[] = [];
  async function start(name: string) {
    const home = join(root, name);
    process.env.SATURN_HOME = home;
    mkdirSync(join(home, "config"), { recursive: true });
    writeFileSync(
      join(home, "config", "config.toml"),
      '[agents.fake]\nrun = "' + join(import.meta.dirname, "fake-claude.mjs") + ' --model {model} {prompt}"\nchat = "claude"\n',
    );
    const daemon = await spawnDaemon();
    const url = "127.0.0.1:" + daemon.port;
    const client = new SaturnClient("ws://" + url, readToken(home), false);
    const stop = async () => {
      client.close();
      await daemon.close();
    };
    cleanup.push(stop);
    await client.connect();
    return { client, url, stop };
  }
  try {
    const { client: admin, url } = await start("host");
    const { client: member } = await start("guest");
    expect((await admin.call("hub.settings", {})).enabled).toBe(false);
    await admin.call("hub.configure", { enabled: true, organization: "Example" });
    const { server, got, next, b64, uaPub, secret } = await pushFixture();
    cleanup.push(async () => {
      server.stop(true);
    });
    const device = { p256dh: b64(uaPub), auth: b64(secret), name: "phone" };
    const endpoint = "http://127.0.0.1:" + server.port + "/phone";
    await admin.call("push.register", { ...device, endpoint, relay: true });
    await admin.call("push.register", { ...device, endpoint: endpoint + "-legacy" });
    const { client: worker, url: workerUrl, stop: stopWorker } = await start("worker");
    const via = (method: string, params: unknown = {}) => admin.call("hub.call", { name: "desk", method, params });
    const events: string[] = [];
    const off = admin.on("hub.event", ({ name, event }) => events.push(name + "/" + event));
    expect(await admin.call("hub.environments", {})).toEqual([]);
    await admin.call("machines.add", { name: "desk", url: "ws://" + workerUrl, token: readToken(join(root, "worker")) });
    for (let i = 0; i < 100 && !(await admin.call("hub.environments", {}))[0]?.online; i++) await Bun.sleep(20);
    expect(await admin.call("hub.environments", {})).toEqual([{ name: "desk", online: true }]);
    const repo = join(root, "repo");
    mkdirSync(repo);
    const project = await worker.call("projects.add", { paths: [repo], name: "Demo" });
    const mobileTask = await via("board.create", { project: project.id, title: "Phone", module: "UI" }) as {ref:string};
    expect(await via("board.update", {ref:mobileTask.ref, status:"doing"})).toMatchObject({module:"UI",status:"doing"});
    expect(await via("board.list")).toMatchObject([{ref:mobileTask.ref}]);
    await expect(via("forge.workspace")).rejects.toThrow("unavailable");
    await expect(via("board.remove", {ref:mobileTask.ref})).rejects.toThrow("unavailable");
    const mobile = Bun.spawn([process.execPath, join(import.meta.dirname, "../packages/mobile/testHub.mjs"), "ws://" + url], {
      env: { ...process.env, SATURN_HOME: join(root, "host") },
      stdout: "inherit",
      stderr: "inherit",
    });
    expect(await mobile.exited).toBe(0);
    expect((await worker.call("design.read", { projectId: project.id }))?.strokes).toEqual([
      [
        [80, 50],
        [150, 70],
      ],
    ]);
    expect(await via("hello")).toEqual(await worker.call("hello", {}));
    await worker.call("app.set", { patch: { chat_width: "wide" } });
    for (let i = 0; i < 100 && !events.includes("desk/app.changed"); i++) await Bun.sleep(20);
    expect(events).toContain("desk/app.changed");
    expect(await via("app.get")).toMatchObject({ chat_width: "wide" });
    await expect(via("machines.list")).rejects.toThrow("unavailable");
    await expect(via("hub.call")).rejects.toThrow("unavailable");
    off();
    expect(await admin.call("hub.historySetting", {})).toBe(false);
    await admin.call("hub.historySetting", { enabled: true });
    const chat = (await via("compose.start", { projectId: project.id, agent: "fake", model: "m", prompt: "check the build", view: "chat" })) as { id: string };
    for (let i = 0; i < 100 && !(await admin.call("hub.history.list", { name: "desk" })).length; i++) await Bun.sleep(30);
    expect(await next()).toMatchObject({ kind: "done", environment: "desk", session: chat.id, body: "echo: check the build" });
    const proposal = await worker.call("design.propose",{session:chat.id,version:2,css:"button { color: red }"});
    const selected = {projectId:project.id, proposal};
    expect(await via("design.proposals",{projectId:project.id})).toEqual([{id:proposal,session:chat.id,version:2}]);
    expect(await via("design.preview",selected)).toMatchObject({css:"button { color: red }"});
    expect(await via("design.dismiss",selected)).toBe(true);
    await expect(via("design.propose",{session:chat.id,version:2,css:"x"})).rejects.toThrow("unavailable");
    expect(await via("chat.get", { id: chat.id })).toMatchObject({ suggestions: false });
    expect(await via("chat.suggestions", { id: chat.id, enabled: true })).toBe(true);
    await via("chat.send", { id: chat.id, text: "use a tool" });
    expect(await next()).toMatchObject({ kind: "approval", environment: "desk", session: chat.id });
    const status = await worker.call("chat.statuses", {});
    await via("chat.approve", { id: chat.id, approval: status[0].approvals[0].id, decision: "allow" });
    expect(await next()).toMatchObject({ kind: "dismiss", environment: "desk", session: chat.id });
    expect(await next()).toMatchObject({ kind: "done", environment: "desk", session: chat.id, body: "ran it" });
    for (let i = 0; i < 100 && (await admin.call("hub.history.read", { name: "desk", session: chat.id })).items.length < 4; i++) await Bun.sleep(20);
    for (let i = 0; i < 100 && !(await worker.call("chat.get", { id: chat.id })).suggestion; i++) await Bun.sleep(20);
    expect(await via("chat.get", { id: chat.id })).toMatchObject({ suggestions: true, suggestion: "Run the tests" });
    expect(await via("chat.suggestions", { id: chat.id, enabled: false })).toBe(false);
    expect(got).toHaveLength(0);
    await admin.call("hub.configure", { enabled: false, organization: "Example" });
    const idle = new Promise<void>((resolve) =>
      worker.on("chat.status", (e) => {
        if (e.sessionId === chat.id && !e.busy) resolve();
      }),
    );
    await worker.call("chat.send", { id: chat.id, text: "while disconnected" });
    await idle;
    await admin.call("hub.configure", { enabled: true, organization: "Example" });
    for (let i = 0; i < 100 && (await admin.call("hub.history.read", { name: "desk", session: chat.id })).items.length < 6; i++) await Bun.sleep(20);
    expect(await next()).toMatchObject({kind:"done",environment:"desk",session:chat.id,title:"Saturn",body:"A chat finished a turn."});
    await admin.call("hub.configure", { enabled:false,organization:"Example" });
    await admin.call("hub.configure", { enabled:true,organization:"Example" });
    for(let i=0;i<100 && !(await admin.call("hub.environments",{}))[0]?.online;i++) await Bun.sleep(20);
    await Bun.sleep(100);
    expect(got).toHaveLength(0);
    await expect(via("push.missed")).rejects.toThrow("unavailable");
    await stopWorker();
    cleanup.pop();
    const saved = await admin.call("hub.history.read", { name: "desk", session: chat.id });
    expect(saved.items.map((item) => item.kind)).toEqual(["user", "assistant", "user", "assistant", "user", "assistant"]);
    expect(saved.items.at(-1)).toMatchObject({ text: "echo: while disconnected" });
    expect(saved.items[1]).toMatchObject({ text: "echo: check the build" });
    await admin.call("hub.history.exclude", { name:"desk", session:chat.id, excluded:true });
    await expect(admin.call("hub.history.read",{name:"desk",session:chat.id})).rejects.toThrow("No saved transcript");
    expect(await admin.call("hub.history.list",{name:"desk"})).toEqual([]);
    expect(await admin.call("hub.history.list",{name:"desk",includeExcluded:true})).toEqual([{id:chat.id,title:"",at:0,excluded:true}]);
    await admin.call("hub.historySetting", { enabled: false });
    expect(await admin.call("hub.history.list", { name: "desk" })).toEqual([]);
    // Restart without opening the chat. The file is the only remaining source.
    const restarted = await start("worker");
    await admin.call("machines.add", { name: "cold", url: "ws://" + restarted.url, token: readToken(join(root, "worker")) });
    for (let i = 0; i < 100 && !(await admin.call("hub.environments", {})).some((e) => e.name === "cold" && e.online); i++) await Bun.sleep(20);
    await expect(admin.call("hub.historySaved", { enabled: true })).rejects.toThrow("Enable private history");
    await admin.call("hub.historySetting", { enabled: true });
    expect(await admin.call("hub.historySaved", {})).toBe(false);
    await expect(via("chat.cached", { id: chat.id, includeSaved: true })).rejects.toThrow("unavailable");
    expect(await admin.call("hub.history.list", { name: "cold" })).toEqual([]);
    await admin.call("hub.historySaved", { enabled: true });
    for (let i = 0; i < 100 && !(await admin.call("hub.history.list", { name: "cold" })).length; i++) await Bun.sleep(25);
    const recovered = await admin.call("hub.history.read", { name: "cold", session: chat.id });
    expect(recovered.items.at(-1)).toMatchObject({ kind: "assistant", text: "echo: while disconnected" });
    expect(recovered.items.every((item) => item.kind === "user" || item.kind === "assistant")).toBe(true);
    expect(await restarted.client.call("chat.statuses", {})).toEqual([]);
    await admin.call("hub.historySetting", { enabled: false });
    expect(await admin.call("hub.historySaved", {})).toBe(false);
    expect(await admin.call("hub.history.list", { name: "cold" })).toEqual([]);
    const token = await admin.call("hub.invite", { name: "Alice" });
    const bad = new SaturnClient("ws://" + url, token, false);
    await expect(bad.connect()).rejects.toThrow();
    bad.close();
    await expect(member.call("hub.join", { url: "http://example.org", token })).rejects.toThrow("HTTPS");
    const joined = await member.call("hub.join", { url: "http://" + url, token });
    expect(JSON.stringify(joined)).not.toContain(token);
    const created = await member.call("hub.issues", {
      action: "save",
      issue: {
        id: 0,
        version: 0,
        title: "Ship it",
        body: "Details",
        stage: "ready",
        labels: ["UI"],
        assignee: "Alice",
      },
    });
    const issue = created.issues[0];
    expect(issue.version).toBe(1);
    expect(created.organization).toBe("Example");
    const fresh = await member.call("hub.issues", { action: "poll", revision: created.revision });
    expect(fresh.unchanged).toBe(true);
    expect(fresh.issues).toEqual([]);
    const note = await member.call("hub.issues", { action: "comment", issue: issue.id, body: "Ready for review" });
    expect((await member.call("hub.issues", { action: "poll", revision: created.revision })).unchanged).toBe(false);
    expect(note.comments[0]).toMatchObject({ author: "Alice", body: "Ready for review" });
    await admin.call("hub.issues", { action: "comment", issue: issue.id, body: "Checking now" });
    const thread = await member.call("hub.issues", { action: "thread", issue: issue.id });
    expect(thread.comments.map((m) => m.author)).toEqual(["Alice", null]);
    expect(thread.issues[0].version).toBe(1);
    expect(thread.activity).toMatchObject([{version:1,author:"Alice",summary:"Created issue"}]);
    await expect(member.call("hub.issues", { action: "comment", issue: issue.id, body: "  " })).rejects.toThrow("409");
    const child = (
      await member.call("hub.issues", { action: "save", issue: { ...issue, id: 0, version: 0, title: "Child", parent: issue.id, priority: "urgent" } })
    ).issues[0];
    expect(child.priority).toBe("urgent");
    await expect(admin.call("hub.issues", { action: "save", issue: { ...issue, parent: child.id } })).rejects.toThrow("Circular");
    await expect(admin.call("hub.issues", { action: "save", issue: { ...child, parent: child.id } })).rejects.toThrow("Circular");
    await admin.call("hub.issues", { action: "save", issue: { ...issue, stage: "doing" } });
    await expect(member.call("hub.issues", { action: "save", issue })).rejects.toThrow("409");
    const history=(await member.call("hub.issues",{action:"thread",issue:issue.id})).activity!;
    expect(history).toHaveLength(2);
    expect(history[0]).toMatchObject({version:2,author:null,summary:"Changed status (Ready → In progress)"});
    expect((await member.call("hub.issues", { action: "list" })).issues.find((i) => i.id === issue.id)?.stage).toBe("doing");
    const draft = { id: 0, version: 0, title: "Roadmap", body: "## Deltagerliste", parent: null, task: String(issue.id) };
    const local = await admin.call("board.docs", { project: "alpha", request: { action: "save", page: draft } });
    expect((await admin.call("board.docs", { project: "beta", request: { action: "list" } })).pages).toHaveLength(0);
    await expect(member.call("hub.docs", { action: "read", id: local.page!.id })).rejects.toThrow("409");
    expect((await member.call("hub.docs", { action: "list" })).pages).toHaveLength(0);
    const shared = await member.call("hub.docs", { action: "save", page: draft });
    expect(shared.history[0].author).toBe("Alice");
    const page = shared.page!;
    expect((await admin.call("hub.docs", { action: "list", query: "deltager" })).pages[0].task).toBe(String(issue.id));
    const nested = await admin.call("hub.docs", { action: "save", page: { ...draft, parent: page.id } });
    await expect(admin.call("hub.docs", { action: "save", page: { ...page, parent: nested.page!.id } })).rejects.toThrow("nest");
    await expect(admin.call("hub.docs", { action: "remove", id: page.id, version: 1 })).rejects.toThrow("child");
    await expect(member.call("hub.docs", { action: "save", page: { ...page, parent: local.page!.id } })).rejects.toThrow("409");
    await admin.call("hub.docs", { action: "save", page: { ...page, body: "Next" } });
    await expect(member.call("hub.docs", { action: "save", page })).rejects.toThrow("409");
    const original = await member.call("hub.docs", { action: "read", id: page.id, version: 1 });
    expect(original.history).toHaveLength(2);
    expect(original.page).toEqual(page);
    await member.call("hub.docs", { action: "remove", id: nested.page!.id, version: 1 });
    await expect(member.call("hub.docs", { action: "read", id: nested.page!.id, version: 1 })).rejects.toThrow("409");
    await admin.call("hub.configure", { enabled: false, organization: "Example" });
    expect(await admin.call("hub.environments", {})).toEqual([]);
    await expect(via("hello")).rejects.toThrow("unavailable");
    await expect(member.call("hub.issues", { action: "list" })).rejects.toThrow("401");
    await admin.call("hub.configure", { enabled: true, organization: "Example" });
    await admin.call("hub.revoke", { name: "Alice" });
    await expect(member.call("hub.docs", {action:"list"})).rejects.toThrow("401");
    expect((await admin.call("hub.issues", { action: "list" })).issues[0].assignee).toBe("");
    expect((await admin.call("hub.issues",{action:"thread",issue:issue.id})).activity?.[0]).toMatchObject({version:3,author:null,summary:"Removed assignee when membership ended"});
    await expect(member.call("hub.issues", { action: "list" })).rejects.toThrow("401");
    expect((await member.call("hub.leave", {})).joined).toBeNull();
  } finally {
    if (previousClaude === undefined) delete process.env.CLAUDE_CONFIG_DIR;
    else process.env.CLAUDE_CONFIG_DIR = previousClaude;
    if (old === undefined) delete process.env.SATURN_HOME;
    else process.env.SATURN_HOME = old;
    for (const stop of cleanup.reverse()) await stop();
    rmSync(root, { recursive: true, force: true });
  }
}, 20000);

test("only an approved root chat can delegate to personal worker worktrees", async () => {
  const root = mkdtempSync(join(tmpdir(), "saturn-pool-"));
  const old = process.env.SATURN_HOME,
    claude = process.env.CLAUDE_CONFIG_DIR;
  const cleanup: (() => Promise<void>)[] = [];
  async function machine(name: string) {
    const home = join(root, name),
      repo = join(home, "repo");
    process.env.SATURN_HOME = home;
    process.env.CLAUDE_CONFIG_DIR = join(home, "claude");
    mkdirSync(join(home, "config"), { recursive: true });
    mkdirSync(repo);
    writeFileSync(join(repo,"saturn.toml"),`setup = ["if test -f ${home}/delay; then sleep 1; fi"]\n`);
    for (const args of [
      ["init", "-b", "main"],
      ["add","saturn.toml"],
      ["-c", "user.name=Demo", "-c", "user.email=test@example.com", "-c", "commit.gpgSign=false", "commit", "--allow-empty", "-m", "init"],
    ]) {
      expect(Bun.spawnSync(["git", ...args], { cwd: repo }).exitCode).toBe(0);
    }
    writeFileSync(
      join(home, "config", "config.toml"),
      '[agents.fake]\nrun = "' + join(import.meta.dirname, "fake-claude.mjs") + ' --model {model} {prompt}"\nchat = "claude"\n',
    );
    const daemon = await spawnDaemon(),
      url = "ws://127.0.0.1:" + daemon.port,
      token = readToken(home);
    const client = new SaturnClient(url, token, false);
    cleanup.push(async () => {
      client.close();
      await daemon.close();
    });
    await client.connect();
    const project = await client.call("projects.add", { paths: [repo], name: "Demo" });
    return { name, url, token, client, project, repo, home, daemon };
  }
  try {
    const host = await machine("hub"),
      workers = [await machine("one"), await machine("two")];
    const c = host.client;
    await c.call("hub.configure", { enabled: true, organization: "Demo" });
    for (const { name, url, token } of workers) await c.call("machines.add", { name, url, token });
    for (let i = 0; i < 100 && (await c.call("hub.environments", {})).filter((x) => x.online).length < 2; i++) await Bun.sleep(20);
    const start = () => c.call("compose.start", { projectId: host.project.id, agent: "fake", model: "m", prompt: "lead", view: "chat" });
    const parent = (await start()).id;
    const brief = { parent, prompt: "review this" };
    await expect(c.call("workers.start", brief)).rejects.toThrow("No workers");
    await c.call("workers.configure", { parent, targets: workers.map((w) => ({ machine: w.name, projectId: w.project.id, agent: "fake", model: "m" })) });
    writeFileSync(join(workers[0].home,"delay"),"");
    const jobs = await Promise.all([c.call("workers.start", brief), c.call("workers.start", brief)]);
    const booting=jobs.find(j=>j.machine==="one")!;
    expect((await workers[0].client.call("workers.capacity",{})).active).toBe(1);
    expect((await c.call("workers.result",{parent,job:booting.job})).task.status).toBe("running");
    expect(new Set(jobs.map((j) => j.machine)).size).toBe(2);
    for (const j of jobs) {
      const worker = workers.find((w) => w.name === j.machine)!;
      const s = (await worker.client.call("sessions.list", {})).find((s) => s.id === j.session)!;
      expect(s.cwd).not.toBe(worker.repo);
      expect(s.access).toBe("ask");
      const result = await c.call("workers.result", { parent, job: j.job, wait: 5 });
      expect(result.task.result).toBe("echo: review this");
    }
    rmSync(join(workers[0].home,"delay"));
    const targets = workers.map((w) => ({ machine: w.name, projectId: w.project.id, agent: "fake", model: "m", limit: 1 }));
    const reply = {parent,job:jobs[0].job,prompt:"follow up"};
    await expect(c.call("workers.send",reply)).rejects.toThrow("disabled");
    await c.call("workers.configure",{parent,targets:targets.map(t=>({...t,followups:true}))});
    await expect(c.call("workers.send",{...reply,job:jobs[0].session})).rejects.toThrow("Unknown worker job");
    expect(await c.call("workers.send",reply)).toBe(true);
    expect((await c.call("workers.result",{parent,job:reply.job,wait:5})).task.result).toBe("echo: follow up");
    expect(await c.call("workers.jobs",{parent})).toHaveLength(2);
    await expect(c.call("workers.configure", { parent, targets: [{ ...targets[0], limit: 0 }] })).rejects.toThrow("limit");
    await c.call("workers.configure", { parent, targets });
    const waiting = await c.call("workers.start", { parent, machine: "one", prompt: "tool" });
    expect(waiting.machine).toBe("one");
    await c.call("workers.configure",{parent,targets:targets.map(t=>({...t,followups:true}))});
    await expect(c.call("workers.send",{...reply,job:waiting.job})).rejects.toThrow("busy");
    await expect(c.call("workers.send",{...reply,job:jobs.find(j=>j.machine==="one")!.job})).rejects.toThrow("capacity");
    await expect(c.call("workers.start", { ...brief, machine: "one" })).rejects.toThrow("capacity");
    const second = await c.call("workers.start", { parent, prompt: "tool" });
    expect(second.machine).toBe("two");
    await expect(c.call("workers.start", brief)).rejects.toThrow("capacity");
    await c.call("workers.configure", { parent, targets: [targets[0], { ...targets[1], limit: 2 }] });
    const spare = await c.call("workers.start", brief);
    expect(spare.machine).toBe("two");
    expect((await c.call("workers.result", { parent, job: spare.job, wait: 5 })).task.result).toBe("echo: review this");
    const listed = await c.call("workers.jobs", { parent });
    expect(listed).toHaveLength(5);
    expect(listed).toContainEqual({ job: spare.job, machine: "two", session: spare.session });
    // With one approval pending on each machine, limits of 4 and 8 leave 3 and 7 slots.
    await c.call("workers.configure", {
      parent,
      targets: [
        { ...targets[0], limit: 4 },
        { ...targets[1], limit: 8 },
      ],
    });
    const batch = await Promise.all(Array.from({ length: 10 }, (_, n) => c.call("workers.start", { parent, prompt: "tool batch " + n })));
    expect(batch.filter((j) => j.machine === "one")).toHaveLength(3);
    expect(batch.filter((j) => j.machine === "two")).toHaveLength(7);
    expect(new Set(batch.map((j) => j.session)).size).toBe(10);
    await expect(c.call("workers.start", brief)).rejects.toThrow("capacity");
    const queued = c.call("workers.start", { ...brief, wait: 5 });
    await Bun.sleep(200);
    const approval = (await workers[0].client.call("chat.statuses", {})).find((s) => s.sessionId === waiting.session)!.approvals[0];
    await workers[0].client.call("chat.approve", { id: waiting.session, approval: approval.id, decision: "deny" });
    const resumed = await queued;
    expect(resumed.machine).toBe("one");
    await c.call("workers.result", { parent, job: resumed.job, wait: 5 });
    const other = (await start()).id;
    expect(await c.call("workers.jobs", { parent: other })).toEqual([]);
    await expect(c.call("workers.result", { parent: other, job: jobs[0].job })).rejects.toThrow();
    await expect(c.call("workers.send",{...reply,parent:other})).rejects.toThrow();
    const revoked = c.call("workers.start", { ...brief, machine: "two", wait: 5 }).then(
      () => "started",
      (e: Error) => e.message,
    );
    await Bun.sleep(200);
    await c.call("workers.configure", { parent, targets: [] });
    expect(await revoked).toContain("access changed");
    expect(await c.call("workers.jobs", { parent })).toEqual([]);
    await expect(c.call("workers.send",reply)).rejects.toThrow();
    await expect(c.call("workers.start", brief)).rejects.toThrow("No approved");
    await expect(c.call("workers.result", { parent, job: jobs[0].job })).rejects.toThrow();
    await c.call("workers.configure", { parent, targets: workers.map((w) => ({ machine: w.name, projectId: w.project.id, agent: "fake", model: "m" })) });
    await c.call("hub.configure", { enabled: false, organization: "Demo" });
    await c.call("hub.configure", { enabled: true, organization: "Demo" });
    expect(await c.call("workers.list", { parent })).toEqual([]);

    // Simulate a restart with both a pending job and a crash after a durable claim.
    for (let i = 0; i < 100 && !(await c.call("hub.environments", {})).every((x) => x.online); i++) await Bun.sleep(20);
    const blocked = [{ ...targets[0], limit: 32, minFreeMiB: 16777216 }];
    await c.call("workers.configure", { parent, targets: blocked });
    await expect(c.call("workers.start", brief)).rejects.toThrow("capacity");
    const git = (cwd: string, ...args: string[]) => {
      const proc = Bun.spawnSync(["git", "-c", "user.name=Demo", "-c", "user.email=test@example.com", "-c", "commit.gpgSign=false", ...args], { cwd });
      expect(proc.exitCode).toBe(0);
      return proc.stdout.toString().trim();
    };
    git(host.repo, "commit", "--allow-empty", "-m", "shared revision");
    const base = git(host.repo, "rev-parse", "HEAD");
    await expect(c.call("workers.start", { ...brief, sameCommit: true })).rejects.toThrow("requested commit");
    const pending = await c.call("workers.enqueue", { parent, prompt: "durable test", sameCommit: true });
    expect(pending.base).toBe(base);
    git(workers[0].repo, "fetch", host.repo, "HEAD");
    git(host.repo, "commit", "--allow-empty", "-m", "newer revision");
    const uncertain = await c.call("workers.enqueue", { parent, prompt: "interrupted test" });
    const cancel = await c.call("workers.enqueue", { parent, prompt: "cancel me" });
    await expect(c.call("workers.cancel", { parent: other, ...cancel })).rejects.toThrow();
    await c.call("workers.cancel", { parent, ...cancel });
    expect(await c.call("workers.pending", { parent })).toHaveLength(2);
    expect(await c.call("workers.pending", { parent: other })).toEqual([]);
    await host.daemon.close();
    const db = new Database(join(host.home, "state", "saturn.db"));
    db.run("update worker_queue set state='launching',prompt='',machine='one' where job=?", [uncertain.job]);
    db.close();
    process.env.SATURN_HOME = host.home;
    process.env.CLAUDE_CONFIG_DIR = join(host.home, "claude");
    const restart = await spawnDaemon();
    const r = new SaturnClient("ws://127.0.0.1:" + restart.port, host.token, false);
    cleanup.push(async () => {
      r.close();
      await restart.close();
    });
    await r.connect();
    expect((await r.call("workers.queue", { parent })).map((x) => x.state)).toEqual(["paused", "check"]);
    expect(await r.call("workers.pending", { parent })).toEqual([]);
    const previous = (await r.call("workers.queue", { parent }))[0].previous;
    expect(previous).toEqual([{ machine: "one", projectId: targets[0].projectId, agent: "fake", model: "m" }]);
    await expect(r.call("workers.resume", { parent, ...pending })).rejects.toThrow("access");
    await r.call("workers.configure", { parent, targets: [{ ...targets[0], limit: 32, model: "different" }] });
    await expect(r.call("workers.resume", { parent, ...pending })).rejects.toThrow("original");
    await r.call("workers.configure", { parent, targets: [{ ...targets[0], limit: 32 }] });
    await expect(r.call("workers.resume", { parent, ...uncertain })).rejects.toThrow();
    expect((await r.call("workers.queue", { parent }))[0].state).toBe("paused");
    await r.call("workers.resume", { parent, ...pending });
    for (let i = 0; i < 100 && (await r.call("workers.queue", { parent }))[0].state !== "launched"; i++) await Bun.sleep(50);
    const entries = await r.call("workers.queue", { parent });
    expect(entries[0]).toMatchObject({ state: "launched", prompt: "", machine: "one" });
    expect(entries[1].state).toBe("check");
    expect(entries[0].base).toBe(base);
    const launched = (await workers[0].client.call("sessions.list", {})).find(s => s.id === entries[0].session)!;
    expect(git(launched.cwd, "rev-parse", "HEAD")).toBe(base);
    const finished = await r.call("workers.result", { parent, ...pending, wait: 5 });
    expect(finished.task.result).toBe("echo: durable test");
    expect(finished.task.checkout).toEqual({commit:base,dirty:false});
    writeFileSync(join(launched.cwd, "private-filename"), "local-only");
    expect((await r.call("workers.result", {parent, ...pending})).task.checkout).toEqual({commit:base,dirty:true});
    expect((await workers[0].client.call("sessions.list", {})).filter((s) => s.title === "durable test")).toHaveLength(1);
  } finally {
    if (old === undefined) delete process.env.SATURN_HOME;
    else process.env.SATURN_HOME = old;
    if (claude === undefined) delete process.env.CLAUDE_CONFIG_DIR;
    else process.env.CLAUDE_CONFIG_DIR = claude;
    for (const stop of cleanup.reverse()) await stop();
    rmSync(root, { recursive: true, force: true });
  }
}, 30000);

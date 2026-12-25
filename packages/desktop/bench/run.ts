// Measures the real desktop window (saturn-desktop, WebKitGTK) against a throwaway saturnd: start-up, memory, frames.
// SATURN_BIN_DIR holds release builds of saturnd and saturn-desktop, SATURN_UI a vite build. Run it with a
// WAYLAND_DISPLAY to draw on, for example a headless weston. Usage: bun run.ts [out.json] [runs]
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { SaturnClient } from "@saturn/protocol/client";
import { readToken } from "../../../tests/saturnd.ts";
import { frames, memory, transcript } from "./common.ts";

const bin = process.env.SATURN_BIN_DIR ?? resolve(import.meta.dirname, "../../../target/release");
const ui = process.env.SATURN_UI ?? resolve(import.meta.dirname, "../dist");
const fake = resolve(import.meta.dirname, "../../../tests/fake-claude.mjs");
const out = process.argv[2] ?? "bench.json";
const runs = Number(process.argv[3] ?? 5);

interface Report {
  name: string;
  at: number;
  ms?: number;
  nodes?: number;
  idle?: number[];
  scroll?: number[];
  typing?: number[];
  travelled?: number;
  height?: number;
  drift?: number;
  count?: number;
  added?: boolean;
  ordered?: boolean;
}
interface Scenario {
  name: string;
  messages: number;
  blank?: boolean;
}
const scenarios: Scenario[] = [
  { name: "blank", messages: 0, blank: true },
  { name: "empty", messages: 0 },
  { name: "100", messages: 100 },
  { name: "1000", messages: 1000 },
  { name: "10000", messages: 10_000 },
].filter((s) => !process.env.ONLY || process.env.ONLY.split(",").includes(s.name));

async function daemon(env: Record<string, string | undefined>) {
  const proc = Bun.spawn([join(bin, "saturnd"), "--host", "127.0.0.1", "--port", "0"], { env, stdout: "pipe", stderr: "ignore" });
  const reader = proc.stdout.getReader();
  let text = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (done) throw new Error(`saturnd exited: ${text}`);
    text += new TextDecoder().decode(value);
    const m = /listening on 127\.0\.0\.1:(\d+)/.exec(text);
    if (m) return { proc, url: `ws://127.0.0.1:${m[1]}` };
  }
}

async function run(s: Scenario) {
  const root = mkdtempSync(join(tmpdir(), "saturn-bench-"));
  const home = join(root, "saturn");
  const repo = join(root, "demo");
  for (const d of [join(home, "config"), repo, join(root, "home")]) mkdirSync(d, { recursive: true });
  const env = { ...process.env, HOME: join(root, "home"), SATURN_HOME: home, CLAUDE_CONFIG_DIR: join(root, "claude"), XDG_DATA_HOME: join(root, "data"), XDG_CACHE_HOME: join(root, "cache"), XDG_CONFIG_HOME: join(root, "xdg") };
  writeFileSync(join(home, "config", "config.toml"), `[daemon]\nshell = "/bin/sh"\nname = "bench"\n\n[agents.fake]\nrun = "${fake} --model {model} {prompt}"\nchat = "claude"\n\n[update]\nrepo = "${repo}"\nagents = false\n`);
  execFileSync("git", ["init", "-q", "-b", "main"], { cwd: repo });
  execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "init"], { cwd: repo });

  let d = await daemon(env);
  const token = readToken(home);
  if (s.messages) {
    const client = new SaturnClient(d.url, token, false);
    await client.connect();
    const project = await client.call("projects.add", { paths: [repo] });
    await client.call("compose.start", { projectId: project.id, agent: "fake", model: "m", view: "chat", prompt: "hi" });
    const dir = join(root, "claude", "projects", "fake");
    let file = "";
    while (!file) {
      await Bun.sleep(200);
      const [x] = await client.call("sessions.list", {});
      if (x?.ref) file = join(dir, `${x.ref}.jsonl`);
    }
    await Bun.sleep(500);
    d.proc.kill("SIGTERM");
    await d.proc.exited;
    writeFileSync(file, transcript(s.messages));
    d = await daemon(env);
  }

  const page = join(root, "ui");
  cpSync(ui, page, { recursive: true });
  cpSync(join(import.meta.dirname, "probe.js"), join(page, "probe.js"));

  const seen = new Map<string, Report & { mb: Record<string, number> }>();
  const finished = Promise.withResolvers<void>();
  let pid = 0;
  const cors = { "Access-Control-Allow-Origin": "*" };
  const server = Bun.serve({
    port: 0,
    hostname: "127.0.0.1",
    fetch: async (req) => {
      if (req.method === "GET") return Response.json({ messages: s.messages, blank: !!s.blank }, { headers: cors });
      const r = (await req.json()) as Report;
      seen.set(r.name, { ...r, mb: memory(pid) });
      if (r.name === "done") finished.resolve();
      return new Response("ok", { headers: cors });
    },
  });
  const probe = `<script type="module" src="./probe.js?report=http://127.0.0.1:${server.port}/"></script>`;
  const index = join(page, "index.html");
  const html = readFileSync(index, "utf8");
  writeFileSync(index, s.blank ? `<!doctype html><title>blank</title><p>blank</p>${probe}` : html.replace("</body>", `${probe}</body>`));

  const started = Date.now();
  const app = Bun.spawn([join(bin, "saturn-desktop")], { env: { ...env, SATURN_URL: d.url, SATURN_TOKEN: token, SATURN_UI: page }, stdout: "ignore", stderr: "inherit" });
  pid = app.pid;
  const timeout = setTimeout(() => finished.reject(new Error(`${s.name}: no answer; saw ${[...seen.keys()]}`)), 240_000);
  try {
    await finished.promise;
    const g = (k: string) => seen.get(k);
    const f = (xs?: number[]) => xs && frames(xs);
    return {
      startMs: g("usable")!.at - started,
      openMs: g("opened")?.ms,
      nodes: g("opened")?.nodes,
      idle: f(g("scrolled")?.idle),
      scroll: f(g("scrolled")?.scroll),
      travelled: g("scrolled")?.travelled,
      height: g("scrolled")?.height,
      read: g("read") && { drift: g("read")!.drift, count: g("read")!.count, added: g("read")!.added, ordered: g("read")!.ordered },
      typing: f(g("typed")?.typing),
      mbSettled: g("settled")?.mb ?? g("done")!.mb,
      mbDone: g("done")!.mb,
      daemonMb: memory(d.proc.pid),
    };
  } finally {
    clearTimeout(timeout);
    app.kill();
    d.proc.kill("SIGTERM");
    await Promise.all([app.exited, d.proc.exited]);
    server.stop(true);
    rmSync(root, { recursive: true, force: true });
  }
}

const results: Record<string, unknown[]> = {};
for (const s of scenarios) {
  results[s.name] = [];
  for (let i = 0; i < runs; i++) {
    const r = await run(s);
    results[s.name].push(r);
    console.log(s.name, i, JSON.stringify(r));
    writeFileSync(out, JSON.stringify(results, null, 1));
  }
}

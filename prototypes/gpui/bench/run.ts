// Measures the prototype as packages/desktop/bench/run.ts measures Saturn's window. Build the app and the plugins first, as
// README.md says, and run it in `nix develop` with a WAYLAND_DISPLAY to draw on. Usage: bun run.ts [out.json] [runs]
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { frames, memory, transcript } from "../../../packages/desktop/bench/common.ts";

const root = resolve(import.meta.dirname, "..");
const bin = join(root, "target/release/saturn-gpui");
const same = join(root, "bench/same-chat/target/release/libsame_chat.so");
const other = join(root, "examples/chat-terminal/target/release/libchat_terminal.so");
const sysroot = Bun.spawnSync(["rustc", "--print", "sysroot"]).stdout.toString().trim();
const libs = [join(root, "target/release"), join(sysroot, "lib"), process.env.LD_LIBRARY_PATH].filter(Boolean).join(":");
const out = process.argv[2] ?? "bench.json";
const runs = Number(process.argv[3] ?? 5);

interface Report {
  name: string;
  at: number;
  ms?: number;
  cpu?: number;
  idle?: number[];
  scroll?: number[];
  typing?: number[];
}
interface Scenario {
  name: string;
  mode: "blank" | "own" | "plugin";
  messages: number;
}
const scenarios: Scenario[] = [
  { name: "blank", mode: "blank", messages: 0 },
  { name: "own-100", mode: "own", messages: 100 },
  { name: "plugin-100", mode: "plugin", messages: 100 },
  { name: "own-10000", mode: "own", messages: 10_000 },
  { name: "plugin-10000", mode: "plugin", messages: 10_000 },
].filter((s) => !process.env.ONLY || process.env.ONLY.split(",").includes(s.name)) as Scenario[];

async function run(s: Scenario) {
  const tmp = mkdtempSync(join(tmpdir(), "saturn-gpui-bench-"));
  const plugins = join(tmp, "plugins");
  mkdirSync(plugins);
  writeFileSync(join(plugins, "choices.json"), JSON.stringify({ slots: { chat: "chat.so" }, known: ["chat.so"] }));
  if (s.mode === "plugin") copyFileSync(same, join(plugins, "chat.so"));
  const file = join(tmp, "chat.jsonl");
  writeFileSync(file, transcript(s.messages));
  const seen = new Map<string, Report & { mb: Record<string, number> }>();
  const started = Date.now();
  const app = Bun.spawn([bin, "--sample", file], {
    env: { ...process.env, SATURN_GPUI_BENCH: "1", SATURN_GPUI_MODE: s.mode, SATURN_GPUI_PLUGINS: plugins, LD_LIBRARY_PATH: libs },
    stdout: "pipe",
    stderr: "inherit",
  });
  const timeout = setTimeout(() => app.kill(), 120_000);
  let swapped = 0;
  try {
    let text = "";
    const decoder = new TextDecoder();
    for await (const chunk of app.stdout) {
      text += decoder.decode(chunk, { stream: true });
      const lines = text.split("\n");
      text = lines.pop()!;
      for (const line of lines) {
        const r = JSON.parse(line) as Report;
        if (r.name === "replaced" && !swapped) continue;
        seen.set(r.name, { ...r, mb: memory(app.pid) });
        if (r.name === "done" && s.mode !== "blank") {
          swapped = Date.now();
          copyFileSync(other, join(plugins, "chat.so"));
        } else if (r.name === "done" || r.name === "replaced") app.kill();
      }
    }
    if (!seen.has("done")) throw new Error(`${s.name}: stopped early; saw ${[...seen.keys()]}`);
    const g = (k: string) => seen.get(k);
    const f = (xs?: number[]) => xs && frames(xs);
    const scrolled = g("scrolled");
    return {
      startMs: g("usable")!.at - started,
      openMs: g("opened")?.ms,
      idle: f(scrolled?.idle),
      scroll: f(scrolled?.scroll),
      cpuPerFrame: scrolled && scrolled.cpu! / scrolled.scroll!.length,
      typing: f(g("typed")?.typing),
      replaceMs: g("replaced") && g("replaced")!.at - swapped,
      mbSettled: g("settled")?.mb ?? g("done")!.mb,
      mbDone: g("done")!.mb,
      mbReplaced: g("replaced")?.mb,
    };
  } finally {
    clearTimeout(timeout);
    app.kill();
    await app.exited;
    rmSync(tmp, { recursive: true, force: true });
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

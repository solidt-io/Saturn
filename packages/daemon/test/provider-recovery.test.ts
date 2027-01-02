import { test, expect } from "bun:test";
import { Database } from "bun:sqlite";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { CatalogService } from "../src/catalog.ts";
import { ChatService } from "../src/chat.ts";
import { saturnPaths } from "../src/home.ts";

test("private Codex uses the shared index, retries a failed process and stops cleanly", async () => {
  const root = mkdtempSync(join(tmpdir(), "sat-provider-"));
  const paths = saturnPaths(root);
  const db = new Database(":memory:");
  const catalog = new CatalogService(db, paths);
  const chats = new ChatService(catalog, () => {}, paths);
  try {
    const home = join(root, "private"),
      binary = join(root, "fake");
    const other = join(root, "other");
    mkdirSync(other);
    symlinkSync(join(root, "sessions"), join(other, "sessions"));
    mkdirSync(home);
    mkdirSync(join(root, "sessions"));
    symlinkSync(join(root, "sessions"), join(home, "sessions"));
    mkdirSync(paths.config, { recursive: true });
    writeFileSync(
      join(paths.config, "config.toml"),
      `[agents.personal]\nhome = "${home}"\nrun = "${binary}"\nchat = "codex"\n[agents.other]\nhome = "${other}"\nrun = "${binary}"\nchat = "codex"\n`,
    );
    writeFileSync(binary, "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    catalog.saveProject({
      id: "demo",
      name: "demo",
      repos: [{ name: "repo", path: root }],
      wiki: null,
      hidden: [],
      createdAt: 1,
    });
    const { id, ref } = chats.startSession({
      projectId: "demo",
      agent: "personal",
      prompt: "Hello",
      view: "chat",
    });
    expect(ref).toBeNull();
    for (let i = 0; i < 100 && catalog.session(id).status === "running"; i++) await Bun.sleep(10);
    expect(catalog.session(id).status).toBe("idle");
    expect(chats.loadedIds()).not.toContain(id);
    catalog.saveSession({ ...catalog.session(id), ref: "missing" });
    writeFileSync(
      binary,
      `#!/usr/bin/env bun
import {createInterface} from "node:readline";
const other = process.env.CODEX_HOME==="${other}";
if((!other && process.env.CODEX_HOME!=="${home}") || process.env.CODEX_SQLITE_HOME!=="${root}") process.exit(2);
for await(const line of createInterface({input:process.stdin})){
 const {method,id,params}=JSON.parse(line);
 if(!id)continue;
 if(method==="thread/resume")console.log(JSON.stringify({id,error:{message:"no rollout found for thread id missing"}}));
 else if(method==="turn/start"){
   if(params.input[0].text!=="next")process.exit(3);
   console.log(JSON.stringify({id,result:{}}));
   console.log(JSON.stringify({method:"item/started",params:{item:{id:"user",type:"userMessage",content:params.input}}}));
 }
 else console.log(JSON.stringify({id,result:{thread:{id:other?"other-id":"actual",turns:[]}}}));
}`,
    );
    chats.state(id);
    for (let i = 0; i < 100 && catalog.session(id).ref !== "actual"; i++) await Bun.sleep(10);
    expect(catalog.session(id).ref).toBe("actual");
    expect(chats.isBusy(id)).toBe(false);
    chats.sendText(id, "next");
    for (let i = 0; i < 150 && !chats.transcript(id).includes("next"); i++) await Bun.sleep(10);
    expect(catalog.session(id).status).toBe("running");
    chats.stop(id);
    expect(catalog.session(id).status).toBe("idle");

    // A real conversation with missing native history must not be silently replaced.
    expect(chats.state(id).items.some((item) => item.kind === "user")).toBe(true);
    for (let i = 0; i < 150 && chats.loadedIds().includes(id); i++) await Bun.sleep(10);
    expect(chats.loadedIds()).not.toContain(id);
    expect(catalog.session(id).ref).toBe("actual");
    expect(chats.transcript(id)).toContain("next");

    // Switch profiles, then reopen before the first prompt creates a rollout.
    await chats.handle("chat.switch", { id, agent: "other" });
    for (let attempt = 0; attempt < 2; attempt++) {
      chats.state(id);
      for (let i = 0; i < 150 && !chats.state(id).ready; i++) await Bun.sleep(10);
      expect(catalog.session(id).ref).toBe("other-id");
      expect(catalog.session(id).refs.personal).toBe("actual");
      expect(chats.transcript(id)).toContain("next");
      expect(chats.isBusy(id)).toBe(false);
      chats.stop(id);
    }
  } finally {
    chats.close();
    db.close();
    rmSync(root, { recursive: true, force: true });
  }
});

test("stopping Claude during a tool call clears Working and preserves the interrupted tool on reopen", async () => {
  const root = mkdtempSync(join(tmpdir(), "sat-interrupted-"));
  const paths = saturnPaths(root);
  const db = new Database(":memory:");
  const catalog = new CatalogService(db, paths);
  const busy: boolean[] = [];
  const chats = new ChatService(
    catalog,
    (event, data) => {
      if (event === "chat.status") busy.push((data as { busy: boolean }).busy);
    },
    paths,
  );
  try {
    mkdirSync(paths.config, { recursive: true });
    const fake = join(import.meta.dirname, "../../../tests/fake-claude.mjs");
    writeFileSync(
      join(paths.config, "config.toml"),
      `[agents.fake]\nhome = "${root}"\nrun = "${fake}"\nchat = "claude"\n`,
    );
    catalog.saveProject({
      id: "demo",
      name: "demo",
      repos: [{ name: "repo", path: root }],
      wiki: null,
      hidden: [],
      createdAt: 1,
    });
    const { id } = chats.startSession({
      projectId: "demo",
      agent: "fake",
      prompt: "do the steps",
      view: "chat",
    });
    const running = () =>
      chats.state(id).items.some((item) => item.kind === "tool" && item.status === "running");
    for (let i = 0; i < 150 && !running(); i++) await Bun.sleep(10);
    expect(running()).toBe(true);
    expect(busy.at(-1)).toBe(true);
    chats.stop(id);
    expect(busy.at(-1)).toBe(false);
    expect(catalog.session(id).status).toBe("idle");
    expect(chats.state(id).busy).toBe(false);
    expect(running()).toBe(false);
    expect(chats.state(id).items.some((item) => item.kind === "tool" && item.status === "error")).toBe(true);
  } finally {
    chats.close();
    db.close();
    rmSync(root, { recursive: true, force: true });
  }
});

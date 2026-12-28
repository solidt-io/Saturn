import { expect, test } from "bun:test";
import { mkdtempSync, rmSync, symlinkSync, writeFileSync, linkSync } from "node:fs";
import { join } from "node:path";
import register from "../crates/saturn-chat/src/pi-extension.ts";

function policy(mode, builtin = true) {
  let hook;
  let calls = 0;
  register({
    registerFlag() {},
    getFlag: () => mode,
    getAllTools: () => ["read", "write", "edit", "bash"].map(name => ({
      name, sourceInfo: { source: builtin ? "builtin" : "extension", path: "builtin:" + name },
    })),
    on(event, handler) { if (event === "tool_call") hook = handler; },
    registerMcpServer() {},
  });
  return {
    calls: () => calls,
    run: (toolName, path, approve = false) => hook({ toolName, input: { path } }, {
      cwd: process.cwd(), ui: { confirm: async () => { calls++; return approve; } },
    }),
  };
}

test("Pi Ask confirms writes and lets the user decline commands", async () => {
  const ask = policy("ask");
  expect(await ask.run("read", "README.md")).toBeUndefined();
  expect(await ask.run("write", "file")).toMatchObject({ block: true });
  expect(await ask.run("bash", "", true)).toBeUndefined();
  expect(ask.calls()).toBe(2);
  expect(await policy("full").run("bash", "")).toBeUndefined();
});

test("Pi Auto edits applies only to built-in tools and paths inside the workspace", async () => {
  const dir = mkdtempSync(join(process.cwd(), ".saturn-policy-"));
  try {
    const file = join(dir, "file");
    writeFileSync(file, "");
    const auto = policy("auto");
    expect(await auto.run("edit", file)).toBeUndefined();
    expect(await auto.run("write", join(dir, "new", "file"))).toBeUndefined();
    expect(auto.calls()).toBe(0);
    expect(await auto.run("bash", "")).toMatchObject({ block: true });
    expect(await auto.run("write", "../outside")).toMatchObject({ block: true });
    expect(await policy("auto", false).run("read", file)).toMatchObject({ block: true });
    expect(await policy("auto", false).run("edit", file)).toMatchObject({ block: true });
    symlinkSync("../../../missing", join(dir, "dangling"));
    expect(await auto.run("write", join(dir, "dangling"))).toMatchObject({ block: true });
    symlinkSync("../..", join(dir, "outside"));
    expect(await auto.run("write", join(dir, "outside", "new"))).toMatchObject({ block: true });
    linkSync(file, join(dir, "hardlink"));
    expect(await auto.run("edit", file)).toMatchObject({ block: true });
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test("Pi planning never authorizes shell, write or third-party tools", async () => {
  const plan=policy("readonly");
  expect(await plan.run("read","notes")).toBeUndefined();
  for(const name of ["bash","write","edit","other"])expect(await plan.run(name,"notes",true)).toMatchObject({block:true});
  expect(plan.calls()).toBe(0);
});

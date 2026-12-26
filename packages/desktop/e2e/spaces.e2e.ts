import { test, expect } from "bun:test";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { chromium, type Page } from "playwright";
import { SaturnClient } from "@saturn/protocol/client";
import { spawnDaemon, readToken } from "../../../tests/saturnd.ts";

test("Spaces shares tasks and versioned docs between web and desktop clients", async () => {
  const dir = mkdtempSync(join(tmpdir(), "spaces-e2e-"));
  const binary = process.env.SPACES_BINARY ?? resolve(import.meta.dirname, "../../../target/debug/saturn-spaces");
  const cli = (...args: string[]) => execFileSync(binary, ["--data", dir, ...args], { encoding: "utf8" }).trim();
  cli("init", "Demo");
  const alice = cli("invite", "Alice");
  const bob = cli("invite", "Bob");
  const server = Bun.spawn([binary, "--data", dir, "serve", "127.0.0.1:0"], { stderr: "pipe" });
  const browser = await chromium.launch({
    args: ["--allow-file-access-from-files"],
    executablePath: process.env.SATURN_E2E_EXECUTABLE,
  });
  try {
    const url = new TextDecoder().decode((await server.stderr.getReader().read()).value).match(/http:\/\/127\.0\.0\.1:\d+/)![0];
    expect(
      (
        await fetch(url + "/hub/docs", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: '{"action":"list"}',
        })
      ).status,
    ).toBe(401);
    expect(
      (
        await fetch(url + "/hub/docs", {
          method: "POST",
          headers: { "Content-Type": "application/json", Authorization: "Bearer " + alice },
          body: '{"action":"list","project":"private"}',
        })
      ).status,
    ).toBe(422);
    expect((await fetch(url + "/rpc")).status).toBe(404);
    const errors: string[] = [];
    async function login(token: string, file = false, link = url) {
      const page = await browser.newPage();
      page.setDefaultTimeout(5000);
      page.on("pageerror", (error) => {
        console.error(error.message);
        errors.push(error.message);
      });
      await page.goto(file ? "file://" + resolve(import.meta.dirname, "../dist-spaces/index.html") : link);
      if (file) await page.getByLabel("Server").fill(url);
      await page.getByLabel("Member key").fill(token);
      await page.getByText("Connect", { exact: true }).click();
      if (link === url) await page.getByText("New issue", { exact: true }).waitFor();
      return page;
    }
    const button = (p: Page, name: string) => p.getByRole("button", { name, exact: true });
    const a = await login(alice);
    await button(a, "New issue").click();
    await a.getByLabel("Title", { exact: true }).fill("Ship release");
    await button(a, "Save").click();
    await a.locator("[data-issue='1']").click();
    await button(a, "Linked docs").click();
    await button(a, "New page").click();
    await a.getByLabel("Page title").fill("Handbook");
    await a
      .getByLabel("Markdown", { exact: true })
      .fill(
        "## Ready\n\n**Checklist**\n\n| A | B |\n| --- | --- |\n| one | two |\n\n<script>alert(1)</script>\n\n[bad](javascript:alert(1))",
      );
    await a.locator(".docs-prose table").waitFor();
    expect(await a.locator(".docs-prose script,.docs-prose a[href]").count()).toBe(0);
    await a.getByLabel("Markdown", { exact: true }).press("Control+s");
    await a.locator(".docs-ticket").waitFor();
    expect(a.url()).toBe(url + "/#page-1");
    const previousHome = process.env.SATURN_HOME;
    const home = join(dir, "personal");
    process.env.SATURN_HOME = home;
    const daemon = await spawnDaemon().finally(() => {
      if (previousHome === undefined) delete process.env.SATURN_HOME;
      else process.env.SATURN_HOME = previousHome;
    });
    const saturn = new SaturnClient("ws://127.0.0.1:" + daemon.port, readToken(home), false);
    try {
      await saturn.connect();
      await saturn.call("hub.join", { url, token: cli("invite", "Saturn") });
      const book = await saturn.call("hub.docs", { action: "read", id: 1 });
      expect(book.page).toMatchObject({ title: "Handbook", task: "1" });
      expect((await saturn.call("hub.issues", { action: "list" })).issues[0].title).toBe("Ship release");
      const privateCopy = await saturn.call("board.docs", {
        project: "private",
        request: { action: "save", page: { ...book.page!, id: 0, version: 0, title: "Personal copy", task: null } },
      });
      expect(privateCopy.pages).toHaveLength(1);
      expect((await saturn.call("hub.docs", { action: "list" })).pages.map((p) => p.title)).toEqual(["Handbook"]);
    } finally {
      saturn.close();
      await daemon.close();
    }
    const deep = await login(bob, false, a.url());
    await deep.locator(".docs-paper h1", { hasText: "Handbook" }).waitFor();
    await deep.close();
    await a.locator(".docs-ticket").click();
    await a.getByRole("dialog", { name: "Hub issue" }).waitFor();
    await a.keyboard.press("Escape");
    await button(a, "Docs").click();
    await a.locator(".docs-name").click();
    await button(a, "Edit").click();
    const b = await login(bob, true);
    await button(b, "Docs").click();
    await b.locator(".docs-name").click();
    await button(b, "Edit").click();
    await b.getByLabel("Markdown", { exact: true }).fill("Newer copy");
    await button(b, "Save page").click();
    await b.locator(".docs-meta", { hasText: "Bob" }).waitFor();
    await a.getByLabel("Markdown", { exact: true }).fill("Concurrent draft");
    await button(a, "Save page").click();
    await button(a, "Save a copy").waitFor();
    expect(await a.getByLabel("Markdown", { exact: true }).inputValue()).toBe("Concurrent draft");
    await button(a, "Save a copy").click();
    await a.getByRole("heading", { name: "Handbook (copy)" }).waitFor();
    await button(b, "History").click();
    await b.locator(".docs-history button").last().click();
    await button(b, "Restore as draft").click();
    await button(b, "Save page").click();
    await b.locator(".docs-meta", { hasText: "v3" }).waitFor();
    await button(b, "Child page").click();
    await b.getByLabel("Page title").fill("Nested");
    await b.getByLabel("Markdown", { exact: true }).fill("Danish Æble");
    await button(b, "Save page").click();
    await b.locator(".docs-meta").waitFor();
    await b.locator(".docs-path").getByText("Handbook").waitFor();
    await b.getByLabel("Search pages").fill("æble");
    await b.locator(".docs-pages").getByText("Handbook", { exact: true }).waitFor({ state: "hidden" });
    expect(await b.locator(".docs-name").allTextContents()).toEqual(["Nested"]);
    await button(b, "Delete page").click();
    await b.getByRole("button", { name: "Delete", exact: true }).click();
    await b.getByText("Meeting notes", { exact: true }).click();
    expect(await b.getByLabel("Markdown", { exact: true }).inputValue()).toContain("## Agenda");
    await button(b, "Save page").click();
    await b.locator(".docs-meta").waitFor();
    cli("revoke", "Bob");
    await button(b, "Refresh").click();
    await b.getByText(/Access denied/).waitFor();
    expect(errors).toEqual([]);
  } finally {
    await browser.close();
    server.kill();
    await server.exited;
    rmSync(dir, { recursive: true, force: true });
  }
}, 30000);

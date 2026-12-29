// Exercises the browser build against a temporary Spaces server. Playwright
// is a test dependency, never part of the client or server distribution.
import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { once } from "node:events";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
const require = createRequire(import.meta.url);
const { chromium } = require("playwright");
const root = resolve(import.meta.dirname, "../../..");
const binary = process.env.SPACES_BINARY ?? join(root, "target/debug/saturn-spaces");
const out = process.env.SPACES_E2E_OUT;
if (out) mkdirSync(out, { recursive: true });

function role(page, name, type = "button") {
    return page.getByRole(type, { name, exact: typeof name === "string" }).first();
}

// Rune's accessibility mirror exposes role names and bounds. Send normal
// clicks through the canvas so input follows the actual UI event path.
async function press(page, name, type) {
    const node = role(page, name, type);
    await node.waitFor();
    // Rune rebuilds its accessibility mirror after a canvas update. Read
    // the bounds on the resolved node in one browser call so a detached
    // handle from the previous frame cannot return a null bounding box.
    const box = await node.evaluate((element) => element.getBoundingClientRect().toJSON());
    assert.ok(box.width > 0 && box.height > 0, String(name));
    const x = box.x + box.width / 2;
    const y = box.y + box.height / 2;
    const { width, height } = page.viewportSize();
    assert.ok(x > 0 && x < width && y > 0 && y < height, JSON.stringify({ name, box }));
    if (await page.evaluate(() => navigator.maxTouchPoints > 0)) {
        await page.touchscreen.tap(x, y);
    } else {
        await page.mouse.click(x, y);
    }
}

async function input(page, name, value) {
    const field = role(page, name, "textbox");
    await field.waitFor();
    // Programmatic focus may already have activated Rune's own IME proxy.
    // Wait until it belongs to this field before sending browser key events.
    const active = (label) => document.activeElement?.getAttribute("aria-label") === label;
    if (!(await page.evaluate(active, name))) await press(page, name, "textbox");
    await page.waitForFunction(active, name);
    await page.keyboard.press("Control+a");
    await page.keyboard.insertText(value);
    // Let the application consume the input before a follow-up Save changes focus.
    await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

async function snap(page, name) {
    if (out) await page.screenshot({ path: join(out, "spaces-member-web-" + name + ".png") });
}

test("Rune Spaces member web app", { timeout: 120_000 }, async (t) => {
    const dir = mkdtempSync(join(tmpdir(), "spaces-web-test-"));
    let server, browser, current;
    t.after(async () => {
        if (browser) await browser.close();
        if (server && server.exitCode === null && server.signalCode === null) {
            server.kill();
            await once(server, "exit");
        }
        rmSync(dir, { force: true, recursive: true });
    });
    const run = (...args) => execFileSync(binary, ["--data", dir, ...args], { encoding: "utf8" }).trim();
    run("init", "Orbit");
    const alice = run("invite", "Alice");
    const bob = run("invite", "Bob");
    server = spawn(binary, ["--data", dir, "serve", "127.0.0.1:0"], { stdio: ["ignore", "ignore", "pipe"] });
    let origin;
    for await (const chunk of server.stderr.iterator({ destroyOnReturn: false })) {
        origin = /http:\/\/127\.0\.0\.1:\d+/.exec(chunk.toString())?.[0];
        if (origin) break;
    }
    assert.ok(origin);
    const raw = await fetch(origin + "/spaces_bg.wasm", { headers: { "Accept-Encoding": "gzip" } });
    assert.equal(raw.headers.get("content-type"), "application/wasm");
    assert.equal(raw.headers.get("content-encoding"), "gzip");
    await raw.body.cancel();
    const check = await fetch(origin + "/spaces_bg.wasm", {
        headers: { "If-None-Match": raw.headers.get("etag") },
    });
    assert.equal(check.status, 304);
    assert.equal((await fetch(origin + "/rpc")).status, 404);
    assert.equal((await fetch(origin + "/spaces_bg.wasm.gz")).status, 404);
    const api = (resource, data, key = alice) =>
        fetch(origin + "/hub/" + resource, {
            method: "POST",
            headers: { "Content-Type": "application/json", Authorization: "Bearer " + key },
            body: JSON.stringify(data),
        });
    assert.equal((await api("docs", { action: "list" }, "")).status, 401);
    assert.equal((await api("docs", { action: "list", project: "private" })).status, 422);
    const read = async (id) => {
        const response = await api("docs", { action: "read", id });
        assert.equal(response.status, 200);
        assert.equal(response.headers.get("cache-control"), "no-store");
        return (await response.json()).page;
    };
    browser = await chromium.launch({
        executablePath: process.env.SATURN_E2E_EXECUTABLE,
        chromiumSandbox: true,
        args: ["--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"],
    });
    const errors = [];
    const resources = new Map();
    async function login(key, path = "", mobile = false) {
        const page = await browser.newPage({
            viewport: mobile ? { width: 375, height: 812 } : { width: 1280, height: 790 },
            deviceScaleFactor: mobile ? 2 : 1,
            acceptDownloads: true,
            isMobile: mobile,
            hasTouch: mobile,
        });
        current = page;
        page.setDefaultTimeout(12_000);
        await page.route("**/*", (route) => {
            const url = new URL(route.request().url());
            if (url.origin === origin) return route.continue();
            errors.push("unexpected external request");
            return route.abort();
        });
        page.on("response", (response) => {
            const path = new URL(response.url()).pathname;
            if (path === "/mermaid.wasm" || path.startsWith("/math/")) {
                resources.set(path, response.status());
            }
        });
        page.on("pageerror", (error) => errors.push(error.message.slice(0, 120)));
        page.on("console", (event) => {
            if (/Content Security Policy/i.test(event.text())) errors.push("CSP blocked a resource");
        });
        const response = await page.goto(origin + path);
        assert.match(response.headers()["content-security-policy"], /connect-src 'self'/);
        await role(page, "Connect").waitFor();
        await snap(page, mobile ? "touch-login" : "login");
        await input(page, "Member key", key);
        assert.ok(!(await page.content()).includes(key));
        assert.equal(await page.locator("input[type=password]").getAttribute("autocomplete"), "off");
        await press(page, "Connect");
        await role(page, path ? "Edit" : "New issue").waitFor();
        const stored = await page.evaluate(() =>
            JSON.stringify([localStorage, sessionStorage, document.cookie]),
        );
        assert.ok(!stored.includes(key));
        return page;
    }
    try {
        const a = await login(alice);
        await press(a, "Light theme");
        await press(a, "List");
        await role(a, "Kanban").waitFor();
        await a.getByText("No issues yet", { exact: true }).first().waitFor();
        assert.equal(await a.evaluate(() => localStorage.getItem("saturn.issues.view")), "list");
        assert.equal(await a.evaluate(() => localStorage.getItem("spaces.theme")), "light");
        await press(a, "New issue");
        await input(a, "Title", "Ship release");
        await input(a, "Labels, comma separated", "shipping,frontend");
        await press(a, "Create issue");
        await role(a, "Ship release").waitFor();
        await snap(a, "board");
        await press(a, "Ship release");
        await press(a, "Linked docs");
        await press(a, "New page");
        await input(a, "Page title", "Handbook");
        const original = [
            "## Ready",
            "My **team**. Inline $L_1$",
            "| A | B |\n| --- | --- |\n| one | two |",
            "```mermaid\nflowchart LR\n  A[Start] --> B[Finish]\n```",
            "$$\n\\frac{a}{b} + \\sqrt{x}\n$$",
            "```sh\necho 'never run'\n```",
            "<script>alert(1)</script>",
            "[bad](javascript:alert(1))",
            "![external](https://example.invalid/leak)",
        ].join("\n\n");
        await input(a, "Write Markdown…", original);
        await a.keyboard.press("Control+s");
        await role(a, "Edit").waitFor();
        await a.waitForURL(origin + "/#page-1");
        assert.equal((await read(1)).body, original);
        assert.equal((await read(1)).task, "1");
        assert.equal(await a.locator("[data-rune-a11y] script,[data-rune-a11y] a[href]").count(), 0);
        // The entire renderer ships with the server, without a network or
        // access to this machine's private file and shell capabilities.
        await role(a, "Source").waitFor();
        await role(a, "Wrap").waitFor();
        assert.equal(await role(a, "Run in terminal").count(), 0);
        for (const resource of [
            "/mermaid.wasm", "/math/ratex-math.wasm.deflate", "/math/katex-fonts.pack.deflate",
        ]) assert.equal(resources.get(resource), 200, resource);
        await snap(a, "book");
        await press(a, "Source");
        await press(a, "Diagram");
        await press(a, "Expand");
        await press(a, "Zoom in");
        await role(a, "125%").waitFor();
        await snap(a, "expanded");
        await a.keyboard.press("Escape");
        await role(a, "Close diagram").waitFor({ state: "hidden" });
        await a.context().grantPermissions(["clipboard-read", "clipboard-write"], { origin });
        await press(a, "Copy table");
        await press(a, "PNG", "menuitem");
        await a.waitForFunction(async () => (await navigator.clipboard.read()).some(
            (item) => item.types.includes("image/png")
        ));
        await press(a, "SAT-1 · Ship release");
        await role(a, "Add sub-issue").waitFor();
        await input(a, "Title", "Ship draft");
        await a.evaluate(() => {
            location.hash = "page-1";
        });
        await a.waitForURL(origin + "/");
        await press(a, "Save");
        await press(a, "Ship draft");
        await input(a, "Title", "Ship release");
        await press(a, "Save");
        await role(a, "Ship release").waitFor();
        await press(a, "Docs");
        await press(a, "Handbook", "treeitem");
        await press(a, "Edit");

        const b = await login(bob, "/#page-1");
        await press(b, "Edit");
        await role(b, "Write Markdown…", "textbox").waitFor();
        await b.keyboard.press("Control+End");
        // After loading a document longer than the viewport, the text and
        // the accessibility/IME caret must remain above the word counter.
        await snap(b, "long-editor");
        await input(b, "Write Markdown…", "Newer copy");
        await press(b, "Save");
        await role(b, "Edit").waitFor();
        assert.equal((await read(1)).body, "Newer copy");
        current = a;
        await input(a, "Write Markdown…", "Concurrent draft");
        await press(a, "Save");
        await role(a, "Save a copy").waitFor();
        await snap(a, "conflict");
        await press(a, "Save a copy");
        await a.waitForURL(origin + "/#page-2");
        assert.equal((await read(2)).body, "Concurrent draft");
        assert.equal((await read(1)).body, "Newer copy");
        current = b;
        await press(b, "History");
        await press(b, /^v1 · Alice/);
        await press(b, "Restore as draft");
        await press(b, "Save");
        await role(b, "Edit").waitFor();
        const restored = await read(1);
        assert.equal(restored.version, 3);
        assert.equal(restored.body, original);

        await press(b, "New child");
        await input(b, "Page title", "Nested");
        await input(b, "Write Markdown…", "Danish Æble");
        await press(b, "Save");
        await role(b, "↑ Handbook").waitFor();
        assert.equal((await read(3)).parent, 1);
        await input(b, "Search titles and text", "æble");
        await role(b, "Handbook", "treeitem").waitFor({ state: "hidden" });
        await role(b, "Nested", "treeitem").waitFor();
        await press(b, "Clear search");
        await press(b, "Delete");
        await press(b, "Delete page");
        await role(b, "Nested", "treeitem").waitFor({ state: "hidden" });

        await press(b, "Import Markdown");
        await role(b, "Browse").waitFor();
        const markdown = "# Æble\n\n## Notes\nA working copy.\n";
        const picker = b.waitForEvent("filechooser");
        await press(b, "Browse");
        await (
            await picker
        ).setFiles({
            name: "Import.md",
            mimeType: "text/markdown",
            buffer: Buffer.from(markdown),
        });
        await b.getByText("Import.md", { exact: true }).first().waitFor();
        await press(b, "Import Markdown");
        await press(b, "Save");
        await role(b, "Edit").waitFor();
        const pageId = Number(b.url().split("#page-")[1]);
        assert.equal((await read(pageId)).body, markdown);
        await press(b, "Export");
        const download = b.waitForEvent("download");
        await press(b, "Export Markdown");
        const file = await download;
        assert.equal(file.suggestedFilename(), "Import.md");
        assert.equal(readFileSync(await file.path(), "utf8"), markdown);

        current = a;
        await a.setViewportSize({ width: 390, height: 824 });
        await role(a, "Pages").waitFor();
        await snap(a, "narrow-book");
        await press(a, "Tasks");
        await role(a, "Ship release").waitFor();
        await snap(a, "narrow-board");
        await press(a, "Ship release");
        await press(a, "Linked docs");
        await role(a, "Handbook", "treeitem").waitFor();
        await press(a, "Handbook", "treeitem");
        await press(a, "Expand");
        await press(a, "Zoom out");
        await role(a, "80%").waitFor();
        await snap(a, "narrow-expanded");
        await press(a, "Close diagram");
        await press(a, "Edit");
        await input(a, "Page title", "Draft title");
        await a.evaluate(() => {
            location.hash = "page-2";
        });
        await role(a, "Discard").waitFor();
        await press(a, "Cancel");
        await role(a, "Discard").waitFor({ state: "hidden" });
        await a.waitForURL(origin + "/#page-1");
        await press(a, "Close");
        await role(a, "Discard").waitFor();
        await press(a, "Cancel");
        await role(a, "Discard").waitFor({ state: "hidden" });
        await press(a, "Page title", "textbox");
        await a.waitForFunction(() => document.activeElement?.value === "Draft title");
        await snap(a, "narrow-edit");
        current = b;
        run("revoke", "Bob");
        await press(b, "Refresh documents");
        await b
            .getByText(/Access denied/)
            .first()
            .waitFor();
        await press(b, "Sign out");
        await press(b, "Cancel");
        await role(b, "Edit").waitFor();
        await press(b, "Sign out");
        await role(b, "Cancel").waitFor();
        const confirm = b.getByRole("button", { name: "Sign out", exact: true }).last();
        const bounds = await confirm.boundingBox();
        await b.mouse.click(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
        await role(b, "Connect").waitFor();
        const home = await b.content();
        assert.ok(!home.includes(bob));
        assert.ok(!home.includes("A working copy."));
        assert.equal(b.url(), origin + "/");
        assert.equal(await b.locator("#spaces-import").evaluate((el) => el.files.length), 0);
        await a.close();
        await b.close();
        const touch = await login(alice, "/#page-1", true);
        await role(touch, "Pages").waitFor();
        await role(touch, "Expand").waitFor();
        // The touch control needs its own row, without taking width away
        // from the last cell of a narrow, intrinsically sized table.
        const cell = touch.getByText("two", { exact: true }).first();
        await cell.waitFor();
        const header = touch.getByText("B", { exact: true }).first();
        const tableControl = await role(touch, "Copy table").boundingBox();
        assert.ok(tableControl.y + tableControl.height <= (await header.boundingBox()).y);
        await snap(touch, "touch-book");
        await press(touch, "Copy table");
        await role(touch, "CSV", "menuitem").waitFor();
        await press(touch, "Markdown", "menuitem");
        await press(touch, "Expand");
        await press(touch, "Zoom in");
        await role(touch, "125%").waitFor();
        await snap(touch, "touch-expanded");
        await press(touch, "Close diagram");
        await press(touch, "Tasks");
        await role(touch, "Ship release").waitFor();
        await snap(touch, "touch-board");
        assert.deepEqual(errors, []);
    } catch (error) {
        if (current) await snap(current, "failure");
        throw error;
    }
});

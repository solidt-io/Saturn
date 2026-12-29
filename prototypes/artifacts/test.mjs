// The portable review runs directly from disk, including in an offline context.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { test } from "node:test";
import { pathToFileURL } from "node:url";

const { chromium } = createRequire(import.meta.url)("playwright");
const file = new URL("index.html", import.meta.url);

async function fixture(t, width = 1280) {
  const browser = await chromium.launch({
    executablePath: process.env.SATURN_E2E_EXECUTABLE,
    chromiumSandbox: true,
  });
  const errors = [];
  t.after(async () => {
    await browser.close();
    assert.deepEqual(errors, []);
  });
  const page = await browser.newPage({ viewport: { width, height: 900 }, offline: true });
  page.on("pageerror", e => errors.push(e.message));
  await page.route(/^https?:/, route => {
    errors.push(route.request().url());
    return route.abort();
  });
  page.setDefaultTimeout(4500);
  await page.goto(file.href);
  await page.locator("iframe").waitFor();
  return page;
}

async function download(page, selector) {
  const file = page.waitForEvent("download");
  await page.click(selector);
  return JSON.parse(await readFile(await (await file).path(), "utf8"));
}

async function open(page, data) {
  await page.setInputFiles("#source", {
    name: "review.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(data)),
  });
}

test("Keyboard review keeps versions, coordinates, scenarios and feedback separate", async t => {
  const page = await fixture(t);
  const press = key => page.keyboard.press(key);
  const preview = page.frameLocator("#stage iframe").last();
  await preview.getByText("Find refusionen på 450 kr.").waitFor();
  assert.ok(await preview.locator(".wrong input").isDisabled());
  // Playwright's frame click assumes a 1:1 mapping. Map the actual
  // viewport into the scaled paper and click at the displayed position.
  async function clickPreview(selector) {
    const rect = await preview.locator(selector).first().evaluate(el => el.getBoundingClientRect().toJSON());
    const frame = page.locator("#stage iframe").last();
    const box = await frame.boundingBox();
    const scale = box.width / Number(await frame.getAttribute("width"));
    await page.mouse.click(box.x + scale * (rect.x + rect.width / 2), box.y + scale * (rect.y + rect.height / 2));
  }
  await clickPreview(".choice");
  assert.ok(await preview.locator(".choice input").first().isChecked());
  await clickPreview("#action");
  assert.ok(await preview.locator(".summary").isVisible());
  await page.selectOption("#state", "accepted");
  await preview.locator(".none").waitFor({ state: "detached" });
  await page.selectOption("#state", "offline");
  await preview.getByText(/Forbindelsen er afbrudt/).waitFor();
  assert.equal(await preview.locator("input").count(), 0);
  await page.selectOption("#state", "missing");
  await page.locator("#heading").click();
  await press("3");
  await press("n");
  await press("ArrowRight");
  await press("Enter");
  await page.fill("#text", "Gør beløbet tydeligere.");
  await page.click("#comment .primary");
  await page.locator(".pin").waitFor();
  await press("1");
  assert.equal(await page.locator(".pin").count(), 0);
  assert.equal(await page.locator(".note").count(), 1);
  await press("[");
  assert.equal(await page.locator(".note").count(), 0);
  await press("]");
  await press("h");
  const draft = await page.inputValue("#message");
  assert.match(draft, /B · 390 × 844 · 207, 422 · Svar mangler/);
  assert.match(draft, /beløbet tydeligere/);
  await press("Escape");
  await press("e");
  await page.fill("#name", "Fokus");
  await page.fill("#html", "<h1>Refusion af 450 kr.</h1>");
  await page.frameLocator("#preview iframe").getByText("Refusion af 450 kr.", { exact: true }).waitFor();
  await page.click("#fork");
  await preview.getByText("Refusion af 450 kr.").waitFor();
  assert.equal(await page.textContent("#current"), "B2");
  assert.equal(await page.locator(".note").count(), 0);
  await press("c");
  assert.equal(await page.locator("#stage iframe").count(), 2);
  assert.equal(await page.inputValue("#baseline"), "B");
  const saved = await download(page, "#save");
  assert.deepEqual(saved.variants.map(x => x.key), ["A", "B", "B2"]);
  assert.equal(saved.notes.length, 1);
  await page.reload();
  await open(page, saved);
  await page.locator('[data-key="B2"].version').waitFor();
  assert.equal(await page.textContent("#current"), "B2");
  await page.click('[data-key="B"].version');
  await page.click(".note");
  assert.equal(await page.inputValue("#text"), "Gør beløbet tydeligere.");
  await page.click("#remove");
  await page.locator(".note").waitFor({ state: "detached" });
});

test("Templates and review files stay inert. Variant export carries the original base", async t => {
  const page = await fixture(t);
  const html = '<article><h1 onclick="void 0">Review</h1><a href="https://invalid.example/">Link</a></article>' +
    '<script>document.body.innerText="Changed";</script><img src="https://invalid.example/image"><iframe></iframe>';
  const css = 'h1{color:rebeccapurple;background-image:url(https://invalid.example/wallpaper)}';
  const base = { version: 12, html: "<h1>Before</h1>", css: "", purposes: {}, strokes: [] };
  const doc = { version: 9, html, css, purposes: { main: "Compare" }, strokes: [[[15, 20], [40, 42]]] };
  const origin = "a".repeat(64);
  const review = {
    format: "saturn.artifacts.v1", origin,
    variants: [{ key: "A", title: "Published v12", doc: base }, { key: "B", title: "History v9", doc }],
    selected: "B", notes: [],
  };
  await open(page, review);
  await page.locator("#export").waitFor();
  const view = page.frameLocator("#stage iframe");
  await view.getByText("Review", { exact: true }).waitFor();
  assert.equal(await view.locator("script,img,iframe,[onclick],[href]").count(), 0);
  assert.equal(await view.locator("h1").evaluate(h => getComputedStyle(h).color), "rgb(102, 51, 153)");
  assert.equal(await page.getAttribute("#stage iframe", "sandbox"), "");
  assert.equal(await page.locator("#stage polyline").count(), 1);
  const variant = await download(page, "#export");
  assert.deepEqual(variant, { format: "saturn.variant.v1", origin, doc: { ...doc, version: 12 } });
  await open(page, { ...review, selected: "invalid" });
  await page.locator("#toast").getByText(/Unable to open/).waitFor();
  assert.equal(await page.textContent("#heading"), "History v9");
  const downloadEvent = page.waitForEvent("download");
  await page.click("#portable");
  const file = (await downloadEvent);
  const local = await file.path();
  const exported = await readFile(local, "utf8");
  assert.ok(!exported.includes("</script><img"));
  const htmlPath = local + ".html";
  await file.saveAs(htmlPath);
  await page.goto(pathToFileURL(htmlPath).href);
  await page.locator("#stage iframe").waitFor();
  await page.frameLocator("#stage iframe").getByText("Review", { exact: true }).waitFor();
  assert.equal(await page.textContent("#heading"), "History v9");
  assert.equal(await page.locator("#stage iframe").count(), 1);
  assert.deepEqual(await download(page, "#export"), variant);
});

test("Phone controls, comparison and actual-size canvas work at narrow widths", async t => {
  const page = await fixture(t, 390);
  await page.click("#quickNote");
  await page.locator(".pin-target").click({ position: { x: 105, y: 145 } });
  await page.fill("#text", "Mobil");
  await page.click("#comment .primary");
  await page.locator(".pin").waitFor();
  const saved = await download(page, "#save");
  assert.equal(saved.notes[0].width, 390);
  assert.ok(saved.notes[0].x > 0 && saved.notes[0].y > 0);
  await page.click("#compare");
  await page.click('[data-width="1200"]');
  await page.locator(".rescale").last().click();
  await page.waitForFunction(() => document.querySelector(".art:last-child iframe").style.transform === "scale(1)");
  for (const width of [320, 390, 728, 1100]) {
    await page.setViewportSize({ width, height: 820 });
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth));
  }
});

// The native fixture supplies its own exported HTML and new output path.
// This covers the actual serialized document rather than a JSON facsimile.
if (process.env.SATURN_ARTIFACT_REVIEW) {
  test("Native proposal round trip through a saved browser variant", async t => {
    const page = await fixture(t);
    await page.goto(pathToFileURL(process.env.SATURN_ARTIFACT_REVIEW).href);
    await page.locator("#export").waitFor();
    assert.equal(await page.textContent("#heading"), "Proposal #1");
    assert.equal(await page.textContent("#current"), "B");
    await page.click('[data-width="390"]');
    await page.click("#edit");
    const html = await page.inputValue("#html");
    assert.match(html, /Open project/);
    await page.fill("#html", html.replace("Open project", "Select a project"));
    await page.click("#fork");
    await page.locator('.version[data-key="B2"]').waitFor();
    assert.equal(await page.textContent("#current"), "B2");
    const result = await download(page, "#export");
    const { writeFile } = await import("node:fs/promises");
    await writeFile(process.env.SATURN_ARTIFACT_VARIANT, JSON.stringify(result), { flag: "wx" });
  });
}

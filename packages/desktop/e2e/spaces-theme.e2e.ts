import { test, expect } from "bun:test";
import { resolve } from "node:path";
import { chromium } from "playwright";

test("Spaces palette persists and updates both team tasks and docs", async () => {
  const browser = await chromium.launch({executablePath:process.env.SATURN_E2E_EXECUTABLE,args:["--allow-file-access-from-files"]});
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(3000);
    await page.route("http://127.0.0.1:7490/hub/**",route=>route.fulfill({
      headers:{"Access-Control-Allow-Origin":"*"},
      json:route.request().url().endsWith("/docs") ? {pages:[],page:null,history:[]} :
        {organization:"Demo",revision:"1",unchanged:false,members:[],issues:[],comments:[]},
    }));
    await page.goto("file://"+resolve(import.meta.dirname,"../dist-spaces/index.html"));
    const picker=page.getByLabel("Theme preset");
    await picker.selectOption("grove");
    await page.reload();
    expect(await picker.inputValue()).toBe("grove");
    await page.getByLabel("Member key").fill("sat_"+"a".repeat(64));
    await page.getByText("Connect",{exact:true}).click();
    expect(await page.locator(".board-page").evaluate(el=>getComputedStyle(el).getPropertyValue("--acc").trim())).toBe("#59c98d");
    await page.getByRole("button",{name:"Docs",exact:true}).click();
    await picker.selectOption("ember");
    await page.getByText("Light theme").click();
    expect(await page.locator(".docs").evaluate(el=>getComputedStyle(el).backgroundColor)).toBe("rgb(252, 249, 247)");
    await picker.selectOption("saturn-planet");
    expect(await page.locator(".spaces-shell").evaluate(el=>getComputedStyle(el,"::before").backgroundImage.startsWith("url("))).toBe(true);
  } finally { await browser.close(); }
},15000);

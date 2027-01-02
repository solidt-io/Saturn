import { expect, test } from "bun:test";
import { Database } from "bun:sqlite";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, rmSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CatalogService } from "../src/catalog.ts";
import { saturnPaths } from "../src/home.ts";
import { writeConfig } from "../src/config.ts";
import { resetCredits, UsageService } from "../src/usage.ts";

test("reads the total from Codex even when credit details are capped or omitted", () => {
  expect(resetCredits({})).toBeUndefined();
  expect(resetCredits({rateLimitResetCredits:{availableCount:3,credits:null}})).toEqual({count:3,expiresAt:null});
  expect(resetCredits({rateLimitResetCredits:{availableCount:4,credits:[
    {status:"redeemed",expiresAt:1},{status:"available",expiresAt:9},{status:"available",expiresAt:6}
  ]}})).toEqual({count:4,expiresAt:6000});
});

test("rechecks the selected profile, prevents simultaneous spends and reuses a lost request key", async () => {
  const root = mkdtempSync(join(tmpdir(),"saturn-reset-"));
  const paths = saturnPaths(root);
  const profile = join(root,"private");
  const db = new Database(":memory:");
  const service = new UsageService(new CatalogService(db,paths),paths,()=>{},db);
  const original = { PATH:process.env.PATH, HOME:process.env.HOME, CODEX_HOME:process.env.CODEX_HOME };
  try {
    mkdirSync(profile);
    process.env.PATH = root;
    process.env.HOME = root;
    process.env.CODEX_HOME = root;
    writeConfig(paths, '[agents.codex-private]\nchat = "codex"\nhome = "' + profile + '"\n');
    const login = (id:string) => writeFileSync(join(profile,"auth.json"),JSON.stringify({tokens:{account_id:id}}));
    login("first");
    writeFileSync(join(root,"codex"),`#!${process.execPath}
import {createInterface} from "node:readline";
import {appendFileSync,existsSync,writeFileSync} from "node:fs";
const home=process.env.CODEX_HOME;
const log=home+"/attempts";
for await (const line of createInterface({input:process.stdin})) {
  const {method,id,params}=JSON.parse(line);
  if (!id) continue;
  let result={version:1};
  if (method==="account/read") result={account:{email:"demo@example.invalid"}};
  if (method==="account/rateLimits/read") result={
    rateLimits:{primary:{windowDurationMins:300,usedPercent:existsSync(home+"/done")?0:100}},
    rateLimitResetCredits:{availableCount:existsSync(home+"/done")?1:2}
  };
  if (method==="account/rateLimitResetCredit/consume") {
    const first=!existsSync(log);
    appendFileSync(log,params.idempotencyKey+"\\n");
    if (first) process.exit(0);
    writeFileSync(home+"/done","1");
    result={outcome:"reset"};
  }
  console.log(JSON.stringify({id,result}));
}`,{mode:0o755});
    const plan = (await service.get(true,false)).plans.find(p=>p.provider==="codex-private")!;
    expect(plan.resetCredits?.count).toBe(2);
    expect(plan.accountKey).toBeTruthy();
    const redeem = () => service.handle("usage.redeem",{provider:plan.provider,accountKey:plan.accountKey,count:2});
    login("other");
    await expect(redeem()).rejects.toThrow("account changed");
    expect(existsSync(join(profile,"attempts"))).toBe(false);
    login("first");
    const first = redeem();
    await expect(redeem()).rejects.toThrow("already in progress");
    await expect(first).rejects.toThrow("not confirmed");
    expect(await redeem()).toEqual({outcome:"reset",refreshed:true});
    const keys = readFileSync(join(profile,"attempts"),"utf8").trim().split("\n");
    expect(keys.length).toBe(2);
    expect(keys[0]).toBe(keys[1]);
    expect(existsSync(join(root,"attempts"))).toBe(false);
    await expect(redeem()).rejects.toThrow("Refresh limits");
  } finally {
    for (const [k,v] of Object.entries(original)) {
      if (v == null) delete process.env[k];
      else process.env[k]=v;
    }
    service.close();
    db.close();
    rmSync(root,{recursive:true,force:true});
  }
}, 30000);

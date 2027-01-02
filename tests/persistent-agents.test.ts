import { Database } from "bun:sqlite";
import { test, expect } from "bun:test";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Bot, Session } from "@saturn/protocol";
import { BotService } from "../packages/daemon/src/bots.ts";
import { SkillService } from "../packages/daemon/src/skills.ts";
import { CatalogService } from "../packages/daemon/src/catalog.ts";
import type { ChatService } from "../packages/daemon/src/chat.ts";
import { saturnPaths } from "../packages/daemon/src/home.ts";

function fixture() {
  const home = mkdtempSync(join(tmpdir(),"saturn-agents-"));
  const paths = saturnPaths(home);
  const db = new Database(":memory:");
  const catalog = new CatalogService(db,paths);
  mkdirSync(paths.config);
  writeFileSync(join(paths.config,"config.toml"),'[agents.fake]\nrun = "fake {prompt}"\nchat = "claude"\n');
  catalog.saveProject({id:"demo",name:"demo",repos:[{name:"repo",path:home}],wiki:null,hidden:[],createdAt:1});
  return {home,paths,catalog,close(){ db.close(); rmSync(home,{recursive:true,force:true}); }};
}

test("team skills require opt-in and project overrides follow the next turn", () => {
  const f = fixture();
  try {
    const dir = join(f.home,"team","skills","review");
    mkdirSync(dir,{recursive:true});
    writeFileSync(join(dir,"SKILL.md"),"---\nname: review\ndescription: >\n  Verify edits\n  and tests\n---\n");
    const skills = new SkillService(f.catalog,f.paths,f.home);
    const session = {id:"id",projectId:"demo",cwd:f.home} as Session;
    f.catalog.session = ()=>session;
    skills.list({visit:true});
    const add = join(f.home,"team");
    const [item] = skills.list({add}).skills;
    expect(item).toMatchObject({enabled:false, fresh:true,group:"Team",description:"Verify edits and tests"});
    const paths = [item.path];
    skills.list({projectId:"demo",paths,enabled:true});
    expect(skills.context(session,"$review")).toContain('Requested ["review"');
    expect(skills.list({}).skills[0].enabled).toBe(false);
    skills.list({projectId:"demo",paths,enabled:null});
    expect(skills.context(session,"$review")).not.toContain("Requested");
    expect(skills.list({remove:add}).skills).toHaveLength(0);
  } finally { f.close(); }
});

test("persistent schedules use machine hours and never start a second thread", () => {
  const f = fixture();
  try {
    const sent:string[]=[];
    const chats={isBusy:()=>false,sendText:(id:string)=>sent.push(id)} as unknown as ChatService;
    const service = new BotService(f.catalog,chats,f.paths);
    const bot = service.handle("bots.save",{name:"Guide",projectId:"demo",persistent:true,
      agent:"fake",instructions:"Review",task:"Check",intervalHours:24,startHour:9,endHour:10,weekdays:[1]}) as Bot;
    const due = new Date(bot.nextRun!);
    expect(due.getDay()).toBe(1);
    expect(due.getHours()).toBe(9);
    bot.threads=["keep"];
    f.catalog.session = ()=>({id:"keep",archived:false} as Session);
    f.catalog.setKv("bot:"+bot.id,JSON.stringify(bot));
    service.tick(+due-1);
    expect(sent).toHaveLength(0);
    service.tick(+due);
    service.tick(+due);
    expect(sent).toEqual(["keep"]);
    expect(service.list()[0].threads).toEqual(["keep"]);
    service.handle("bots.save",{...bot,intervalHours:0});
    expect(service.list()[0].nextRun).toBeNull();
  } finally { f.close(); }
});

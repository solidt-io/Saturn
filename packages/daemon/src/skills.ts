import { createHash } from "node:crypto";
import { writeFileSync, existsSync, readFileSync, readdirSync, realpathSync, statSync } from "node:fs";
import { basename, isAbsolute, join } from "node:path";
import { homedir } from "node:os";
import type { Bot, Session, SkillChange, SkillEntry, SkillList } from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";
import { readConfig, wikiPath } from "./config.ts";
import type { SaturnPaths } from "./home.ts";

type Settings = {
  folders: string[];
  defaults: Record<string, boolean>;
  projects: Record<string, Record<string, boolean>>;
  fresh: string[];
};
const key = "skill-settings:v1";
const dirs = [".agents/skills", ".claude/skills", ".codex/skills", ".github/skills", ".opencode/skills", ".copilot/skills"];

function metadata(file: string) {
  const text = readFileSync(file, "utf8").replace(/\r/g, "");
  const header = text.match(/^---\n([\s\S]*?)\n---/u)?.[1] ?? "";
  const name = header.match(/^name:[ \t]*['"]?([\w.-]+)/m)?.[1] || basename(file.slice(0,-9));
  const description = header.match(/^description:[ \t]*(?:[>|]-?\n)?([^\n]*(?:\n[ \t]+[^\n]+)*)/m)?.[1]
    ?.trim().replace(/\s+/g," ").replace(/^['"]|['"]$/g,"").slice(0,500) ?? "";
  return {name,description};
}

export class SkillService {
  private catalog: CatalogService;
  private paths: SaturnPaths;
  private home: string;
  constructor(catalog: CatalogService, paths: SaturnPaths, home = homedir()) {
    this.catalog = catalog;
    this.paths = paths;
    this.home = home;
  }

  private scan(projectId: string | undefined, folders: string[], cwd?: string) {
    const found = new Map<string, Omit<SkillEntry,"enabled"|"fresh"|"override">>();
    function scan(dir: string, group: SkillEntry["group"]) {
      let names: string[];
      try { names = readdirSync(dir).sort(); } catch { return; }
      for (const name of names) {
        if (name.startsWith(".")) continue;
        try {
          const path = realpathSync(join(dir,name,"SKILL.md"));
          if (found.has(path)) continue;
          const file = statSync(path);
          if (!file.isFile() || file.size > 2_000_000) continue;
          found.set(path,{path,group,...metadata(path)});
        } catch { /* Missing or unreadable skills don't hide the rest. */ }
      }
    }
    const projects = this.catalog.allProjects();
    for (const p of projects) {
      if (projectId && p.id !== projectId) continue;
      for (const repo of p.repos) for (const dir of dirs) scan(join(repo.path,dir),"Repository");
    }
    if (cwd && !projects.some(p=>p.repos.some(repo=>repo.path===cwd))) {
      for (const dir of dirs) scan(join(cwd,dir),"Repository");
    }
    for (const folder of folders) {
      for (const dir of ["","skills",...dirs]) scan(join(folder,dir),"Team");
    }
    const wiki = wikiPath(readConfig(this.paths));
    if (wiki) scan(join(wiki,"skills"),"Wiki");
    for (const dir of [...dirs, ".config/opencode/skills"]) scan(join(this.home,dir),"Personal");
    scan(join(this.home,".codex/skills/.system"),"Bundled");
    return [...found.values()];
  }

  document(params:Record<string,unknown>) {
    const path = String(params.path);
    const projectId = typeof params.projectId==="string" ? params.projectId : undefined;
    const item = this.list({projectId}).skills.find(s=>s.path===path);
    if (!item || realpathSync(path)!==path || basename(path)!=="SKILL.md") throw new Error("Unknown skill");
    const readOnly = item.group==="Bundled" || !(statSync(path).mode & 0o222);
    const digest = (text:string)=>createHash("sha256").update(text).digest("hex");
    let text = readFileSync(path,"utf8");
    if (params.text !== undefined) {
      if (readOnly) throw new Error("Read-only skill");
      if (params.revision !== digest(text)) throw new Error("This skill changed on disk. Reopen it before saving.");
      if (typeof params.text!=="string" || params.text.includes("\0") || Buffer.byteLength(params.text)>2_000_000) throw new Error("Invalid skill text");
      text=params.text;
      writeFileSync(path,text);
    }
    return {text,revision:digest(text),readOnly};
  }

  async handle(change: SkillChange) {
    if (change.pull) {
      const folders = this.list({}).folders;
      for (const cwd of folders) {
        if (!existsSync(join(cwd,".git"))) throw new Error("Not a Git checkout: "+cwd);
        const proc = Bun.spawn(["git","pull","--ff-only"],{cwd,env:{...process.env,GIT_TERMINAL_PROMPT:"0"},stdout:"ignore",stderr:"pipe"});
        const error = await new Response(proc.stderr).text();
        if (await proc.exited) throw new Error(cwd+" · "+error);
      }
    }
    return this.list(change);
  }

  list(change: SkillChange): SkillList {
    const raw = this.catalog.kv(key);
    const settings: Settings = raw ? JSON.parse(raw) : {folders:[],defaults:{},projects:{},fresh:[]};
    const session = change.sessionId ? this.catalog.session(change.sessionId) : undefined;
    const project = session?.projectId ?? change.projectId;
    if (change.add) {
      if (!isAbsolute(change.add) || !statSync(change.add).isDirectory()) throw new Error("Choose an absolute folder path");
      const path = realpathSync(change.add);
      if (!settings.folders.includes(path)) settings.folders.push(path);
    }
    if (change.remove) settings.folders = settings.folders.filter(f=>f!==change.remove);
    // Establish a machine-wide baseline even if the first visit is to a single project.
    if (!raw && change.visit) {
      for (const skill of this.scan(undefined,[])) settings.defaults[skill.path] = true;
    }
    const items = this.scan(project,settings.folders,session?.cwd);
    const overrides = project ? (settings.projects[project] ??= {}) : {};
    const fresh = new Set(settings.fresh);
    const selected = new Set(change.paths);
    const skills = items.map(item=>{
      const path = item.path;
      if (!(path in settings.defaults)) {
        settings.defaults[path] = !raw && item.group !== "Team";
        if (!settings.defaults[path]) fresh.add(path);
      }
      if (selected.has(path)) {
        if (typeof change.enabled === "boolean") {
          (project ? overrides : settings.defaults)[path] = change.enabled;
          fresh.delete(path);
        } else if (project && change.enabled === null) delete overrides[path];
      }
      return {...item, fresh:fresh.has(path), override:path in overrides, enabled:overrides[path] ?? settings.defaults[path]};
    });
    settings.fresh = [...fresh];
    const next = JSON.stringify(settings);
    if ((raw || change.visit || change.add || selected.size) && next !== raw) this.catalog.setKv(key,next);
    return {skills, folders:settings.folders};
  }

  context(session: Session, text: string) {
    const lines: string[] = [];
    for (const [,value] of this.catalog.kvPrefix("bot:")) {
      const bot: Bot = JSON.parse(value);
      if (bot.persistent && bot.threads[0] === session.id) {
        lines.push("Your current job as "+bot.name+": "+bot.instructions,
          "Read "+join(this.paths.data,"agents",bot.id,"NOTES.md")+" before each assignment. Keep decisions and open tasks updated there.");
      }
    }
    if (this.catalog.kv(key) || /(?:^|\s)\$[\w-]/.test(text)) {
      const {skills} = this.list({sessionId:session.id});
      const requested = new Set(Array.from(text.matchAll(/(?:^|\s)\$([\w.-]+)/g),m=>m[1]));
      const enabled = skills.filter(s=>s.enabled);
      const disabled = skills.filter(s=>!s.enabled);
      if (disabled.length) lines.push("Do not load these disabled skill files: "+JSON.stringify(disabled.map(s=>s.path)));
      if (enabled.length) lines.push("Saturn skills available for this turn. Read the corresponding SKILL.md when requested or relevant:",
        ...enabled.map(s=>(requested.has(s.name) ? "Requested " : "")+JSON.stringify([s.name,s.path])));
    }
    return lines.length ? lines.join("\n")+"\n\n"+text : text;
  }
}

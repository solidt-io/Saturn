import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, rmSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join } from "node:path";
import type { Project, Repo } from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";
import { readConfig, tableString } from "./config.ts";
import { cloneRun, forgeAccounts } from "./forge.ts";
import { saturnPaths } from "./home.ts";

type Emit = (event: string, data: unknown) => void;

function expandHome(path: string): string {
  if (path === "~") return homedir();
  if (path.startsWith("~/")) return join(homedir(), path.slice(2));
  return path;
}

function git(cwd: string | undefined, args: string[]): string {
  return execFileSync("git", args, {
    cwd,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  }).trim();
}

function tryGit(cwd: string, args: string[]): string | null {
  try {
    return git(cwd, args);
  } catch {
    return null;
  }
}

function urlPath(url: string): string | null {
  const scp = /^[A-Za-z0-9_.-]+@([^:/]+):(.+)$/.exec(url);
  let path: string;
  if (scp) path = `${scp[1]}/${scp[2]}`;
  else {
    try {
      const parsed = new URL(url);
      path = `${parsed.host}${parsed.pathname}`;
    } catch {
      return null;
    }
  }
  path = path.replace(/\/+$/, "");
  if (path.endsWith(".git")) path = path.slice(0, -4);
  return path;
}

function repoKey(url: string | null): string | null {
  return url ? urlPath(url)?.toLowerCase() ?? null : null;
}

function repoAt(path: string): Repo {
  const remote = tryGit(path, ["remote", "get-url", "origin"]) ?? undefined;
  return { name: basename(path), path, ...(remote ? { remote } : {}) };
}

function newId(): string {
  return Buffer.from(crypto.getRandomValues(new Uint8Array(8))).toString("base64url");
}

export class CloneService {
  private readonly catalog: CatalogService;
  private readonly emit: Emit;

  constructor(catalog: CatalogService, emit: Emit) {
    this.catalog = catalog;
    this.emit = emit;
  }

  supports(method: string): boolean {
    return method === "projects.clone";
  }

  handle(_method: string, params: Record<string, unknown>): Project {
    return this.clone(String(params.url ?? ""), typeof params.dir === "string" ? params.dir : undefined);
  }

  private clone(url: string, dir?: string): Project {
    const u = url.trim();
    const short = /^[\w.-]+\/[\w.-]+$/.test(u) ? `github.com/${u.replace(/\.git$/, "")}` : null;
    const bad = () =>
      new Error(
        `"${u}" is not a git URL. Paste one like https://github.com/owner/repo or git@host:owner/repo.git`,
      );
    let path = short ?? urlPath(u);
    if (!path) throw bad();
    const parts = path.split("/");
    if (parts.length < 3) throw bad();
    const host = parts[0]!;
    if (host === "github.com" && parts.length > 3) path = `${host}/${parts.slice(1, 3).join("/")}`;
    const src = short || (host === "github.com" && parts.length > 3) ? `https://${path}.git` : u;
    const name = basename(path);
    const github =
      host === "github.com"
        ? forgeAccounts(readConfig(saturnPaths())).find((account) => account.kind === "github" && account.host === host)
        : undefined;
    const cloneDir = tableString(readConfig(saturnPaths()), "forge", "clone_dir") ?? "~/dev";
    const target = dir?.trim() ? expandHome(dir.trim()) : join(expandHome(cloneDir), name);
    const key = path.toLowerCase();
    if (existsSync(target)) {
      const origins = [
        tryGit(target, ["remote", "get-url", "origin"]),
        tryGit(target, ["config", "--get", "remote.origin.url"]),
      ].filter((item): item is string => !!item);
      const isRepo = tryGit(target, ["rev-parse", "--is-inside-work-tree"]) === "true";
      if (!isRepo || !origins.some((origin) => repoKey(origin) === key)) {
        throw new Error(`${target} already exists and is not a clone of ${path}`);
      }
    } else {
      mkdirSync(dirname(target), { recursive: true });
      try {
        if (github) cloneRun("gh", ["repo", "clone", path.split("/").slice(1).join("/"), target]);
        else cloneRun("git", ["clone", src, target]);
      } catch (error) {
        rmSync(target, { recursive: true, force: true });
        throw error instanceof Error ? error : new Error(String(error));
      }
    }
    const existing = this.catalog.allProjects().find((project) => project.repos.some((repo) => repo.path === target));
    if (existing) return existing;
    const project: Project = {
      id: newId(),
      name,
      repos: [repoAt(target)],
      wiki: null,
      createdAt: Date.now(),
      hidden: [],
    };
    this.catalog.saveProject(project);
    this.emit("project.changed", project);
    return project;
  }
}

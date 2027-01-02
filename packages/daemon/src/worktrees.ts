import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import type { Session, WorktreeInfo, Worktrees } from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";
import {
  readConfig,
  setTable,
  tableBool,
  tableInt,
  writeConfig,
} from "./config.ts";
import {
  branchName,
  containedIn,
  defaultBranch,
  isDirty,
  isRepo,
  newWorktree,
  removeWorktree,
  restoreWorktree,
  tryGit,
  worktreeFor,
  worktrees,
} from "./git.ts";
import type { SaturnPaths } from "./home.ts";
import { loadRepoConfig } from "./repo_config.ts";

const DAY_MS = 24 * 60 * 60 * 1000;

function modified(path: string): number {
  try {
    return statSync(path).mtimeMs;
  } catch {
    return 0;
  }
}

export class WorktreeService {
  private readonly catalog: CatalogService;
  private readonly paths: SaturnPaths;

  constructor(catalog: CatalogService, paths: SaturnPaths) {
    this.catalog = catalog;
    this.paths = paths;
  }

  supports(method: string): boolean {
    return method === "worktrees.list" || method === "worktrees.set" || method === "worktrees.clean";
  }

  handle(method: string, params: Record<string, unknown>): unknown {
    if (method === "worktrees.list") return this.snapshot();
    if (method === "worktrees.set") return this.set(params);
    if (method === "worktrees.clean") return { removed: this.clean(true) };
    throw new Error(`Unknown worktree method: ${method}`);
  }

  root(projectId: string): string {
    return join(this.paths.data, "worktrees", projectId);
  }

  forBranch(projectId: string, repoPath: string, branch: string): string {
    const { path, created } = worktreeFor(repoPath, branch, this.root(projectId));
    if (created) this.catalog.setKv(`setup:${path}`, "1");
    return path;
  }

  fresh(projectId: string, repoPath: string, prompt: string, base?: string | null): { path: string; branch: string } {
    if (!isRepo(repoPath)) throw new Error(`${repoPath} is not a git repo, so it has no worktrees`);
    const from = (base && base.trim()) || defaultBranch(repoPath);
    if (!from) throw new Error(`${repoPath} has no branch to start from`);
    const created = newWorktree(repoPath, branchName(prompt), from, this.root(projectId));
    this.catalog.setKv(`setup:${created.path}`, "1");
    return created;
  }

  pendingSetup(cwd: string): string[] {
    if (!this.catalog.kv(`setup:${cwd}`)) return [];
    this.catalog.delKv(`setup:${cwd}`);
    return loadRepoConfig(cwd).setup;
  }

  runSetup(cwd: string, shell: string): void {
    const steps = this.pendingSetup(cwd);
    if (!steps.length) return;
    try {
      execFileSync(shell, ["-lc", steps.join(" && ")], { cwd, stdio: "ignore" });
    } catch {
      // Setup failure is reported by the session command wrapper when a terminal runs it.
    }
  }

  wrapSetup(cwd: string, command: string[]): string[] {
    const steps = this.pendingSetup(cwd);
    if (!steps.length) return command;
    const inner = command.map((part) => JSON.stringify(part)).join(" ");
    return [
      command[0] ?? "/bin/sh",
      "-lc",
      `(${steps.join(" && ")}) || echo "saturn: setup failed"; exec ${inner}`,
    ];
  }

  restore(session: Session): boolean {
    if (existsSync(session.cwd) || !session.branch) return false;
    let project;
    try {
      project = this.catalog.project(session.projectId);
    } catch {
      return false;
    }
    if (!session.cwd.startsWith(this.root(project.id))) return false;
    const repo = project.repos.find((item) => item.name === session.repo) ?? project.repos[0];
    if (!repo) return false;
    const base = defaultBranch(repo.path);
    if (!base) throw new Error(`${repo.path} has no branch to start from`);
    restoreWorktree(repo.path, session.cwd, session.branch, base);
    this.catalog.setKv(`setup:${session.cwd}`, "1");
    return true;
  }

  snapshot(): Worktrees {
    const config = readConfig(this.paths);
    const cleanup = tableBool(config, "worktrees", "cleanup") ?? true;
    const idleDays = tableInt(config, "worktrees", "idle_days") ?? 7;
    const sessions = this.catalog.allSessions();
    const list: WorktreeInfo[] = [];
    for (const project of this.catalog.allProjects()) {
      const root = this.root(project.id);
      for (const repo of project.repos.filter((item) => isRepo(item.path))) {
        const base = defaultBranch(repo.path);
        for (const tree of worktrees(repo.path).filter((item) => item.path.startsWith(root))) {
          const mine = sessions.filter((session) => session.cwd === tree.path || session.cwd.startsWith(`${tree.path}/`));
          list.push({
            projectId: project.id,
            repo: repo.name,
            path: tree.path,
            branch: tree.branch,
            sessions: mine.filter((session) => !session.archived).length,
            dirty: isDirty(tree.path),
            merged: !!(tree.branch && base && tree.branch !== base && containedIn(repo.path, tree.branch, base)),
            lastActivity: mine.reduce((max, session) => Math.max(max, session.lastActivity), 0) || modified(tree.path),
          });
        }
      }
    }
    list.sort((a, b) => b.lastActivity - a.lastActivity);
    return { cleanup, idleDays, list };
  }

  clean(manual: boolean): string[] {
    const all = this.snapshot();
    if (!all.cleanup && !manual) return [];
    const idle = all.idleDays > 0 ? Date.now() - all.idleDays * DAY_MS : null;
    const eligible = all.list.filter(
      (item) => item.sessions === 0 && !item.dirty && (item.merged || (idle !== null && item.lastActivity <= idle)),
    );
    const removed: string[] = [];
    for (const item of eligible) {
      const project = this.catalog.allProjects().find((entry) => entry.id === item.projectId);
      const repo = project?.repos.find((entry) => entry.name === item.repo) ?? project?.repos[0];
      if (!repo) continue;
      try {
        removeWorktree(repo.path, item.path, item.branch, !!(item.branch && item.merged));
        removed.push(item.path);
      } catch {
        // Leave a worktree git refuses to remove.
      }
    }
    for (const project of this.catalog.allProjects()) {
      for (const repo of project.repos.filter((item) => isRepo(item.path))) {
        tryGit(repo.path, ["worktree", "prune"]);
      }
    }
    this.catalog.setKv("worktrees.lastClean", String(Date.now()));
    return removed;
  }

  private set(params: Record<string, unknown>): Worktrees {
    let config = readConfig(this.paths);
    const values: Record<string, boolean | number> = {};
    if (typeof params.cleanup === "boolean") values.cleanup = params.cleanup;
    if (typeof params.idleDays === "number") values.idle_days = params.idleDays;
    config = setTable(config, "worktrees", values);
    writeConfig(this.paths, config);
    return this.snapshot();
  }
}

export function worktreeDirs(root: string): string[] {
  if (!existsSync(root)) return [];
  const out: string[] = [];
  for (const repo of readdirSync(root, { withFileTypes: true })) {
    if (!repo.isDirectory()) continue;
    const dir = join(root, repo.name);
    for (const tree of readdirSync(dir, { withFileTypes: true })) {
      if (tree.isDirectory()) out.push(join(dir, tree.name));
    }
  }
  return out;
}

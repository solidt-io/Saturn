import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync } from "node:fs";
import { basename, dirname, join } from "node:path";

function git(cwd: string, args: string[]): string {
  return execFileSync("git", args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
}

function tryGit(cwd: string, args: string[]): string | null {
  try {
    return git(cwd, args);
  } catch {
    return null;
  }
}

export function isRepo(path: string): boolean {
  return tryGit(path, ["rev-parse", "--is-inside-work-tree"]) === "true";
}

export function currentBranch(path: string): string | null {
  return tryGit(path, ["symbolic-ref", "--quiet", "--short", "HEAD"]);
}

export function branches(path: string): string[] {
  const out = tryGit(path, ["for-each-ref", "--sort=-committerdate", "--format=%(refname:short)", "refs/heads", "refs/remotes"]);
  if (!out) return [];
  const seen = new Set<string>();
  const list: string[] = [];
  for (let b of out.split("\n")) {
    if (!b || b.endsWith("/HEAD")) continue;
    const slash = b.indexOf("/");
    if (b.startsWith("origin/") && slash > 0) b = b.slice(slash + 1);
    if (!seen.has(b)) {
      seen.add(b);
      list.push(b);
    }
  }
  return list;
}

export function worktrees(path: string): { path: string; branch: string | null }[] {
  const out = tryGit(path, ["worktree", "list", "--porcelain"]);
  if (!out) return [];
  const list: { path: string; branch: string | null }[] = [];
  let cur: { path: string; branch: string | null } | null = null;
  for (const line of out.split("\n")) {
    if (line.startsWith("worktree ")) {
      cur = { path: line.slice(9), branch: null };
      list.push(cur);
    } else if (line.startsWith("branch ") && cur) {
      cur.branch = line.slice(7).replace(/^refs\/heads\//, "");
    }
  }
  return list;
}

function slug(s: string): string {
  return s.replace(/[^\w.-]+/g, "-").replace(/^-+|-+$/g, "") || "branch";
}

export function worktreeFor(repo: string, branch: string, root: string): { path: string; created: boolean } {
  const existing = worktrees(repo).find((w) => w.branch === branch);
  if (existing) return { path: existing.path, created: false };
  const dir = join(root, slug(basename(repo)), slug(branch));
  if (existsSync(dir)) return { path: dir, created: false };
  mkdirSync(dirname(dir), { recursive: true });
  const local = tryGit(repo, ["rev-parse", "--verify", "--quiet", `refs/heads/${branch}`]);
  const remote = local ? null : tryGit(repo, ["rev-parse", "--verify", "--quiet", `refs/remotes/origin/${branch}`]);
  if (local) git(repo, ["worktree", "add", dir, branch]);
  else if (remote) git(repo, ["worktree", "add", "--track", "-b", branch, dir, `origin/${branch}`]);
  else git(repo, ["worktree", "add", "-b", branch, dir]);
  return { path: dir, created: true };
}

export function remoteUrl(path: string, remote = "origin"): string | null {
  return tryGit(path, ["remote", "get-url", remote]);
}

export function remoteUrls(path: string, remote = "origin"): string[] {
  const list = [remoteUrl(path, remote), tryGit(path, ["config", "--get", `remote.${remote}.url`])];
  return [...new Set(list.filter((x): x is string => !!x))];
}

export { git, tryGit };

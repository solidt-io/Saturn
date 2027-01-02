import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { branchName, branchSlug } from "./slug.ts";

export type Worktree = {
  path: string;
  branch: string | null;
};

export function git(cwd: string, args: string[]): string {
  try {
    return execFileSync("git", args, {
      cwd,
      maxBuffer: 32 * 1024 * 1024,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();
  } catch (error) {
    const err = error as { stderr?: string; message?: string };
    const detail = String(err.stderr ?? err.message ?? error).trim();
    throw new Error(`Command failed: git ${args.join(" ")}\n${detail}`);
  }
}

export function tryGit(cwd: string, args: string[]): string | null {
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
  const out = tryGit(path, [
    "for-each-ref",
    "--sort=-committerdate",
    "--format=%(refname:short)",
    "refs/heads",
    "refs/remotes",
  ]);
  if (out == null) return [];
  const list: string[] = [];
  for (const raw of out.split("\n")) {
    if (!raw || raw.endsWith("/HEAD")) continue;
    const name = raw.startsWith("origin/") && raw.length > "origin/".length ? raw.slice("origin/".length) : raw;
    if (!list.includes(name)) list.push(name);
  }
  return list;
}

export function worktrees(path: string): Worktree[] {
  const out = tryGit(path, ["worktree", "list", "--porcelain"]);
  if (out == null) return [];
  const list: Worktree[] = [];
  for (const line of out.split("\n")) {
    if (line.startsWith("worktree ")) list.push({ path: line.slice(9), branch: null });
    else if (line.startsWith("branch ") && list.length) {
      const ref = line.slice(7);
      list[list.length - 1]!.branch = ref.startsWith("refs/heads/") ? ref.slice(11) : ref;
    }
  }
  return list;
}

function hasBranch(repo: string, branch: string): boolean {
  return tryGit(repo, ["rev-parse", "--verify", "--quiet", `refs/heads/${branch}`]) !== null;
}

export function worktreeFor(repo: string, branch: string, root: string): { path: string; created: boolean } {
  const existing = worktrees(repo).find((item) => item.branch === branch);
  if (existing) return { path: existing.path, created: false };
  const dir = join(root, branchSlug(basename(repo)), branchSlug(branch));
  if (existsSync(dir)) return { path: dir, created: false };
  mkdirSync(dirname(dir), { recursive: true });
  const local = tryGit(repo, ["rev-parse", "--verify", "--quiet", `refs/heads/${branch}`]);
  const remote =
    local == null
      ? tryGit(repo, ["rev-parse", "--verify", "--quiet", `refs/remotes/origin/${branch}`])
      : null;
  if (local != null) git(repo, ["worktree", "add", dir, branch]);
  else if (remote != null) git(repo, ["worktree", "add", "--track", "-b", branch, dir, `origin/${branch}`]);
  else git(repo, ["worktree", "add", "-b", branch, dir]);
  return { path: dir, created: true };
}

/** The branch new work starts from: origin/HEAD, else main or master, else what is checked out. */
export function defaultBranch(repo: string): string | null {
  const origin = tryGit(repo, ["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"]);
  const named = origin?.startsWith("origin/") ? origin.slice("origin/".length) : null;
  for (const branch of [named, "main", "master"]) {
    if (branch && hasBranch(repo, branch)) return branch;
  }
  return currentBranch(repo);
}

function startPoint(repo: string, base: string): string {
  const remote = `origin/${base}`;
  if (
    hasBranch(repo, base) ||
    tryGit(repo, ["rev-parse", "--verify", "--quiet", `refs/remotes/${remote}`]) == null
  ) {
    return base;
  }
  return remote;
}

export function newWorktree(
  repo: string,
  branch: string,
  base: string,
  root: string,
): { path: string; branch: string } {
  const parent = join(root, branchSlug(basename(repo)));
  let n = 1;
  let name = branch;
  let dir = join(parent, branchSlug(name));
  while (hasBranch(repo, name) || existsSync(dir)) {
    n += 1;
    name = `${branch}-${n}`;
    dir = join(parent, branchSlug(name));
  }
  mkdirSync(parent, { recursive: true });
  git(repo, ["worktree", "add", "-b", name, dir, startPoint(repo, base)]);
  return { path: dir, branch: name };
}

export function restoreWorktree(repo: string, path: string, branch: string, base: string): void {
  mkdirSync(dirname(path), { recursive: true });
  if (hasBranch(repo, branch)) git(repo, ["worktree", "add", path, branch]);
  else git(repo, ["worktree", "add", "-b", branch, path, startPoint(repo, base)]);
}

/** Uncommitted changes or untracked files; a folder git cannot read counts as dirty. */
export function isDirty(path: string): boolean {
  const status = tryGit(path, ["status", "--porcelain"]);
  return status == null || status.length > 0;
}

export function containedIn(repo: string, branch: string, base: string): boolean {
  return tryGit(repo, ["rev-list", "--count", `${base}..${branch}`]) === "0";
}

export function removeWorktree(
  repo: string,
  path: string,
  branch: string | null,
  dropBranch: boolean,
): void {
  git(repo, ["worktree", "remove", path]);
  if (branch && dropBranch) git(repo, ["branch", "-D", branch]);
}

export function remoteUrl(path: string, remote: string): string | null {
  return tryGit(path, ["remote", "get-url", remote]);
}

export function remoteUrls(path: string, remote: string): string[] {
  const out: string[] = [];
  for (const url of [remoteUrl(path, remote), tryGit(path, ["config", "--get", `remote.${remote}.url`])]) {
    if (url && !out.includes(url)) out.push(url);
  }
  return out;
}

export { branchName, branchSlug };

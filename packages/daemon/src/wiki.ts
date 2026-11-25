import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { git, isRepo, remoteUrl, tryGit } from "./git.ts";

export function initWiki(path: string, remote: string | null): void {
  mkdirSync(path, { recursive: true });
  if (!isRepo(path)) git(path, ["init", "-q", "-b", "main"]);
  const index = join(path, "index.md");
  if (!existsSync(index)) {
    writeFileSync(
      index,
      "# Wiki\n\nPlain markdown notes shared by you and your agents. Each project can have its own folder here.\n",
    );
  }
  if (remote) {
    if (remoteUrl(path)) git(path, ["remote", "set-url", "origin", remote]);
    else git(path, ["remote", "add", "origin", remote]);
  }
}

export function syncWiki(path: string, message: string): string {
  if (!isRepo(path)) return "not a git repo";
  git(path, ["add", "-A"]);
  const dirty = tryGit(path, ["diff", "--cached", "--quiet"]) === null;
  const steps: string[] = [];
  if (dirty) {
    git(path, ["-c", "user.name=Saturn", "-c", "user.email=saturn@localhost", "commit", "-q", "--no-verify", "-m", message]);
    steps.push("committed");
  } else steps.push("nothing to commit");
  if (remoteUrl(path)) {
    const branch = tryGit(path, ["symbolic-ref", "--short", "HEAD"]) ?? "main";
    const hasUpstream = tryGit(path, ["ls-remote", "--exit-code", "--heads", "origin", branch]) !== null;
    if (hasUpstream) {
      git(path, ["pull", "-q", "--rebase", "--autostash", "origin", branch]);
      steps.push("pulled");
    }
    git(path, ["push", "-q", "-u", "origin", branch]);
    steps.push("pushed");
  }
  return steps.join(", ");
}

export function dueAt(at: string | null, lastRun: number | null, now = new Date()): boolean {
  if (!at) return false;
  const m = /^(\d{1,2}):(\d{2})$/.exec(at.trim());
  if (!m) return false;
  const slot = new Date(now);
  slot.setHours(Number(m[1]), Number(m[2]), 0, 0);
  if (slot.getTime() > now.getTime()) slot.setDate(slot.getDate() - 1);
  return (lastRun ?? 0) < slot.getTime() && now.getTime() - slot.getTime() < 12 * 3600_000;
}

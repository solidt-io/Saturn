import { describe, expect, it } from "bun:test";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  branchName,
  containedIn,
  currentBranch,
  defaultBranch,
  isDirty,
  isRepo,
  newWorktree,
  removeWorktree,
  restoreWorktree,
} from "../src/git.ts";
import { branchSlug } from "../src/slug.ts";

function repo(): { root: string; path: string } {
  const root = mkdtempSync(join(tmpdir(), "saturn-git-"));
  const path = join(root, "app");
  mkdirSync(path);
  for (const args of [
    ["init", "-q", "-b", "main"],
    ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "one"],
    ["checkout", "-q", "-b", "other"],
  ]) {
    execFileSync("git", args, { cwd: path });
  }
  return { root, path };
}

describe("git helpers", () => {
  it("slugs and names branches from a prompt", () => {
    expect(branchSlug("feat/new thing!")).toBe("feat-new-thing");
    expect(branchSlug("///")).toBe("branch");
    expect(branchName("Fix the flaky login test, please now")).toBe("saturn/fix-the-flaky-login-test");
    expect(branchName("  ?! ")).toBe("saturn/session");
  });

  it("creates, dirties, removes and restores worktrees", () => {
    const { root, path } = repo();
    try {
      expect(isRepo(path)).toBe(true);
      expect(defaultBranch(path)).toBe("main");
      const wt = join(root, "wt");
      const a = newWorktree(path, "saturn/fix", "main", wt);
      const b = newWorktree(path, "saturn/fix", "main", wt);
      expect(a.branch).toBe("saturn/fix");
      expect(b.branch).toBe("saturn/fix-2");
      expect(a.path).not.toBe(b.path);
      expect(isDirty(a.path)).toBe(false);
      expect(containedIn(path, a.branch, "main")).toBe(true);
      writeFileSync(join(b.path, "new.txt"), "x");
      expect(isDirty(b.path)).toBe(true);
      expect(() => removeWorktree(path, b.path, b.branch, true)).toThrow();
      removeWorktree(path, a.path, a.branch, true);
      restoreWorktree(path, a.path, a.branch, "main");
      expect(currentBranch(a.path)).toBe(a.branch);
      removeWorktree(path, a.path, a.branch, false);
      restoreWorktree(path, a.path, a.branch, "main");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});

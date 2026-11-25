import { execFileSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "bun:test";
import { parseConfig } from "../src/config.ts";
import type { ForgeAccountConfig } from "../src/config.ts";
import { attention, ciOf, fastForward, fetchForgejo, fetchGithub, mergeRepos, parseGithub, repoKey, urlPath } from "../src/forge.ts";
import type { Fetch } from "../src/forge.ts";

const gh: ForgeAccountConfig = { id: "github", kind: "github", host: "github.com", url: "https://github.com", tokenFile: null, tokenEnv: null };

const ghData = {
  data: {
    viewer: {
      login: "me",
      repositories: {
        nodes: [
          { nameWithOwner: "me/app", url: "https://github.com/me/app", sshUrl: "git@github.com:me/app.git", pushedAt: "2026-11-20T10:00:00Z", defaultBranchRef: { name: "main", target: { statusCheckRollup: { state: "FAILURE" } } } },
          { nameWithOwner: "me/quiet", url: "https://github.com/me/quiet", sshUrl: "git@github.com:me/quiet.git", pushedAt: "2026-11-24T10:00:00Z", defaultBranchRef: null },
        ],
      },
    },
    review: {
      nodes: [
        {
          number: 12, title: "Add retries", url: "https://github.com/org/lib/pull/12", updatedAt: "2026-11-24T09:00:00Z", isDraft: false,
          headRefName: "retries", baseRefName: "main", additions: 40, deletions: 3, reviewDecision: "REVIEW_REQUIRED", isCrossRepository: true,
          author: { login: "ann" }, repository: { nameWithOwner: "org/lib" }, labels: { nodes: [{ name: "perf" }] },
          commits: { nodes: [{ commit: { statusCheckRollup: { state: "PENDING" } } }] },
        },
      ],
    },
    mine: {
      nodes: [
        {
          number: 5, title: "Fix login", url: "https://github.com/me/app/pull/5", updatedAt: "2026-11-23T09:00:00Z", isDraft: true,
          headRefName: "fix-login", baseRefName: "main", additions: 2, deletions: 2, reviewDecision: "CHANGES_REQUESTED", isCrossRepository: false,
          author: { login: "me" }, repository: { nameWithOwner: "me/app" }, labels: { nodes: [] },
          commits: { nodes: [{ commit: { statusCheckRollup: null } }] },
        },
        {},
      ],
    },
    issues: { nodes: [{ number: 9, title: "Docs", url: "https://github.com/me/app/issues/9", updatedAt: "2026-11-22T09:00:00Z", author: null, repository: { nameWithOwner: "me/app" }, labels: { nodes: [] } }] },
  },
};

describe("forge", () => {
  it("normalizes remote URLs", () => {
    expect(repoKey("git@github.com:Me/App.git")).toBe("github.com/me/app");
    expect(repoKey("https://github.com/me/app")).toBe("github.com/me/app");
    expect(repoKey("ssh://git@codeberg.org:2222/me/app.git")).toBe("codeberg.org/me/app");
    expect(repoKey("https://user:pw@git.example.com/me/app.git/")).toBe("git.example.com/me/app");
    expect(repoKey("not a url")).toBeNull();
    expect(urlPath("git@github.com:Me/App.git")).toBe("github.com/Me/App");
  });

  it("maps CI states", () => {
    expect([ciOf("SUCCESS"), ciOf("ERROR"), ciOf("expected"), ciOf("warning"), ciOf(null)]).toEqual(["success", "failure", "pending", "pending", null]);
  });

  it("parses the GitHub query", () => {
    const r = parseGithub("github", ghData);
    expect(r.user).toBe("me");
    expect(r.repos[0]).toMatchObject({ name: "me/app", ci: "failure", cloneUrl: "git@github.com:me/app.git" });
    expect(r.repos[1].ci).toBeNull();
    expect(r.items).toHaveLength(3);
    expect(r.items[0]).toMatchObject({ kind: "review", repo: "org/lib", branch: "retries", fork: true, ci: "pending", review: "required", labels: ["perf"], author: "ann" });
    expect(r.items[1]).toMatchObject({ kind: "pr", draft: true, review: "changes", ci: null });
    expect(r.items[2]).toMatchObject({ kind: "issue", number: 9, author: null });
  });

  it("runs gh and explains a missing login", async () => {
    const calls: string[][] = [];
    const ok = await fetchGithub({ ...gh, host: "ghe.example.com" }, async (cmd, args) => {
      calls.push([cmd, ...args]);
      return JSON.stringify(ghData);
    });
    expect(calls[0].slice(0, 3)).toEqual(["gh", "api", "graphql"]);
    expect(calls[0].slice(-2)).toEqual(["--hostname", "ghe.example.com"]);
    expect(ok.account.user).toBe("me");
    const bad = await fetchGithub(gh, async () => {
      throw new Error("HTTP 401: Bad credentials");
    });
    expect(bad.account.error).toContain("gh auth login");
    expect(bad.items).toEqual([]);
  });

  it("reads a Forgejo instance over its API", async () => {
    process.env.SATURN_FORGE_TEST = "tok";
    const seen: string[] = [];
    const routes: Record<string, unknown> = {
      "/user": { login: "me" },
      "/user/repos?limit=50": [
        { full_name: "me/site", html_url: "https://code.example/me/site", ssh_url: "git@code.example:me/site.git", updated_at: "2026-11-20T00:00:00Z", default_branch: "main" },
        { full_name: "me/old", archived: true },
      ],
      "/repos/issues/search?type=pulls&state=open&review_requested=true&limit=50": [
        { number: 4, title: "Theme", html_url: "https://code.example/me/site/pulls/4", user: { login: "bo" }, updated_at: "2026-11-21T00:00:00Z", labels: [{ name: "ui" }], repository: { full_name: "me/site" }, pull_request: { draft: false } },
      ],
      "/repos/issues/search?type=pulls&state=open&created=true&limit=50": [],
      "/repos/issues/search?type=issues&state=open&assigned=true&limit=50": [
        { number: 2, title: "Broken link", html_url: "https://code.example/me/site/issues/2", user: { login: "cy" }, updated_at: "2026-11-19T00:00:00Z", labels: [], repository: { full_name: "me/site" } },
      ],
      "/repos/me/site/commits/main/status": { state: "success", total_count: 1 },
      "/repos/me/site/pulls/4": { head: { ref: "theme", sha: "abc", repo: { full_name: "bo/site" } }, base: { ref: "main" }, additions: 9, deletions: 1 },
      "/repos/me/site/commits/abc/status": { state: "failure", total_count: 2 },
    };
    const f: Fetch = async (url, init) => {
      const path = url.replace("https://code.example/api/v1", "");
      seen.push(`${init?.headers?.authorization} ${path}`);
      const body = routes[path];
      return { ok: body !== undefined, status: body ? 200 : 404, json: async () => body, text: async () => "nope" };
    };
    const acc: ForgeAccountConfig = { id: "home", kind: "forgejo", host: "code.example", url: "https://code.example", tokenFile: null, tokenEnv: "SATURN_FORGE_TEST" };
    const r = await fetchForgejo(acc, f);
    expect(r.account).toMatchObject({ user: "me", error: null });
    expect(r.repos).toEqual([{ forge: "home", name: "me/site", url: "https://code.example/me/site", cloneUrl: "git@code.example:me/site.git", ci: "success", pushedAt: Date.parse("2026-11-20T00:00:00Z") }]);
    expect(r.items[0]).toMatchObject({ kind: "review", branch: "theme", base: "main", fork: true, ci: "failure", additions: 9, labels: ["ui"] });
    expect(r.items[1]).toMatchObject({ kind: "issue", number: 2 });
    expect(seen.every((s) => s.startsWith("token tok "))).toBe(true);
    delete process.env.SATURN_FORGE_TEST;
    const none = await fetchForgejo(acc, f);
    expect(none.account.error).toContain("no token");
  });

  it("sorts repos by what needs you and links local projects", () => {
    const { repos, items } = parseGithub("github", ghData);
    const merged = mergeRepos(repos, items, new Map([["github.com/me/app", "p1"]]), () => "github.com");
    expect(merged.map((r) => [r.name, r.attention, r.projectId])).toEqual([
      ["me/app", 5, "p1"],
      ["org/lib", 3, null],
      ["me/quiet", 0, null],
    ]);
    expect(merged[1].url).toBe("https://github.com/org/lib");
    expect(attention("me/app", "other", items, null)).toBe(0);
  });

  it("configures forges", () => {
    const c = parseConfig({ forge: { clone_dir: "/src", github: { enabled: false }, home: { kind: "forgejo", url: "https://code.example/", token_file: "/t" }, bad: { kind: "forgejo" } } });
    expect(c.forge.cloneDir).toBe("/src");
    expect(c.forge.accounts).toEqual([{ id: "home", kind: "forgejo", host: "code.example", url: "https://code.example", tokenFile: "/t", tokenEnv: null }]);
    expect(parseConfig({}).forge.accounts.map((a) => a.id)).toEqual(["github"]);
  });
});

describe("fastForward", () => {
  const git = (cwd: string, ...args: string[]) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@t", ...args], { cwd, encoding: "utf8" }).trim();
  const commit = (cwd: string, file: string, text: string) => {
    writeFileSync(join(cwd, file), text);
    git(cwd, "add", file);
    git(cwd, "commit", "-qm", file);
    return git(cwd, "rev-parse", "HEAD");
  };

  it("moves a stale branch to the pull request head and leaves local work alone", async () => {
    const dir = mkdtempSync(join(tmpdir(), "saturn-ff-"));
    git(dir, "init", "-q", "-b", "main");
    const base = commit(dir, "a", "1");
    const head = commit(dir, "b", "2");
    git(dir, "reset", "-q", "--hard", base);

    expect(await fastForward(dir, head, "main")).toBeNull();
    expect(git(dir, "rev-parse", "HEAD")).toBe(head);
    expect(await fastForward(dir, head, "main")).toBeNull();

    git(dir, "reset", "-q", "--hard", base);
    writeFileSync(join(dir, "a"), "dirty");
    expect(await fastForward(dir, head, "main")).toContain("uncommitted changes");
    expect(git(dir, "rev-parse", "HEAD")).toBe(base);

    git(dir, "checkout", "-q", "--", "a");
    commit(dir, "c", "mine");
    expect(await fastForward(dir, head, "main")).toContain("local commits");
  });
});

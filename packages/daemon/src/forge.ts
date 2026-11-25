import { execFile } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import type { CiState, ForgeAccount, ForgeItem, ForgeRepo } from "@saturn/protocol";
import type { ForgeAccountConfig } from "./config.ts";

export type Run = (cmd: string, args: string[]) => Promise<string>;
export type Fetch = (url: string, init?: { method?: string; headers?: Record<string, string>; body?: string }) => Promise<{
  ok: boolean;
  status: number;
  json(): Promise<unknown>;
  text(): Promise<string>;
}>;

export type RawRepo = Omit<ForgeRepo, "projectId" | "attention">;

export interface Fetched {
  account: ForgeAccount;
  repos: RawRepo[];
  items: ForgeItem[];
}

type J = Record<string, unknown>;

const obj = (v: unknown): J => (v && typeof v === "object" && !Array.isArray(v) ? (v as J) : {});
const arr = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const str = (v: unknown): string | null => (typeof v === "string" ? v : null);
const num = (v: unknown): number | null => (typeof v === "number" ? v : null);
const time = (v: unknown): number => {
  const t = typeof v === "string" ? Date.parse(v) : NaN;
  return Number.isFinite(t) ? t : 0;
};

export const run: Run = (cmd, args) =>
  new Promise((resolve, reject) => {
    execFile(cmd, args, { timeout: 30_000, maxBuffer: 32 * 1024 * 1024 }, (err, stdout, stderr) => {
      if (err) reject(new Error((stderr || err.message).trim().split("\n")[0]));
      else resolve(stdout);
    });
  });

/** git or gh cloning: a big repo takes longer than run's 30 s, and a credential prompt would hang with no terminal. */
export const cloneRun: Run = (cmd, args) =>
  new Promise((resolve, reject) => {
    execFile(cmd, args, { timeout: 15 * 60_000, maxBuffer: 32 * 1024 * 1024, env: { ...process.env, GIT_TERMINAL_PROMPT: "0" } }, (err, stdout, stderr) => {
      const lines = (stderr || err?.message || "").trim().split("\n");
      if (err) reject(new Error(lines.filter((l) => /fatal|error|denied|not found/i.test(l)).join(" ") || lines[lines.length - 1]));
      else resolve(stdout);
    });
  });

export function ciOf(state: unknown): CiState {
  switch (String(state ?? "").toLowerCase()) {
    case "success":
      return "success";
    case "failure":
    case "error":
      return "failure";
    case "pending":
    case "expected":
    case "warning":
      return "pending";
    default:
      return null;
  }
}

/** "host/owner/name" for an https, ssh:// or scp-style git URL, in the URL's own case. */
export function urlPath(url: string | null): string | null {
  if (!url) return null;
  let u = url.trim();
  const scp = /^[\w.-]+@([^:/]+):(.+)$/.exec(u);
  if (scp) u = `${scp[1]}/${scp[2]}`;
  else {
    try {
      const p = new URL(u);
      u = `${p.hostname}${p.pathname}`;
    } catch {
      return null;
    }
  }
  return u.replace(/\/+$/, "").replace(/\.git$/, "");
}

export function repoKey(url: string | null): string | null {
  return urlPath(url)?.toLowerCase() ?? null;
}

const GITHUB_QUERY = `
query {
  viewer {
    login
    repositories(first: 60, orderBy: {field: PUSHED_AT, direction: DESC}, affiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER], isArchived: false) {
      nodes { nameWithOwner url sshUrl pushedAt defaultBranchRef { name target { ... on Commit { statusCheckRollup { state } } } } }
    }
  }
  review: search(query: "is:open is:pr review-requested:@me archived:false", type: ISSUE, first: 50) { nodes { ...PR } }
  mine: search(query: "is:open is:pr author:@me archived:false", type: ISSUE, first: 50) { nodes { ...PR } }
  issues: search(query: "is:open is:issue assignee:@me archived:false", type: ISSUE, first: 50) {
    nodes { ... on Issue { number title url updatedAt author { login } repository { nameWithOwner } labels(first: 6) { nodes { name } } } }
  }
}
fragment PR on PullRequest {
  number title url updatedAt isDraft headRefName baseRefName additions deletions reviewDecision isCrossRepository
  author { login } repository { nameWithOwner }
  labels(first: 6) { nodes { name } }
  commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }
}`;

function reviewOf(v: unknown): ForgeItem["review"] {
  if (v === "APPROVED") return "approved";
  if (v === "CHANGES_REQUESTED") return "changes";
  if (v === "REVIEW_REQUIRED") return "required";
  return null;
}

function labels(v: unknown): string[] {
  return arr(obj(v).nodes)
    .map((n) => str(obj(n).name))
    .filter((x): x is string => !!x);
}

export function parseGithub(id: string, data: unknown): { user: string | null; repos: RawRepo[]; items: ForgeItem[] } {
  const d = obj(obj(data).data);
  const viewer = obj(d.viewer);
  const repos: RawRepo[] = arr(obj(viewer.repositories).nodes).map((n) => {
    const r = obj(n);
    const target = obj(obj(r.defaultBranchRef).target);
    return {
      forge: id,
      name: str(r.nameWithOwner) ?? "",
      url: str(r.url) ?? "",
      cloneUrl: str(r.sshUrl) ?? str(r.url) ?? "",
      ci: ciOf(obj(target.statusCheckRollup).state),
      pushedAt: time(r.pushedAt),
    };
  });
  const pr = (kind: "review" | "pr") => (n: unknown): ForgeItem => {
    const p = obj(n);
    const commit = obj(obj(arr(obj(p.commits).nodes)[0]).commit);
    return {
      kind,
      forge: id,
      repo: str(obj(p.repository).nameWithOwner) ?? "",
      number: num(p.number) ?? 0,
      title: str(p.title) ?? "",
      url: str(p.url) ?? "",
      author: str(obj(p.author).login),
      updatedAt: time(p.updatedAt),
      draft: p.isDraft === true,
      branch: str(p.headRefName),
      base: str(p.baseRefName),
      fork: p.isCrossRepository === true,
      additions: num(p.additions),
      deletions: num(p.deletions),
      ci: ciOf(obj(commit.statusCheckRollup).state),
      review: reviewOf(p.reviewDecision),
      labels: labels(p.labels),
    };
  };
  const issue = (n: unknown): ForgeItem => {
    const p = obj(n);
    return {
      kind: "issue",
      forge: id,
      repo: str(obj(p.repository).nameWithOwner) ?? "",
      number: num(p.number) ?? 0,
      title: str(p.title) ?? "",
      url: str(p.url) ?? "",
      author: str(obj(p.author).login),
      updatedAt: time(p.updatedAt),
      draft: false,
      branch: null,
      base: null,
      fork: false,
      additions: null,
      deletions: null,
      ci: null,
      review: null,
      labels: labels(p.labels),
    };
  };
  const valid = (x: ForgeItem) => !!x.repo && x.number > 0;
  return {
    user: str(viewer.login),
    repos: repos.filter((r) => r.name),
    items: [
      ...arr(obj(d.review).nodes).map(pr("review")),
      ...arr(obj(d.mine).nodes).map(pr("pr")),
      ...arr(obj(d.issues).nodes).map(issue),
    ].filter(valid),
  };
}

export async function fetchGithub(acc: ForgeAccountConfig, exec: Run = run): Promise<Fetched> {
  const account: ForgeAccount = { id: acc.id, kind: "github", host: acc.host, user: null, error: null };
  try {
    const args = ["api", "graphql", "-f", `query=${GITHUB_QUERY}`];
    if (acc.host !== "github.com") args.push("--hostname", acc.host);
    const out = await exec("gh", args);
    const parsed = parseGithub(acc.id, JSON.parse(out));
    account.user = parsed.user;
    return { account, repos: parsed.repos, items: parsed.items };
  } catch (e) {
    const msg = (e as Error).message;
    account.error = /ENOENT/.test(msg) ? "gh is not installed" : /auth|login|401/i.test(msg) ? `gh is not logged in to ${acc.host}: run gh auth login` : msg;
    return { account, repos: [], items: [] };
  }
}

export function forgeToken(acc: ForgeAccountConfig): string | null {
  if (acc.tokenEnv && process.env[acc.tokenEnv]) return process.env[acc.tokenEnv]!.trim();
  if (acc.tokenFile && existsSync(acc.tokenFile)) return readFileSync(acc.tokenFile, "utf8").trim() || null;
  return null;
}

export class ForgejoApi {
  private base: string;
  private token: string | null;
  private f: Fetch;

  constructor(url: string, token: string | null, f: Fetch = fetch as unknown as Fetch) {
    this.base = `${url.replace(/\/+$/, "")}/api/v1`;
    this.token = token;
    this.f = f;
  }

  async call<T>(path: string, init?: { method?: string; body?: unknown }): Promise<T> {
    const headers: Record<string, string> = { accept: "application/json" };
    if (this.token) headers.authorization = `token ${this.token}`;
    if (init?.body !== undefined) headers["content-type"] = "application/json";
    const r = await this.f(`${this.base}${path}`, {
      method: init?.method ?? "GET",
      headers,
      body: init?.body === undefined ? undefined : JSON.stringify(init.body),
    });
    if (!r.ok) {
      const text = await r.text().catch(() => "");
      throw new Error(`${r.status} ${path}${text ? `: ${text.slice(0, 160)}` : ""}`);
    }
    return (await r.json()) as T;
  }
}

async function limit<T, R>(list: T[], n: number, fn: (x: T) => Promise<R>): Promise<R[]> {
  const out: R[] = new Array(list.length);
  let i = 0;
  const worker = async () => {
    while (i < list.length) {
      const k = i++;
      out[k] = await fn(list[k]);
    }
  };
  await Promise.all(Array.from({ length: Math.min(n, list.length) }, worker));
  return out;
}

export async function fetchForgejo(acc: ForgeAccountConfig, f?: Fetch): Promise<Fetched> {
  const account: ForgeAccount = { id: acc.id, kind: "forgejo", host: acc.host, user: null, error: null };
  const token = forgeToken(acc);
  if (!token) {
    account.error = `no token: set token_file or token_env under [forge.${acc.id}]`;
    return { account, repos: [], items: [] };
  }
  const api = new ForgejoApi(acc.url, token, f);
  try {
    const user = await api.call<J>("/user");
    account.user = str(user.login);
    const [repoList, review, mine, issues] = await Promise.all([
      api.call<unknown[]>("/user/repos?limit=50"),
      api.call<unknown[]>("/repos/issues/search?type=pulls&state=open&review_requested=true&limit=50"),
      api.call<unknown[]>("/repos/issues/search?type=pulls&state=open&created=true&limit=50"),
      api.call<unknown[]>("/repos/issues/search?type=issues&state=open&assigned=true&limit=50"),
    ]);
    const repos: (RawRepo & { _branch: string | null })[] = arr(repoList)
      .map((n) => obj(n))
      .filter((r) => r.archived !== true)
      .sort((a, b) => time(b.updated_at) - time(a.updated_at))
      .slice(0, 40)
      .map((r) => ({
        forge: acc.id,
        name: str(r.full_name) ?? "",
        url: str(r.html_url) ?? "",
        cloneUrl: str(r.ssh_url) || str(r.clone_url) || "",
        ci: null as CiState,
        pushedAt: time(r.updated_at),
        _branch: str(r.default_branch),
      }))
      .filter((r) => r.name);
    await limit(repos, 6, async (r) => {
      if (!r._branch) return;
      const s = await api.call<J>(`/repos/${r.name}/commits/${encodeURIComponent(r._branch)}/status`).catch(() => ({}) as J);
      r.ci = ciOf(s.total_count === 0 ? null : s.state);
    });
    const base = (kind: ForgeItem["kind"]) => (n: unknown): ForgeItem => {
      const p = obj(n);
      return {
        kind,
        forge: acc.id,
        repo: str(obj(p.repository).full_name) ?? "",
        number: num(p.number) ?? 0,
        title: str(p.title) ?? "",
        url: str(p.html_url) ?? "",
        author: str(obj(p.user).login),
        updatedAt: time(p.updated_at),
        draft: obj(p.pull_request).draft === true,
        branch: null,
        base: null,
        fork: false,
        additions: null,
        deletions: null,
        ci: null,
        review: null,
        labels: arr(p.labels)
          .map((l) => str(obj(l).name))
          .filter((x): x is string => !!x),
      };
    };
    const prs = [...arr(review).map(base("review")), ...arr(mine).map(base("pr"))].filter((x) => x.repo && x.number);
    await limit(prs.slice(0, 40), 6, async (it) => {
      const pr = await api.call<J>(`/repos/${it.repo}/pulls/${it.number}`).catch(() => null);
      if (!pr) return;
      const head = obj(pr.head);
      it.branch = str(head.ref);
      it.base = str(obj(pr.base).ref);
      it.fork = str(obj(head.repo).full_name) !== it.repo;
      it.draft = pr.draft === true || it.draft;
      it.additions = num(pr.additions);
      it.deletions = num(pr.deletions);
      const sha = str(head.sha);
      if (sha) {
        const s = await api.call<J>(`/repos/${it.repo}/commits/${sha}/status`).catch(() => ({}) as J);
        it.ci = ciOf(s.total_count === 0 ? null : s.state);
      }
    });
    const items = [...prs, ...arr(issues).map(base("issue")).filter((x) => x.repo && x.number)];
    return { account, repos: repos.map(({ _branch, ...r }) => r), items };
  } catch (e) {
    account.error = (e as Error).message;
    return { account, repos: [], items: [] };
  }
}

export function attention(repo: string, forge: string, items: ForgeItem[], ci: CiState): number {
  let n = ci === "failure" ? 2 : 0;
  for (const it of items) {
    if (it.repo !== repo || it.forge !== forge) continue;
    if (it.kind === "review") n += 3;
    else if (it.kind === "pr") n += it.ci === "failure" ? 3 : it.review === "changes" ? 2 : it.review === "approved" ? 1 : 0;
    else n += 1;
  }
  return n;
}

export function mergeRepos(raw: RawRepo[], items: ForgeItem[], local: Map<string, string>, hostOf: (forge: string) => string): ForgeRepo[] {
  const seen = new Map<string, ForgeRepo>();
  const key = (forge: string, name: string) => `${forge}:${name.toLowerCase()}`;
  for (const r of raw) {
    seen.set(key(r.forge, r.name), { ...r, projectId: null, attention: 0 });
  }
  for (const it of items) {
    const k = key(it.forge, it.repo);
    if (seen.has(k)) continue;
    const url = it.url.replace(/\/(pull|pulls|issues)\/\d+$/, "");
    seen.set(k, { forge: it.forge, name: it.repo, url, cloneUrl: `${url}.git`, ci: null, pushedAt: it.updatedAt, projectId: null, attention: 0 });
  }
  const out = [...seen.values()];
  for (const r of out) {
    r.projectId = local.get(`${hostOf(r.forge)}/${r.name}`.toLowerCase()) ?? null;
    r.attention = attention(r.name, r.forge, items, r.ci);
  }
  return out.sort((a, b) => b.attention - a.attention || b.pushedAt - a.pushedAt);
}

export async function fastForward(cwd: string, head: string, branch: string, exec: Run = run): Promise<string | null> {
  const git = (...args: string[]) => exec("git", ["-C", cwd, ...args]).then((s) => s.trim());
  const cur = await git("rev-parse", "HEAD");
  if (cur === head) return null;
  const ahead = await git("merge-base", "--is-ancestor", cur, head).then(
    () => false,
    () => true,
  );
  if (ahead) return `${branch} has local commits that are not in the pull request, so it was left as is.`;
  if (await git("status", "--porcelain", "--untracked-files=no")) return `${branch} has uncommitted changes, so it was not updated to the pull request head.`;
  await git("merge", "--ff-only", "-q", head);
  return null;
}

import { promisify } from "node:util";
import { execFile, execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join } from "node:path";
import type {
  CiState,
  ForgeAccount,
  ForgeBrowseComment,
  ForgeBrowseDetail,
  ForgeBrowseReviewer,
  ForgeCheck,
  ForgeDetail,
  ForgeItem,
  ForgeItemState,
  ForgeKind,
  ForgeListed,
  ForgeOpened,
  ForgeRepo,
  ForgeReviewer,
  ForgeState,
  Project,
  Result,
  Repo,
  ReviewState,
  Session,
} from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";
import { readConfig } from "./config.ts";
import type { SaturnPaths } from "./home.ts";
import { slug } from "./slug.ts";
import type { WorktreeService } from "./worktrees.ts";

type Emit = (event: string, data: unknown) => void;

export type ForgeAccountConfig = {
  id: string;
  kind: ForgeKind;
  host: string;
  url: string;
  tokenFile: string | null;
  tokenEnv: string | null;
};

type RawRepo = {
  forge: string;
  name: string;
  url: string;
  cloneUrl: string;
  ci: CiState;
  pushedAt: number;
};

type Fetched = { account: ForgeAccount; repos: RawRepo[]; items: ForgeItem[] };

const EMPTY: ForgeState = {
  accounts: [],
  repos: [],
  items: [],
  fetchedAt: null,
  loading: false,
};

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

function git(cwd: string, args: string[]): string {
  return execFileSync("git", args, {
    cwd,
    maxBuffer: 32 * 1024 * 1024,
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

function run(cmd: string, args: string[], timeout = 30_000): string {
  try {
    return execFileSync(cmd, args, {
      encoding: "utf8",
      timeout,
      stdio: ["ignore", "pipe", "pipe"],
      maxBuffer: 32 * 1024 * 1024,
    });
  } catch (error) {
    const err = error as { stderr?: string; message?: string };
    const text = (err.stderr || err.message || String(error)).trim();
    throw new Error(text.split("\n")[0] ?? text);
  }
}

/** git or gh cloning: a big repo takes longer than run's 30 s, and a credential prompt would hang with no terminal. */
export function cloneRun(cmd: string, args: string[]): string {
  try {
    return execFileSync(cmd, args, {
      encoding: "utf8",
      timeout: 15 * 60_000,
      stdio: ["ignore", "pipe", "pipe"],
      maxBuffer: 32 * 1024 * 1024,
      env: { ...process.env, GIT_TERMINAL_PROMPT: "0" },
    });
  } catch (error) {
    const err = error as { stderr?: string; message?: string };
    const text = String(err.stderr || err.message || error).trim();
    const lines = text.split("\n");
    const hits = lines.filter((line) => /fatal|error|denied|not found/i.test(line));
    throw new Error(hits.join(" ") || lines.at(-1) || text);
  }
}

function ghRepo(acc: ForgeAccountConfig, repo: string): string {
  return acc.host === "github.com" ? repo : `${acc.host}/${repo}`;
}

function expandHome(path: string): string {
  if (path === "~") return homedir();
  if (path.startsWith("~/")) return join(homedir(), path.slice(2));
  return path;
}

function hostOfUrl(url: string): string {
  try {
    const parsed = new URL(url);
    return parsed.port ? `${parsed.hostname}:${parsed.port}` : parsed.hostname;
  } catch {
    return url;
  }
}

function tableValue(body: string, key: string): string | null {
  const quoted = new RegExp(`^\\s*${key}\\s*=\\s*"([^"]*)"`, "m").exec(body);
  if (quoted) return quoted[1] ?? null;
  const bare = new RegExp(`^\\s*${key}\\s*=\\s*(\\S+)`, "m").exec(body);
  return bare?.[1] ?? null;
}

function tableFlag(body: string, key: string): boolean | null {
  const match = new RegExp(`^\\s*${key}\\s*=\\s*(true|false)`, "m").exec(body);
  if (!match) return null;
  return match[1] === "true";
}

export function forgeAccounts(config: string): ForgeAccountConfig[] {
  const out: ForgeAccountConfig[] = [];
  const blocks = config.split(/\n(?=\[)/);
  let githubEnabled = true;
  let githubHost = "github.com";
  for (const block of blocks) {
    const header = /^\[([^\]]+)\]/.exec(block);
    if (!header) continue;
    const name = header[1]!;
    const body = block.slice(header[0].length);
    if (name === "forge.github") {
      if (tableFlag(body, "enabled") === false) githubEnabled = false;
      githubHost = tableValue(body, "host") ?? githubHost;
    }
  }
  if (githubEnabled) {
    out.push({
      id: "github",
      kind: "github",
      host: githubHost,
      url: `https://${githubHost}`,
      tokenFile: null,
      tokenEnv: null,
    });
  }
  for (const block of blocks) {
    const header = /^\[forge\.([^\]]+)\]/.exec(block);
    if (!header) continue;
    const id = header[1]!;
    if (id === "github") continue;
    const body = block.slice(header[0].length);
    if (tableFlag(body, "enabled") === false) continue;
    const kind: ForgeKind = tableValue(body, "kind") === "github" ? "github" : "forgejo";
    const url = (tableValue(body, "url") ?? (kind === "github" ? `https://${tableValue(body, "host") ?? "github.com"}` : "")).replace(
      /\/+$/,
      "",
    );
    if (!url) continue;
    out.push({
      id,
      kind,
      host: tableValue(body, "host") ?? hostOfUrl(url),
      url,
      tokenFile: tableValue(body, "token_file") ? expandHome(tableValue(body, "token_file")!) : null,
      tokenEnv: tableValue(body, "token_env"),
    });
  }
  return out;
}

function forgeToken(acc: ForgeAccountConfig): string | null {
  if (acc.tokenEnv) {
    const value = process.env[acc.tokenEnv]?.trim();
    if (value) return value;
  }
  if (!acc.tokenFile) return null;
  try {
    const value = readFileSync(acc.tokenFile, "utf8").trim();
    return value || null;
  } catch {
    return null;
  }
}

function parseDate(value: unknown): number {
  if (typeof value !== "string" || !value.trim()) return 0;
  const ms = Date.parse(value);
  return Number.isFinite(ms) ? ms : 0;
}

function ciOf(state: unknown): CiState {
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

function statusCi(status: Record<string, unknown> | null): CiState {
  if (!status) return null;
  if (status.total_count === 0) return null;
  return ciOf(status.state);
}

function reviewOf(value: unknown): ReviewState {
  if (value === "APPROVED") return "approved";
  if (value === "CHANGES_REQUESTED") return "changes";
  if (value === "REVIEW_REQUIRED") return "required";
  return null;
}

function labelNames(list: unknown): string[] {
  if (!Array.isArray(list)) return [];
  return list
    .map((item) => (item && typeof item === "object" ? String((item as { name?: unknown }).name ?? "") : ""))
    .filter(Boolean);
}

function emptyItem(kind: ForgeItem["kind"], forge: string, repo: string, number: number): ForgeItem {
  return {
    kind,
    forge,
    repo,
    number,
    title: "",
    url: "",
    author: null,
    updatedAt: 0,
    draft: false,
    branch: null,
    base: null,
    fork: false,
    additions: null,
    deletions: null,
    ci: null,
    review: null,
    labels: [],
  };
}

const SCP = /^[A-Za-z0-9_.-]+@([^:/]+):(.+)$/;

export function urlPath(url: string | null | undefined): string | null {
  if (!url) return null;
  let path = url.trim();
  const scp = SCP.exec(path);
  if (scp) path = `${scp[1]}/${scp[2]}`;
  else {
    try {
      const parsed = new URL(path);
      path = `${parsed.host}${parsed.pathname}`;
    } catch {
      return null;
    }
  }
  path = path.replace(/\/+$/, "").replace(/\.git$/, "");
  return path || null;
}

export function repoKey(url: string | null | undefined): string | null {
  const path = urlPath(url);
  if (!path) return null;
  return path.replace(/^([^/]+):\d+\//, "$1/").toLowerCase();
}

function matchKey(host: string, name: string): string {
  return `${host.replace(/:\d+$/, "")}/${name}`.toLowerCase();
}

async function mapLimit<T, R>(items: T[], limit: number, fn: (item: T) => Promise<R>): Promise<R[]> {
  const out: R[] = new Array(items.length);
  let next = 0;
  async function worker(): Promise<void> {
    while (next < items.length) {
      const index = next++;
      out[index] = await fn(items[index]!);
    }
  }
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, () => worker()));
  return out;
}

class ForgejoApi {
  private readonly base: string;
  private readonly token: string | null;

  constructor(url: string, token: string | null) {
    this.base = `${url.replace(/\/+$/, "")}/api/v1`;
    this.token = token;
  }

  async get<T>(path: string): Promise<T> {
    return this.call<T>(path, "GET");
  }

  async diff(path: string): Promise<string> {
    const headers: Record<string, string> = {};
    if (this.token) headers.authorization = `token ${this.token}`;
    const response = await fetch(`${this.base}${path}`, { headers, signal: AbortSignal.timeout(30_000) });
    if (!response.ok) throw new Error(`${response.status} ${path}`);
    const text = await response.text();
    if (text.length > 32 * 1024 * 1024) throw new Error("Diff exceeds 32 MiB");
    return text;
  }

  async call<T>(path: string, method: string, body?: unknown): Promise<T> {
    const headers: Record<string, string> = { accept: "application/json" };
    if (this.token) headers.authorization = `token ${this.token}`;
    if (body !== undefined) headers["content-type"] = "application/json";
    const response = await fetch(`${this.base}${path}`, {
      method,
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: AbortSignal.timeout(30_000),
    });
    const text = await response.text();
    if (!response.ok) {
      const tail = text ? `: ${text.slice(0, 160)}` : "";
      throw new Error(`${response.status} ${path}${tail}`);
    }
    if (!text) return null as T;
    return JSON.parse(text) as T;
  }
}

function parseGithub(id: string, data: Record<string, unknown>): { user: string | null; repos: RawRepo[]; items: ForgeItem[] } {
  const root = (data.data ?? {}) as Record<string, unknown>;
  const viewer = (root.viewer ?? {}) as Record<string, unknown>;
  const reposRaw = (((viewer.repositories as Record<string, unknown> | undefined)?.nodes ?? []) as Record<string, unknown>[]);
  const repos = reposRaw
    .map((repo) => {
      const branch = (repo.defaultBranchRef ?? {}) as Record<string, unknown>;
      const target = (branch.target ?? {}) as Record<string, unknown>;
      const rollup = (target.statusCheckRollup ?? {}) as Record<string, unknown>;
      return {
        forge: id,
        name: String(repo.nameWithOwner ?? ""),
        url: String(repo.url ?? ""),
        cloneUrl: String(repo.sshUrl || repo.url || ""),
        ci: ciOf(rollup.state),
        pushedAt: parseDate(repo.pushedAt),
      };
    })
    .filter((repo) => repo.name);
  const pr = (kind: ForgeItem["kind"]) => (node: Record<string, unknown>): ForgeItem => {
    const commits = (((node.commits as Record<string, unknown> | undefined)?.nodes ?? []) as Record<string, unknown>[]);
    const commit = ((commits[0]?.commit ?? {}) as Record<string, unknown>);
    const rollup = (commit.statusCheckRollup ?? {}) as Record<string, unknown>;
    const labels = (((node.labels as Record<string, unknown> | undefined)?.nodes ?? []) as unknown[]);
    return {
      ...emptyItem(kind, id, String((node.repository as Record<string, unknown> | undefined)?.nameWithOwner ?? ""), Number(node.number ?? 0)),
      title: String(node.title ?? ""),
      url: String(node.url ?? ""),
      author: ((node.author as Record<string, unknown> | undefined)?.login as string | undefined) ?? null,
      updatedAt: parseDate(node.updatedAt),
      draft: node.isDraft === true,
      branch: typeof node.headRefName === "string" ? node.headRefName : null,
      base: typeof node.baseRefName === "string" ? node.baseRefName : null,
      fork: node.isCrossRepository === true,
      additions: typeof node.additions === "number" ? node.additions : null,
      deletions: typeof node.deletions === "number" ? node.deletions : null,
      ci: ciOf(rollup.state),
      review: reviewOf(node.reviewDecision),
      labels: labelNames(labels),
    };
  };
  const issue = (node: Record<string, unknown>): ForgeItem => ({
    ...emptyItem("issue", id, String((node.repository as Record<string, unknown> | undefined)?.nameWithOwner ?? ""), Number(node.number ?? 0)),
    title: String(node.title ?? ""),
    url: String(node.url ?? ""),
    author: ((node.author as Record<string, unknown> | undefined)?.login as string | undefined) ?? null,
    updatedAt: parseDate(node.updatedAt),
    labels: labelNames((((node.labels as Record<string, unknown> | undefined)?.nodes ?? []) as unknown[])),
  });
  const items = [
    ...(((root.review as Record<string, unknown> | undefined)?.nodes ?? []) as Record<string, unknown>[]).map(pr("review")),
    ...(((root.mine as Record<string, unknown> | undefined)?.nodes ?? []) as Record<string, unknown>[]).map(pr("pr")),
    ...(((root.issues as Record<string, unknown> | undefined)?.nodes ?? []) as Record<string, unknown>[]).map(issue),
  ].filter((item) => item.repo && item.number > 0);
  return { user: typeof viewer.login === "string" ? viewer.login : null, repos, items };
}

async function fetchGithub(acc: ForgeAccountConfig): Promise<Fetched> {
  const account: ForgeAccount = { id: acc.id, kind: "github", host: acc.host, user: null, error: null };
  const args = ["api", "graphql", "-f", `query=${GITHUB_QUERY}`];
  if (acc.host !== "github.com") args.push("--hostname", acc.host);
  try {
    const parsed = parseGithub(acc.id, JSON.parse(run("gh", args)) as Record<string, unknown>);
    account.user = parsed.user;
    return { account, repos: parsed.repos, items: parsed.items };
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    account.error = message.includes("ENOENT")
      ? "gh is not installed"
      : /auth|login|401/i.test(message)
        ? `gh is not logged in to ${acc.host}: run gh auth login`
        : message;
    return { account, repos: [], items: [] };
  }
}

function forgejoItem(kind: ForgeItem["kind"], forge: string, node: Record<string, unknown>): ForgeItem {
  const repo = (node.repository as Record<string, unknown> | undefined)?.full_name;
  const pull = (node.pull_request ?? {}) as Record<string, unknown>;
  return {
    ...emptyItem(kind, forge, String(repo ?? ""), Number(node.number ?? 0)),
    title: String(node.title ?? ""),
    url: String(node.html_url ?? ""),
    author: ((node.user as Record<string, unknown> | undefined)?.login as string | undefined) ?? null,
    updatedAt: parseDate(node.updated_at),
    draft: pull.draft === true,
    labels: labelNames(node.labels),
  };
}

async function fetchForgejo(acc: ForgeAccountConfig): Promise<Fetched> {
  const account: ForgeAccount = { id: acc.id, kind: "forgejo", host: acc.host, user: null, error: null };
  const token = forgeToken(acc);
  if (!token) {
    account.error = `no token: set token_file or token_env under [forge.${acc.id}]`;
    return { account, repos: [], items: [] };
  }
  const api = new ForgejoApi(acc.url, token);
  try {
    const user = await api.get<Record<string, unknown>>("/user");
    account.user = typeof user.login === "string" ? user.login : null;
    const [repoList, review, mine, issues] = await Promise.all([
      api.get<Record<string, unknown>[]>("/user/repos?limit=50"),
      api.get<Record<string, unknown>[]>("/repos/issues/search?type=pulls&state=open&review_requested=true&limit=50"),
      api.get<Record<string, unknown>[]>("/repos/issues/search?type=pulls&state=open&created=true&limit=50"),
      api.get<Record<string, unknown>[]>("/repos/issues/search?type=issues&state=open&assigned=true&limit=50"),
    ]);
    const live = (Array.isArray(repoList) ? repoList : [])
      .filter((repo) => repo.archived !== true)
      .sort((a, b) => parseDate(b.updated_at) - parseDate(a.updated_at))
      .slice(0, 40);
    const repos: RawRepo[] = [];
    const branches: (string | null)[] = [];
    for (const repo of live) {
      const name = String(repo.full_name ?? "");
      if (!name) continue;
      const ssh = typeof repo.ssh_url === "string" && repo.ssh_url ? repo.ssh_url : null;
      const clone = typeof repo.clone_url === "string" && repo.clone_url ? repo.clone_url : null;
      repos.push({
        forge: acc.id,
        name,
        url: String(repo.html_url ?? ""),
        cloneUrl: ssh ?? clone ?? "",
        ci: null,
        pushedAt: parseDate(repo.updated_at),
      });
      branches.push(typeof repo.default_branch === "string" ? repo.default_branch : null);
    }
    const cis = await mapLimit(
      repos.map((repo, index) => ({ repo, branch: branches[index] ?? null })),
      6,
      async ({ repo, branch }) => {
      if (!branch) return null;
      try {
        const status = await api.get<Record<string, unknown>>(
          `/repos/${repo.name}/commits/${encodeURIComponent(branch)}/status`,
        );
        return statusCi(status);
      } catch {
        return null;
      }
      },
    );
    repos.forEach((repo, index) => {
      repo.ci = cis[index] ?? null;
    });
    const prs = [
      ...(Array.isArray(review) ? review : []).map((node) => forgejoItem("review", acc.id, node)),
      ...(Array.isArray(mine) ? mine : []).map((node) => forgejoItem("pr", acc.id, node)),
    ].filter((item) => item.repo && item.number);
    const details = await mapLimit(prs.slice(0, 40), 6, async (item) => {
      try {
        const pr = await api.get<Record<string, unknown>>(`/repos/${item.repo}/pulls/${item.number}`);
        const sha = ((pr.head as Record<string, unknown> | undefined)?.sha as string | undefined) ?? null;
        let ci = item.ci;
        if (sha) {
          try {
            ci = statusCi(await api.get<Record<string, unknown>>(`/repos/${item.repo}/commits/${sha}/status`));
          } catch {
            ci = item.ci;
          }
        }
        return { pr, ci };
      } catch {
        return null;
      }
    });
    prs.forEach((item, index) => {
      const detail = details[index];
      if (!detail) return;
      const head = (detail.pr.head ?? {}) as Record<string, unknown>;
      const base = (detail.pr.base ?? {}) as Record<string, unknown>;
      const headRepo = (head.repo ?? {}) as Record<string, unknown>;
      item.branch = typeof head.ref === "string" ? head.ref : null;
      item.base = typeof base.ref === "string" ? base.ref : null;
      item.fork = String(headRepo.full_name ?? "") !== item.repo;
      item.draft = detail.pr.draft === true || item.draft;
      item.additions = typeof detail.pr.additions === "number" ? detail.pr.additions : null;
      item.deletions = typeof detail.pr.deletions === "number" ? detail.pr.deletions : null;
      item.ci = detail.ci;
    });
    const items = [
      ...prs,
      ...(Array.isArray(issues) ? issues : [])
        .map((node) => forgejoItem("issue", acc.id, node))
        .filter((item) => item.repo && item.number),
    ];
    return { account, repos, items };
  } catch (error) {
    account.error = error instanceof Error ? error.message : String(error);
    return { account, repos: [], items: [] };
  }
}

function attention(repo: string, forge: string, items: ForgeItem[], ci: CiState): number {
  let n = ci === "failure" ? 2 : 0;
  for (const item of items) {
    if (item.repo !== repo || item.forge !== forge) continue;
    if (item.kind === "review") n += 3;
    else if (item.kind === "pr") {
      if (item.ci === "failure") n += 3;
      else if (item.review === "changes") n += 2;
      else if (item.review === "approved") n += 1;
    } else n += 1;
  }
  return n;
}

function mergeRepos(raw: RawRepo[], items: ForgeItem[], local: Map<string, string>, hostOf: (id: string) => string): ForgeRepo[] {
  const out: ForgeRepo[] = [];
  const seen = new Map<string, number>();
  const key = (forge: string, name: string) => `${forge}:${name.toLowerCase()}`;
  for (const repo of raw) {
    const next: ForgeRepo = {
      forge: repo.forge,
      name: repo.name,
      url: repo.url,
      cloneUrl: repo.cloneUrl,
      ci: repo.ci,
      pushedAt: repo.pushedAt,
      projectId: null,
      attention: 0,
    };
    const k = key(repo.forge, repo.name);
    const index = seen.get(k);
    if (index !== undefined) out[index] = next;
    else {
      seen.set(k, out.length);
      out.push(next);
    }
  }
  for (const item of items) {
    const k = key(item.forge, item.repo);
    if (seen.has(k)) continue;
    const url = item.url.replace(/\/(pull|pulls|issues)\/\d+$/, "");
    seen.set(k, out.length);
    out.push({
      forge: item.forge,
      name: item.repo,
      url,
      cloneUrl: `${url}.git`,
      ci: null,
      pushedAt: item.updatedAt,
      projectId: null,
      attention: 0,
    });
  }
  for (const repo of out) {
    repo.projectId = local.get(matchKey(hostOf(repo.forge), repo.name)) ?? null;
    repo.attention = attention(repo.name, repo.forge, items, repo.ci);
  }
  out.sort((a, b) => b.attention - a.attention || b.pushedAt - a.pushedAt);
  return out;
}

function reviewerOf(entry: Record<string, unknown>, team: boolean): ForgeReviewer | null {
  const login = team
    ? (typeof entry.slug === "string" && entry.slug) || (typeof entry.name === "string" && entry.name) || ""
    : typeof entry.login === "string"
      ? entry.login
      : "";
  if (!login) return null;
  const name =
    (typeof entry.name === "string" && entry.name) ||
    (typeof entry.full_name === "string" && entry.full_name) ||
    null;
  return { login, team, name };
}

function commentOf(value: Record<string, unknown>): ForgeDetail["comments"][number] {
  const user = (value.user ?? {}) as Record<string, unknown>;
  return {
    author: typeof user.login === "string" ? user.login : null,
    body: typeof value.body === "string" ? value.body : null,
    state: typeof value.state === "string" ? value.state : null,
    path: typeof value.path === "string" ? value.path : null,
    line: typeof value.line === "number" ? value.line : typeof value.new_position === "number" ? value.new_position : null,
    at: typeof value.created_at === "string" ? value.created_at : typeof value.submitted_at === "string" ? value.submitted_at : null,
  };
}

async function fastForward(cwd: string, head: string, branch: string): Promise<string | null> {
  const cur = git(cwd, ["rev-parse", "HEAD"]);
  if (cur === head) return null;
  try {
    git(cwd, ["merge-base", "--is-ancestor", cur, head]);
  } catch {
    return `${branch} has local commits that are not in the pull request, so it was left as is.`;
  }
  if (git(cwd, ["status", "--porcelain", "--untracked-files=no"])) {
    return `${branch} has uncommitted changes, so it was not updated to the pull request head.`;
  }
  git(cwd, ["merge", "--ff-only", "-q", head]);
  return null;
}

export class ForgeService {
  private readonly catalog: CatalogService;
  private readonly paths: SaturnPaths;
  private readonly emit: Emit;
  private readonly worktrees: WorktreeService;
  private readonly startSession: (input: {
    projectId: string;
    repo: string;
    branch: string | null;
    cwd: string;
    kind: Session["kind"];
    command: string[];
    title: string;
  }) => Session;
  private state: ForgeState = { ...EMPTY };
  private inflight: Promise<void> | null = null;

  constructor(
    catalog: CatalogService,
    paths: SaturnPaths,
    emit: Emit,
    worktrees: WorktreeService,
    startSession: ForgeService["startSession"],
  ) {
    this.catalog = catalog;
    this.paths = paths;
    this.emit = emit;
    this.worktrees = worktrees;
    this.startSession = startSession;
    const saved = catalog.kv("forge.state");
    if (saved) {
      try {
        this.state = { ...EMPTY, ...(JSON.parse(saved) as ForgeState), loading: false };
      } catch {
        this.state = { ...EMPTY };
      }
    }
  }

  supports(method: string): boolean {
    return (
      method === "forge.get" ||
      method === "forge.detail" ||
      method === "forge.patch" ||
      method === "forge.filePatch" ||
      method === "forge.workspace" ||
      method === "forge.open" ||
      method === "forge.approve" ||
      method === "forge.reviewerCandidates" ||
      method === "forge.setReviewers" ||
      method === "forge.clone" ||
      method === "composer.pulls" ||
      method === "forge.list" ||
      method === "forge.view" ||
      method === "forge.merge" ||
      method === "forge.close" ||
      method === "forge.reopen" ||
      method === "forge.comment" ||
      method === "forge.issue_create"
    );
  }

  snapshot(): ForgeState {
    return this.state;
  }

  /** After a clone or project add, point cached Forge repos at the matching local project. */
  relink(): void {
    const local = this.localRepos();
    const repos = this.state.repos.map((repo) => ({
      ...repo,
      projectId: local.get(matchKey(this.hostOf(repo.forge), repo.name)) ?? null,
    }));
    this.state = { ...this.state, repos };
    this.catalog.setKv("forge.state", JSON.stringify(this.state));
    this.emit("forge.changed", this.state);
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    if (method === "forge.get") return this.get(params.refresh === true);
    if (method === "forge.detail") return this.detail(params, false);
    if (method === "forge.patch") return this.detail(params, true);
    if (method === "forge.filePatch") {
      const {forge,repo,number,head,base,path}=params;
      if (typeof forge!=="string" || typeof repo!=="string" || typeof number!=="number" || typeof path!=="string" || !path) throw new Error("Missing file");
      this.reviewItem(forge,repo,number);
      const {local}=this.localRepo(forge,repo);
      const prefix="refs/saturn/reviews/"+number;
      if (git(local.path,["rev-parse","--verify",prefix+"/head"])!==head || git(local.path,["rev-parse","--verify",prefix+"/base"])!==base) throw new Error("Revision changed. Reopen this review.");
      return run("git",["-C",local.path,"--literal-pathspecs","diff","--no-renames","--no-ext-diff","--no-textconv","--no-color",base+"..."+head,"--",path]);
    }
    if (method === "forge.workspace") return this.workspace(params);
    if (method === "forge.open") return this.open(params);
    if (method === "forge.approve") return this.approve(params);
    if (method === "forge.reviewerCandidates") return this.reviewerCandidates(params);
    if (method === "forge.setReviewers") return this.setReviewers(params);
    if (method === "forge.clone") return this.clone(params);
    if (method === "composer.pulls") {
      const cwd = params.sessionId
        ? this.catalog.session(String(params.sessionId)).cwd
        : this.catalog.project(String(params.projectId ?? "")).repos[0]?.path;
      if (!cwd) throw new Error("Choose a project or a session");
      return composerPulls(cwd, this.accounts(), String(params.cursor ?? ""));
    }
    if (method === "forge.list") return this.list(params);
    if (method === "forge.view") return this.view(params);
    if (method === "forge.merge") return this.merge(params);
    if (method === "forge.close") return this.setOpen(params, false);
    if (method === "forge.reopen") return this.setOpen(params, true);
    if (method === "forge.comment") return this.comment(params);
    if (method === "forge.issue_create") return this.issueCreate(params);
    throw new Error(`Unknown forge method: ${method}`);
  }

  get(refresh: boolean): ForgeState {
    const stale = this.state.fetchedAt == null || Date.now() - this.state.fetchedAt > 180_000;
    if ((refresh || stale) && !this.state.loading) {
      this.markLoading();
      void this.fetchForge();
    }
    return this.state;
  }

  async refresh(): Promise<ForgeState> {
    if (!this.state.loading) this.markLoading();
    await this.fetchForge();
    return this.state;
  }

  private markLoading(): void {
    this.state = { ...this.state, loading: true };
    this.emit("forge.changed", this.state);
  }

  private accounts(): ForgeAccountConfig[] {
    return forgeAccounts(readConfig(this.paths));
  }

  private hostOf(forge: string): string {
    return this.accounts().find((account) => account.id === forge)?.host ?? "github.com";
  }

  private localRepos(): Map<string, string> {
    const map = new Map<string, string>();
    for (const project of this.catalog.allProjects()) {
      for (const repo of project.repos) {
        if (!existsSync(repo.path)) continue;
        for (const url of [
          tryGit(repo.path, ["remote", "get-url", "origin"]),
          tryGit(repo.path, ["config", "--get", "remote.origin.url"]),
        ]) {
          const key = repoKey(url);
          if (key && !map.has(key)) map.set(key, project.id);
        }
      }
    }
    return map;
  }

  localRepo(forge: string, repo: string): { project: Project; local: Repo } {
    const key = matchKey(this.hostOf(forge), repo);
    for (const project of this.catalog.allProjects()) {
      for (const local of project.repos) {
        if (!existsSync(local.path)) continue;
        const urls = [
          tryGit(local.path, ["remote", "get-url", "origin"]),
          tryGit(local.path, ["config", "--get", "remote.origin.url"]),
        ];
        if (urls.some((url) => repoKey(url) === key)) return { project, local };
      }
    }
    throw new Error(`${repo} is not a project yet. Clone it from Forge first, or add your checkout as a project.`);
  }

  private fetchForge(): Promise<void> {
    if (this.inflight) return this.inflight;
    this.inflight = this.doFetch().finally(() => {
      this.inflight = null;
    });
    return this.inflight;
  }

  private async doFetch(): Promise<void> {
    try {
      const accounts = this.accounts();
      const results = await Promise.all(
        accounts.map((account) => (account.kind === "github" ? fetchGithub(account) : fetchForgejo(account))),
      );
      const items = results.flatMap((result) => result.items);
      const raw = results.flatMap((result) => result.repos);
      const repos = mergeRepos(raw, items, this.localRepos(), (id) => this.hostOf(id));
      this.state = {
        accounts: results.map((result) => result.account),
        repos,
        items,
        fetchedAt: Date.now(),
        loading: false,
      };
      this.catalog.setKv("forge.state", JSON.stringify(this.state));
      this.emit("forge.changed", this.state);
    } catch (error) {
      this.state = {
        ...this.state,
        loading: false,
        accounts: this.state.accounts.length
          ? this.state.accounts
          : [{ id: "forge", kind: "forgejo", host: "", user: null, error: error instanceof Error ? error.message : String(error) }],
      };
      this.emit("forge.changed", this.state);
    }
  }

  private reviewItem(forge: string, repo: string, number: number): ForgeItem {
    const item = this.state.items.find((entry) => entry.forge === forge && entry.repo === repo && entry.number === number);
    if (!item) throw new Error("This item is no longer in Code review. Refresh and try again.");
    return item;
  }

  private account(forge: string): ForgeAccountConfig {
    const account = this.accounts().find((entry) => entry.id === forge);
    if (!account) throw new Error(`unknown forge ${forge}`);
    return account;
  }

  private async apiGet(account: ForgeAccountConfig, repo: string, path: string, diff: boolean): Promise<string> {
    const url = `/repos/${repo}/${path}`;
    if (account.kind === "github") {
      const args = ["api", "--hostname", account.host, url];
      if (diff) args.push("-H", "Accept: application/vnd.github.diff");
      return run("gh", args);
    }
    const api = new ForgejoApi(account.url, forgeToken(account));
    if (diff) return api.diff(url);
    return JSON.stringify(await api.get(url));
  }

  private async pages(account: ForgeAccountConfig, repo: string, path: string): Promise<Record<string, unknown>[]> {
    const rows: Record<string, unknown>[] = [];
    const size = account.kind === "github" ? "per_page=50" : "limit=50";
    for (let page = 1; page <= 100; page++) {
      const raw = await this.apiGet(account, repo, `${path}?${size}&page=${page}`, false);
      const items = JSON.parse(raw) as Record<string, unknown>[];
      if (!Array.isArray(items)) throw new Error("expected a list");
      rows.push(...items);
      if (items.length < 50) return rows;
    }
    throw new Error("Too many pages to display. Open the full conversation on the host.");
  }

  private async detail(params: Record<string, unknown>, patch: boolean): Promise<unknown> {
    const forge = String(params.forge ?? "");
    const repo = String(params.repo ?? "");
    const number = Number(params.number ?? 0);
    const item = this.reviewItem(forge, repo, number);
    const account = this.account(forge);
    const github = account.kind === "github";
    const issue = item.kind === "issue";
    const path = issue ? `issues/${number}` : `pulls/${number}`;
    if (patch) {
      if (issue) throw new Error("Issues have no diff");
      if (github && params.page !== undefined) {
        const page = Number(params.page);
        if (!Number.isInteger(page) || page < 1 || page > 60) throw new Error("Invalid file page");
        const rows = JSON.parse(await this.apiGet(account,repo,path+"/files?per_page=50&page="+page,false));
        return githubFilePatch(rows);
      }
      return this.apiGet(account, repo, github ? path : `${path}.diff`, true);
    }
    const optional = async (enabled: boolean, endpoint: string) => (enabled ? this.pages(account, repo, endpoint) : []);
    const [infoRaw, commentsRaw, reviewsRaw, commitsRaw, notesRaw] = await Promise.all([
      this.apiGet(account, repo, path, false).then(
        (raw) => ({ ok: true as const, raw }),
        (error: unknown) => ({ ok: false as const, error }),
      ),
      this.pages(account, repo, `issues/${number}/comments`).then(
        (list) => ({ ok: true as const, list }),
        (error: unknown) => ({ ok: false as const, error }),
      ),
      optional(!issue, `${path}/reviews`).then(
        (list) => ({ ok: true as const, list }),
        (error: unknown) => ({ ok: false as const, error }),
      ),
      optional(!issue, `${path}/commits`).then(
        (list) => ({ ok: true as const, list }),
        (error: unknown) => ({ ok: false as const, error }),
      ),
      optional(!issue && github, `${path}/comments`).then(
        (list) => ({ ok: true as const, list }),
        (error: unknown) => ({ ok: false as const, error }),
      ),
    ]);
    const warnings: string[] = [];
    const collect = (name: string, result: { ok: true; list: Record<string, unknown>[] } | { ok: false; error: unknown }) => {
      if (result.ok) return result.list;
      warnings.push(`${name}: ${result.error instanceof Error ? result.error.message : String(result.error)}`);
      return [];
    };
    let comments = collect("Comments", commentsRaw);
    const reviews = collect("Reviews", reviewsRaw);
    const commits = collect("Commits", commitsRaw);
    comments = comments.concat(collect("Line comments", notesRaw));
    if (!github) {
      for (const review of reviews) {
        if (review.comments_count === 0) continue;
        if (typeof review.id === "number") {
          try {
            comments = comments.concat(await this.pages(account, repo, `${path}/reviews/${review.id}/comments`));
          } catch (error) {
            warnings.push(`Line comments: ${error instanceof Error ? error.message : String(error)}`);
          }
        }
      }
    }
    comments = comments.concat(reviews);
    const mapped = comments.map(commentOf).sort((a, b) => String(a.at ?? "").localeCompare(String(b.at ?? "")));
    const commitList = commits.map((commit) => {
      const inner = (commit.commit ?? {}) as Record<string, unknown>;
      const author = (commit.author ?? {}) as Record<string, unknown>;
      const commitAuthor = (inner.author ?? {}) as Record<string, unknown>;
      return {
        sha: String(commit.sha ?? ""),
        message: String(inner.message ?? ""),
        author: (typeof author.login === "string" && author.login) || (typeof commitAuthor.name === "string" ? commitAuthor.name : null),
        at: typeof commitAuthor.date === "string" ? commitAuthor.date : null,
      };
    });
    let info: Record<string, unknown> = {};
    if (infoRaw.ok) info = JSON.parse(infoRaw.raw) as Record<string, unknown>;
    else warnings.push(`Description: ${infoRaw.error instanceof Error ? infoRaw.error.message : String(infoRaw.error)}`);
    const reviewers: ForgeReviewer[] = [];
    for (const key of ["requested_reviewers", "requested_teams", "requested_reviewers_teams"]) {
      const list = info[key];
      if (!Array.isArray(list)) continue;
      for (const entry of list) {
        const person = reviewerOf((entry ?? {}) as Record<string, unknown>, key !== "requested_reviewers");
        if (person) reviewers.push(person);
      }
    }
    const head = ((info.head ?? {}) as Record<string, unknown>).sha;
    return {
      reviewers,
      body: typeof info.body === "string" ? info.body : null,
      head: typeof head === "string" ? head : null,
      comments: mapped,
      commits: commitList,
      warnings,
    } satisfies ForgeDetail;
  }

  private async reviewerCandidates(params: Record<string, unknown>): Promise<{ candidates: ForgeReviewer[]; warnings: string[] }> {
    const forge = String(params.forge ?? "");
    const repo = String(params.repo ?? "");
    const number = Number(params.number ?? 0);
    const item = this.reviewItem(forge, repo, number);
    if (item.kind === "issue") throw new Error("Choose a pull request");
    const account = this.account(forge);
    const [people, teams] = await Promise.all([
      this.pages(account, repo, "collaborators").then(
        (list) => ({ ok: true as const, list }),
        (error: unknown) => ({ ok: false as const, error }),
      ),
      this.pages(account, repo, "teams").then(
        (list) => ({ ok: true as const, list }),
        (error: unknown) => ({ ok: false as const, error }),
      ),
    ]);
    const warnings: string[] = [];
    const candidates: ForgeReviewer[] = [];
    for (const [result, team] of [
      [people, false],
      [teams, true],
    ] as const) {
      if (!result.ok) {
        warnings.push(`${team ? "Teams" : "People"}: ${result.error instanceof Error ? result.error.message : String(result.error)}`);
        continue;
      }
      for (const entry of result.list) {
        const person = reviewerOf(entry, team);
        if (!person) continue;
        if (!team && item.author === person.login) continue;
        candidates.push(person);
      }
    }
    return { candidates, warnings };
  }

  private async setReviewers(params: Record<string, unknown>): Promise<null> {
    const forge = String(params.forge ?? "");
    const repo = String(params.repo ?? "");
    const number = Number(params.number ?? 0);
    const item = this.reviewItem(forge, repo, number);
    if (item.kind === "issue") throw new Error("Choose a pull request");
    const account = this.account(forge);
    const reviewers = Array.isArray(params.reviewers) ? (params.reviewers as { login?: unknown; team?: unknown }[]) : [];
    if (reviewers.length < 1 || reviewers.length > 15) throw new Error("Select 1–15 reviewers per batch");
    const requested = params.requested === true;
    const users: string[] = [];
    const teams: string[] = [];
    for (const person of reviewers) {
      const login = String(person.login ?? "");
      if (!login.trim() || login.length > 255 || /[/\\\0\n\r]/.test(login)) throw new Error("Invalid reviewer");
      if (requested && person.team !== true && item.author && item.author.toLowerCase() === login.toLowerCase()) {
        throw new Error("The author cannot review their own pull request");
      }
      if (person.team === true) teams.push(login);
      else users.push(login);
    }
    const path = `/repos/${repo}/pulls/${number}/requested_reviewers`;
    if (account.kind === "github") {
      const args = ["api", "--hostname", account.host, "--method", requested ? "POST" : "DELETE", path];
      if (!requested && users.length === 0) args.push("--raw-field", "reviewers[]");
      for (const user of users) args.push("--raw-field", `reviewers[]=${user}`);
      for (const team of teams) args.push("--raw-field", `team_reviewers[]=${team}`);
      run("gh", args);
    } else {
      await new ForgejoApi(account.url, forgeToken(account)).call(path, requested ? "POST" : "DELETE", {
        reviewers: users,
        team_reviewers: teams,
      });
    }
    return null;
  }

  private async prHead(
    forge: string,
    repo: string,
    number: number,
  ): Promise<{ branch: string; base: string | null; fork: boolean; title: string }> {
    const cached = this.state.items.find(
      (entry) => entry.forge === forge && entry.repo === repo && entry.number === number && entry.kind !== "issue" && entry.branch,
    );
    if (cached?.branch) return { branch: cached.branch, base: cached.base, fork: cached.fork, title: cached.title };
    const detail = await viewItem(this.account(forge), repo, number, true);
    if (!detail.branch) throw new Error(`#${number} has no head branch`);
    return { branch: detail.branch, base: detail.base, fork: detail.fork, title: detail.title };
  }

  private async workspace(params: Record<string, unknown>): Promise<{ session: Session; base?:string; head: string; diff: string; dirty: boolean }> {
    const forge = String(params.forge ?? "");
    const repo = String(params.repo ?? "");
    const number = Number(params.number ?? 0);
    this.reviewItem(forge, repo, number);
    const item = await this.prHead(forge, repo, number);
    const { project, local } = this.localRepo(forge, repo);
    if (!item.base) throw new Error("Missing base branch");
    const source = item.fork ? `refs/pull/${number}/head` : `refs/heads/${item.branch}`;
    const prefix = `refs/saturn/reviews/${number}`;
    git(local.path, [
      "fetch",
      "--no-tags",
      "--no-write-fetch-head",
      "origin",
      `+${source}:${prefix}/head`,
      `+refs/heads/${item.base}:${prefix}/base`,
    ]);
    const sha = tryGit(local.path, ["rev-parse", "--verify", `${prefix}/head^{commit}`]);
    if (!sha) throw new Error("Unable to read PR head");
    const baseSha = tryGit(local.path, ["rev-parse", "--verify", `${prefix}/base^{commit}`]);
    if (!baseSha) throw new Error("Unable to read base");
    const paths = run("git",["-C",local.path,"diff","--no-renames","--no-ext-diff","--no-textconv","--name-only","-z",baseSha+"..."+sha,"--"]).split("\0").filter(Boolean);
    const lazy=paths.length>300;
    const diff = lazy ? paths.map(path=>"diff --git "+JSON.stringify("a/"+path)+" "+JSON.stringify("b/"+path)+"\n").join("") : run("git", [
      "-C",
      local.path,
      "-c",
      "core.quotePath=false",
      "diff",
      "--no-ext-diff",
      "--no-textconv",
      "--no-color",
      "--find-renames",
      "--src-prefix=a/",
      "--dst-prefix=b/",
      `${baseSha}...${sha}`,
      "--",
    ]);
    const name = `saturn/review-${number}-${sha.slice(0, 12)}`;
    if (!tryGit(local.path, ["rev-parse", "--verify", `refs/heads/${name}`])) {
      git(local.path, ["branch", name, sha]);
    }
    const cwd = this.worktrees.forBranch(project.id, local.path, name);
    if (tryGit(cwd, ["rev-parse", "HEAD"]) !== sha) {
      throw new Error("Review checkout has local commits. Your work was left intact.");
    }
    const dirty = !!tryGit(cwd, ["status", "--porcelain", "--untracked-files=no"]);
    const existing = this.catalog.allSessions().find(
      (session) =>
        session.cwd === cwd &&
        session.projectId === project.id &&
        session.kind === "shell" &&
        !session.archived &&
        session.status !== "exited",
    );
    const session =
      existing ??
      this.startSession({
        projectId: project.id,
        repo: local.name,
        branch: name,
        cwd,
        kind: "shell",
        command: [this.catalog.shellPath()],
        title: `Review #${number} · ${item.title}`.slice(0, 60),
      });
    return { session, head: sha, diff, dirty,...(lazy ? {base:baseSha} : {}) };
  }

  private async open(params: Record<string, unknown>): Promise<ForgeOpened> {
    const forge = String(params.forge ?? "");
    const repo = String(params.repo ?? "");
    const number = Number(params.number ?? 0);
    const mode = String(params.mode ?? "shell");
    if (!this.state.items.some((entry) => entry.forge === forge && entry.repo === repo && entry.number === number)) {
      throw new Error("not in the Forge cache");
    }
    const item = await this.prHead(forge, repo, number);
    const { project, local } = this.localRepo(forge, repo);
    const fetch = (what: string) => git(local.path, ["fetch", "-q", "origin", what]);
    const branch = item.fork ? `pr/${number}` : item.branch;
    fetch(item.fork ? `refs/pull/${number}/head` : item.branch);
    const head = tryGit(local.path, ["rev-parse", "FETCH_HEAD"]);
    if (head && item.fork && !tryGit(local.path, ["rev-parse", "--verify", "--quiet", `refs/heads/${branch}`])) {
      git(local.path, ["branch", branch, head]);
    }
    if (item.base) {
      try {
        fetch(item.base);
      } catch {
        // Base fetch is best-effort.
      }
    }
    const cwd = this.worktrees.forBranch(project.id, local.path, branch);
    const note = head ? await fastForward(cwd, head, branch) : null;
    let diffFile: string | null = null;
    if (mode !== "shell") {
      const base = item.base ? `origin/${item.base}` : "HEAD~1";
      const diff = run("git", ["-C", cwd, "diff", `${base}...HEAD`]);
      const file = join(this.paths.data, "diffs", `${forge}-${slug(repo)}-${number}.diff`);
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, diff);
      diffFile = file;
    }
    const title = `#${number} ${item.title}`.slice(0, 60);
    const session = this.startSession({
      projectId: project.id,
      repo: local.name,
      branch,
      cwd,
      kind: mode === "diff" ? "editor" : "shell",
      command: [this.catalog.shellPath()],
      title: mode === "diff" ? `diff ${title}`.slice(0, 60) : title,
    });
    return { session, projectId: project.id, branch, diffFile, note };
  }

  private async approve(params: Record<string, unknown>): Promise<null> {
    const forge = String(params.forge ?? "");
    const repo = String(params.repo ?? "");
    const number = Number(params.number ?? 0);
    const account = this.accounts().find((entry) => entry.id === forge);
    if (!account) throw new Error(`unknown forge ${forge}`);
    if (account.kind === "github") {
      const name = account.host === "github.com" ? repo : `${account.host}/${repo}`;
      run("gh", ["pr", "review", String(number), "--approve", "-R", name]);
    } else {
      await new ForgejoApi(account.url, forgeToken(account)).call(`/repos/${repo}/pulls/${number}/reviews`, "POST", {
        event: "APPROVED",
        body: "",
      });
    }
    void this.refresh();
    return null;
  }

  private cloneDir(): string {
    const configured = tableValue(readConfig(this.paths), "clone_dir");
    return expandHome(configured ?? "~/dev");
  }

  private async issueCreate(params: Record<string, unknown>): Promise<unknown> {
    const title = String(params.title ?? "").trim();
    if (!title) throw new Error("issue title cannot be empty");
    const forge = String(params.forge ?? "");
    const repo = String(params.repo ?? "");
    const body = typeof params.body === "string" ? params.body : "";
    const account = this.account(forge);
    let created: unknown;
    if (account.kind === "github") {
      const out = run("gh", ["issue", "create", "-R", ghRepo(account, repo), "--title", title, "--body", body]);
      created = { url: out.trim() };
    } else {
      created = await new ForgejoApi(account.url, forgeToken(account)).call(`/repos/${repo}/issues`, "POST", { title, body });
    }
    void this.refresh();
    return created;
  }

  private clone(params: Record<string, unknown>): Project {
    const forge = String(params.forge ?? "");
    const repo = String(params.repo ?? "");
    const account = this.account(forge);
    const path = `${this.hostOf(forge)}/${repo}`;
    const name = basename(path);
    const dir = typeof params.dir === "string" ? params.dir : undefined;
    const target = dir?.trim() ? expandHome(dir.trim()) : join(this.cloneDir(), name);
    const key = matchKey(this.hostOf(forge), repo);
    if (existsSync(target)) {
      const origins = [
        tryGit(target, ["remote", "get-url", "origin"]),
        tryGit(target, ["config", "--get", "remote.origin.url"]),
      ];
      const isRepo = tryGit(target, ["rev-parse", "--is-inside-work-tree"]) === "true";
      if (!isRepo || !origins.some((url) => repoKey(url) === key || repoKey(url) === `${account.host}/${repo}`.toLowerCase())) {
        throw new Error(`${target} already exists and is not a clone of ${path}`);
      }
    } else {
      mkdirSync(dirname(target), { recursive: true });
      try {
        if (account.kind === "github") {
          cloneRun("gh", ["repo", "clone", ghRepo(account, repo), target]);
        } else {
          const cached = this.state.repos.find((item) => item.forge === forge && item.name === repo)?.cloneUrl;
          const url = cached || `${account.url}/${repo}.git`;
          cloneRun("git", ["clone", url, target]);
        }
      } catch (error) {
        rmSync(target, { recursive: true, force: true });
        throw error;
      }
    }
    const existing = this.catalog.allProjects().find((project) => project.repos.some((item) => item.path === target));
    if (existing) {
      this.relink();
      return existing;
    }
    const remote = tryGit(target, ["remote", "get-url", "origin"]) ?? undefined;
    const project: Project = {
      id: Buffer.from(crypto.getRandomValues(new Uint8Array(8))).toString("base64url"),
      name,
      repos: [{ name: basename(target), path: target, ...(remote ? { remote } : {}) }],
      wiki: null,
      createdAt: Date.now(),
      hidden: [],
    };
    this.catalog.saveProject(project);
    this.emit("project.changed", project);
    this.relink();
    void this.refresh();
    return project;
  }

  private async list(params: Record<string, unknown>): Promise<ForgeListed[]> {
    const account = this.account(String(params.forge ?? ""));
    const repo = String(params.repo ?? "");
    return listItems(account, repo, isPr(String(params.kind ?? "")), parseFilter(typeof params.state === "string" ? params.state : null));
  }

  private async view(params: Record<string, unknown>): Promise<ForgeBrowseDetail> {
    const account = this.account(String(params.forge ?? ""));
    return viewItem(account, String(params.repo ?? ""), Number(params.number ?? 0), isPr(String(params.kind ?? "")));
  }

  private async merge(params: Record<string, unknown>): Promise<null> {
    const account = this.account(String(params.forge ?? ""));
    await mergeItem(account, String(params.repo ?? ""), Number(params.number ?? 0), typeof params.method === "string" ? params.method : "squash");
    void this.refresh();
    return null;
  }

  private async setOpen(params: Record<string, unknown>, open: boolean): Promise<null> {
    const account = this.account(String(params.forge ?? ""));
    await setItemOpen(
      account,
      String(params.repo ?? ""),
      Number(params.number ?? 0),
      isPr(String(params.kind ?? "")),
      open,
      typeof params.reason === "string" ? params.reason : null,
    );
    void this.refresh();
    return null;
  }

  private async comment(params: Record<string, unknown>): Promise<null> {
    const account = this.account(String(params.forge ?? ""));
    await commentItem(
      account,
      String(params.repo ?? ""),
      Number(params.number ?? 0),
      isPr(String(params.kind ?? "")),
      String(params.body ?? ""),
    );
    return null;
  }
}

export function fillTemplate(template: string, vars: Record<string, string | null | undefined>): string[] {
  const get = (key: string) => {
    const value = vars[key];
    return value ? value : null;
  };
  const words = splitWords(template);
  const out: string[] = [];
  for (const word of words) {
    const whole = /^\{(\w+)\}$/.exec(word);
    if (whole) {
      const value = get(whole[1]!);
      if (value) out.push(value);
      else if (out.at(-1)?.startsWith("-")) out.pop();
      continue;
    }
    const assign = /^\w+=\{(\w+)\}$/.exec(word);
    if (assign && !get(assign[1]!)) continue;
    out.push(word.replace(/\{(\w+)\}/g, (_, key: string) => vars[key] ?? ""));
  }
  return out;
}

function splitWords(text: string): string[] {
  const out: string[] = [];
  let cur = "";
  let quote: string | null = null;
  let has = false;
  for (let i = 0; i < text.length; i++) {
    const c = text[i]!;
    if (quote) {
      if (c === quote) quote = null;
      else if (c === "\\" && quote === '"' && i + 1 < text.length) cur += text[++i];
      else cur += c;
      continue;
    }
    if (c === '"' || c === "'") {
      quote = c;
      has = true;
    } else if (c === "\\" && i + 1 < text.length) {
      cur += text[++i];
      has = true;
    } else if (/\s/.test(c)) {
      if (has || cur) {
        out.push(cur);
        cur = "";
      }
      has = false;
    } else cur += c;
  }
  if (quote) throw new Error(`unclosed ${quote} in: ${text}`);
  if (has || cur) out.push(cur);
  return out;
}

export function displayArgv(argv: string[]): string {
  return argv
    .map((arg) => {
      if (!arg) return "''";
      if (/^[\w@%+=:,./-]+$/.test(arg)) return arg;
      return `'${arg.replaceAll("'", "'\\''")}'`;
    })
    .join(" ");
}

type Filter = "open" | "closed" | "all";

function parseFilter(state: string | null): Filter {
  const value = state ?? "open";
  if (value === "open" || value === "closed" || value === "all") return value;
  throw new Error(`unknown state ${JSON.stringify(value)} (open, closed or all)`);
}

function isPr(kind: string): boolean {
  if (kind === "pr" || kind === "review") return true;
  if (kind === "issue") return false;
  throw new Error(`unknown kind ${JSON.stringify(kind)} (pr or issue)`);
}

function strField(value: unknown): string | null {
  return typeof value === "string" && value ? value : null;
}

function numField(value: unknown): number | null {
  return typeof value === "number" ? value : null;
}

function listField(value: unknown): Record<string, unknown>[] {
  return Array.isArray(value) ? (value as Record<string, unknown>[]) : [];
}

function namesOf(value: unknown): string[] {
  return listField(value)
    .map((item) => strField(item.name) ?? "")
    .filter(Boolean);
}

function loginsOf(value: unknown): string[] {
  return listField(value)
    .map((item) => strField(item.login) ?? "")
    .filter(Boolean);
}

const GH_PR_FIELDS =
  "number,title,url,author,updatedAt,isDraft,headRefName,baseRefName,additions,deletions,reviewDecision,isCrossRepository,labels,state,statusCheckRollup";
const GH_ISSUE_FIELDS = "number,title,url,author,updatedAt,labels,state";
const GH_PR_VIEW =
  "number,title,url,author,state,isDraft,body,createdAt,updatedAt,headRefName,baseRefName,isCrossRepository,additions,deletions,changedFiles,labels,assignees,milestone,reviewRequests,latestReviews,statusCheckRollup,comments";
const GH_ISSUE_VIEW = "number,title,url,author,state,body,createdAt,updatedAt,labels,assignees,milestone,comments";

function ghState(value: unknown): ForgeItemState {
  if (value === "MERGED") return "merged";
  if (value === "CLOSED") return "closed";
  return "open";
}

function ghCheck(value: Record<string, unknown>): ForgeCheck {
  const name = strField(value.name) ?? strField(value.context) ?? "";
  let state: CiState = null;
  if (typeof value.state === "string") state = ciOf(value.state);
  else if (typeof value.status === "string" && value.status !== "COMPLETED") state = "pending";
  else if (value.conclusion === "SUCCESS") state = "success";
  else if (
    value.conclusion === "FAILURE" ||
    value.conclusion === "TIMED_OUT" ||
    value.conclusion === "CANCELLED" ||
    value.conclusion === "STARTUP_FAILURE" ||
    value.conclusion === "ACTION_REQUIRED"
  ) {
    state = "failure";
  }
  return { name, state };
}

export function rollup(checks: ForgeCheck[]): CiState {
  const states = checks.map((check) => check.state).filter((state): state is Exclude<CiState, null> => state != null);
  if (!states.length) return null;
  if (states.includes("failure")) return "failure";
  if (states.includes("pending")) return "pending";
  return "success";
}

export function parseGhList(forge: string, repo: string, pr: boolean, value: unknown): ForgeListed[] {
  return listField(value)
    .map((item) => {
      const checks = listField(item.statusCheckRollup).map(ghCheck);
      return {
        kind: pr ? ("pr" as const) : ("issue" as const),
        forge,
        repo,
        number: Number(item.number ?? 0),
        title: String(item.title ?? ""),
        url: String(item.url ?? ""),
        author: strField((item.author as Record<string, unknown> | undefined)?.login),
        updatedAt: parseDate(item.updatedAt),
        draft: item.isDraft === true,
        branch: strField(item.headRefName),
        base: strField(item.baseRefName),
        fork: item.isCrossRepository === true,
        additions: numField(item.additions),
        deletions: numField(item.deletions),
        ci: rollup(checks),
        review: reviewOf(item.reviewDecision),
        labels: namesOf(item.labels),
        state: ghState(item.state),
      };
    })
    .filter((item) => item.number > 0);
}

export function parseGhView(forge: string, repo: string, pr: boolean, value: Record<string, unknown>): ForgeBrowseDetail {
  const reviewers: ForgeBrowseReviewer[] = [];
  for (const review of listField(value.latestReviews)) {
    const state =
      review.state === "APPROVED"
        ? "approved"
        : review.state === "CHANGES_REQUESTED"
          ? "changes"
          : review.state === "COMMENTED"
            ? "commented"
            : null;
    const login = strField((review.author as Record<string, unknown> | undefined)?.login);
    if (!state || !login) continue;
    reviewers.push({ login, state });
  }
  for (const request of listField(value.reviewRequests)) {
    const login = strField(request.login) ?? strField(request.name);
    if (login && !reviewers.some((item) => item.login === login)) reviewers.push({ login, state: "requested" });
  }
  return {
    forge,
    repo,
    number: Number(value.number ?? 0),
    kind: pr ? "pr" : "issue",
    title: String(value.title ?? ""),
    url: String(value.url ?? ""),
    author: strField((value.author as Record<string, unknown> | undefined)?.login),
    state: ghState(value.state),
    draft: value.isDraft === true,
    body: String(value.body ?? "").replaceAll("\r\n", "\n"),
    createdAt: parseDate(value.createdAt),
    updatedAt: parseDate(value.updatedAt),
    branch: strField(value.headRefName),
    base: strField(value.baseRefName),
    fork: value.isCrossRepository === true,
    additions: numField(value.additions),
    deletions: numField(value.deletions),
    changedFiles: numField(value.changedFiles),
    labels: namesOf(value.labels),
    assignees: loginsOf(value.assignees),
    milestone: strField((value.milestone as Record<string, unknown> | undefined)?.title),
    reviewers,
    checks: listField(value.statusCheckRollup).map(ghCheck),
    comments: listField(value.comments).map((comment) => ({
      author: strField((comment.author as Record<string, unknown> | undefined)?.login),
      body: String(comment.body ?? "").replaceAll("\r\n", "\n"),
      createdAt: parseDate(comment.createdAt),
    })),
  };
}

function fjState(value: Record<string, unknown>): ForgeItemState {
  const pull = (value.pull_request ?? {}) as Record<string, unknown>;
  if (value.merged === true || pull.merged === true) return "merged";
  if (value.state === "closed") return "closed";
  return "open";
}

function fjItem(forge: string, repo: string, pr: boolean, value: Record<string, unknown>): ForgeItem {
  const head = (value.head ?? {}) as Record<string, unknown>;
  const headRepo = (head.repo ?? {}) as Record<string, unknown>;
  return {
    kind: pr ? "pr" : "issue",
    forge,
    repo,
    number: Number(value.number ?? 0),
    title: String(value.title ?? ""),
    url: String(value.html_url ?? ""),
    author: strField((value.user as Record<string, unknown> | undefined)?.login),
    updatedAt: parseDate(value.updated_at),
    draft: value.draft === true,
    branch: strField(head.ref),
    base: strField(((value.base ?? {}) as Record<string, unknown>).ref),
    fork: typeof headRepo.full_name === "string" && headRepo.full_name !== repo,
    additions: numField(value.additions),
    deletions: numField(value.deletions),
    ci: null,
    review: null,
    labels: namesOf(value.labels),
  };
}

export function parseFjList(forge: string, repo: string, pr: boolean, value: unknown): ForgeListed[] {
  return listField(value)
    .map((item) => ({ item: fjItem(forge, repo, pr, item), state: fjState(item) }))
    .map((listed) => ({ ...listed.item, state: listed.state }))
    .filter((item) => item.number > 0);
}

function fjChecks(status: Record<string, unknown>): ForgeCheck[] {
  return listField(status.statuses).map((item) => ({
    name: strField(item.context) ?? "",
    state: item.status === "success" ? "success" : item.status === "failure" || item.status === "error" ? "failure" : item.status === "pending" ? "pending" : null,
  }));
}

function fjReviewers(reviews: unknown, pull: Record<string, unknown>): ForgeBrowseReviewer[] {
  const out: ForgeBrowseReviewer[] = [];
  for (const review of listField(reviews)) {
    const state =
      review.state === "APPROVED" ? "approved" : review.state === "REQUEST_CHANGES" ? "changes" : review.state === "COMMENT" ? "commented" : null;
    const login = strField((review.user as Record<string, unknown> | undefined)?.login);
    if (!state || !login) continue;
    const existing = out.find((item) => item.login === login);
    if (existing) existing.state = state;
    else out.push({ login, state });
  }
  for (const login of loginsOf(pull.requested_reviewers)) {
    if (!out.some((item) => item.login === login)) out.push({ login, state: "requested" });
  }
  return out;
}

export function parseFjView(
  forge: string,
  repo: string,
  issue: Record<string, unknown>,
  pull: Record<string, unknown> | null,
  reviews: unknown,
  status: unknown,
  comments: unknown,
): ForgeBrowseDetail {
  const source = pull ?? issue;
  const item = fjItem(forge, repo, pull != null, source);
  return {
    forge: item.forge,
    repo: item.repo,
    number: Number(issue.number ?? item.number),
    kind: item.kind,
    title: item.title,
    url: item.url,
    author: item.author,
    state: fjState(source),
    draft: item.draft,
    body: String(issue.body ?? "").replaceAll("\r\n", "\n"),
    createdAt: parseDate(issue.created_at),
    updatedAt: item.updatedAt,
    branch: item.branch,
    base: item.base,
    fork: item.fork,
    additions: item.additions,
    deletions: item.deletions,
    changedFiles: pull ? numField(pull.changed_files) : null,
    labels: item.labels,
    assignees: loginsOf(issue.assignees),
    milestone: strField((issue.milestone as Record<string, unknown> | undefined)?.title),
    reviewers: pull ? fjReviewers(reviews, pull) : [],
    checks: fjChecks((status ?? {}) as Record<string, unknown>),
    comments: listField(comments).map(
      (comment): ForgeBrowseComment => ({
        author: strField((comment.user as Record<string, unknown> | undefined)?.login),
        body: String(comment.body ?? "").replaceAll("\r\n", "\n"),
        createdAt: parseDate(comment.created_at),
      }),
    ),
  };
}

// The review inbox only covers selected PRs. Ask the checkout's own origin
// for lightweight pages, without loading checks or blocking the daemon on gh.
export async function composerPulls(cwd: string, accounts: ForgeAccountConfig[], cursor: string): Promise<Result<"composer.pulls">> {
  const remotes = [tryGit(cwd, ["remote", "get-url", "origin"]), tryGit(cwd, ["config", "--get", "remote.origin.url"])];
  for (const remote of remotes) {
    const key = repoKey(remote);
    if (!key) continue;
    const [host, owner, name, ...rest] = key.split("/");
    const account = accounts.find(a => a.host.toLowerCase().replace(/:\d+$/, "") === host);
    if (!account || rest.length || !owner || !name || ![owner,name].every(part => /^[\w.-]+$/.test(part) && !/^\.{1,2}$/.test(part))) continue;
    if (account.kind === "github") {
      const query = 'query($owner:String!,$name:String!,$after:String){repository(owner:$owner,name:$name){pullRequests(first:100,after:$after,orderBy:{field:CREATED_AT,direction:DESC}){nodes{number title state isDraft}pageInfo{hasNextPage endCursor}}}}';
      const args = ["api", "graphql", "--hostname", account.host, "-f", "query=" + query, "-f", "owner=" + owner, "-f", "name=" + name];
      if (cursor) args.push("-f", "after=" + cursor);
      const { stdout } = await promisify(execFile)("gh", args, {timeout: 20000, encoding: "utf8", env: {...process.env, GH_PROMPT_DISABLED:"1"}});
      const {nodes, pageInfo} = JSON.parse(stdout).data.repository.pullRequests;
      return {
        pulls: nodes.map((pr: {number:number; title:string; state:string; isDraft:boolean}) =>
          ({number:pr.number, title:pr.title, draft:pr.isDraft, state:ghState(pr.state)})),
        next: pageInfo.hasNextPage ? pageInfo.endCursor : null,
      };
    }
    const page = Number(cursor || 1);
    if (!Number.isSafeInteger(page) || page < 1) throw new Error("Invalid page");
    const api = new ForgejoApi(account.url, forgeToken(account));
    const rows = await api.get<Record<string,unknown>[]>(`/repos/${owner}/${name}/pulls?state=all&sort=newest&limit=50&page=${page}`);
    return {
      pulls: rows.map(pr => ({number:Number(pr.number), title:String(pr.title), state:fjState(pr), draft:pr.draft === true})),
      next: rows.length === 50 ? String(page + 1) : null,
    };
  }
  throw new Error("No configured forge for this checkout");
}

async function listItems(account: ForgeAccountConfig, repo: string, pr: boolean, filter: Filter): Promise<ForgeListed[]> {
  if (account.kind === "github") {
    const what = pr ? "pr" : "issue";
    const fields = pr ? GH_PR_FIELDS : GH_ISSUE_FIELDS;
    const out = run("gh", [what, "list", "-R", ghRepo(account, repo), "--state", filter, "--limit", "60", "--json", fields]);
    return parseGhList(account.id, repo, pr, JSON.parse(out));
  }
  const api = new ForgejoApi(account.url, forgeToken(account));
  const path = pr
    ? `/repos/${repo}/pulls?state=${filter}&limit=50&sort=recentupdate`
    : `/repos/${repo}/issues?state=${filter}&type=issues&limit=50`;
  const value = await api.get<unknown>(path);
  const items = parseFjList(account.id, repo, pr, value);
  if (pr) {
    const shas = listField(value).map((item) => strField(((item.head ?? {}) as Record<string, unknown>).sha));
    const cis = await mapLimit(shas.slice(0, items.length), 6, async (sha) => {
      if (!sha) return null;
      try {
        return rollup(fjChecks(await api.get<Record<string, unknown>>(`/repos/${repo}/commits/${sha}/status`)));
      } catch {
        return null;
      }
    });
    items.forEach((item, index) => {
      item.ci = cis[index] ?? null;
    });
  }
  return items;
}

async function viewItem(account: ForgeAccountConfig, repo: string, number: number, pr: boolean): Promise<ForgeBrowseDetail> {
  if (account.kind === "github") {
    const what = pr ? "pr" : "issue";
    const fields = pr ? GH_PR_VIEW : GH_ISSUE_VIEW;
    const out = run("gh", [what, "view", String(number), "-R", ghRepo(account, repo), "--json", fields]);
    const detail = parseGhView(account.id, repo, pr, JSON.parse(out) as Record<string, unknown>);
    detail.number = number;
    return detail;
  }
  const api = new ForgejoApi(account.url, forgeToken(account));
  const base = `/repos/${repo}`;
  const [issue, comments] = await Promise.all([
    api.get<Record<string, unknown>>(`${base}/issues/${number}`),
    api.get<unknown>(`${base}/issues/${number}/comments`),
  ]);
  if (!pr) return parseFjView(account.id, repo, issue, null, null, null, comments);
  const [pull, reviews] = await Promise.all([
    api.get<Record<string, unknown>>(`${base}/pulls/${number}`),
    api.get<unknown>(`${base}/pulls/${number}/reviews`),
  ]);
  const sha = strField(((pull.head ?? {}) as Record<string, unknown>).sha);
  let status: unknown = null;
  if (sha) {
    try {
      status = await api.get(`${base}/commits/${sha}/status`);
    } catch {
      status = null;
    }
  }
  return parseFjView(account.id, repo, issue, pull, reviews, status, comments);
}

async function mergeItem(account: ForgeAccountConfig, repo: string, number: number, method: string): Promise<void> {
  if (method !== "merge" && method !== "squash" && method !== "rebase") {
    throw new Error(`unknown merge method ${JSON.stringify(method)} (merge, squash or rebase)`);
  }
  if (account.kind === "github") {
    run("gh", ["pr", "merge", String(number), "-R", ghRepo(account, repo), `--${method}`]);
    return;
  }
  await new ForgejoApi(account.url, forgeToken(account)).call(`/repos/${repo}/pulls/${number}/merge`, "POST", { Do: method });
}

async function setItemOpen(
  account: ForgeAccountConfig,
  repo: string,
  number: number,
  pr: boolean,
  open: boolean,
  reason: string | null,
): Promise<void> {
  if (account.kind === "github") {
    const args = [pr ? "pr" : "issue", open ? "reopen" : "close", String(number), "-R", ghRepo(account, repo)];
    if (!pr && !open && reason) args.push("--reason", reason);
    run("gh", args);
    return;
  }
  await new ForgejoApi(account.url, forgeToken(account)).call(`/repos/${repo}/issues/${number}`, "PATCH", {
    state: open ? "open" : "closed",
  });
}

async function commentItem(account: ForgeAccountConfig, repo: string, number: number, pr: boolean, body: string): Promise<void> {
  if (!body.trim()) throw new Error("the comment is empty");
  if (account.kind === "github") {
    run("gh", [pr ? "pr" : "issue", "comment", String(number), "-R", ghRepo(account, repo), "--body", body]);
    return;
  }
  await new ForgejoApi(account.url, forgeToken(account)).call(`/repos/${repo}/issues/${number}/comments`, "POST", { body });
}

export function githubFilePatch(rows: {filename:string;previous_filename?:string;status:string;patch?:string}[]) {
  return rows.map(row => {
    const before = row.previous_filename ?? row.filename;
    const header = "diff --git "+JSON.stringify("a/"+before)+" "+JSON.stringify("b/"+row.filename);
    const kind = row.status === "added" ? "new file mode 100644\n" : row.status === "removed" ? "deleted file mode 100644\n" :
      row.status === "renamed" ? "rename from "+JSON.stringify(before)+"\nrename to "+JSON.stringify(row.filename)+"\n" : "";
    return header+"\n"+kind+(row.patch || "Binary files or patch unavailable")+"\n";
  }).join("");
}

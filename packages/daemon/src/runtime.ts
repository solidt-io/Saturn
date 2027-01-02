import { Database } from "bun:sqlite";
import { execFileSync, spawn } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import type {
  GitHubContributions,
  PairLink,
  RepoConfig,
  ServiceAction,
  Session,
  TestFailure,
  TestRun,
  UpdateStatus,
  Worktrees,
} from "@saturn/protocol";
import type { CatalogService } from "./catalog.ts";
import { latestAndroid, readAndroid } from "./android.ts";
import { loadRepoConfig as loadDetectedRepoConfig } from "./repo_config.ts";
import { saturnPaths, type SaturnPaths } from "./home.ts";
import { UpdateService } from "./updates.ts";
import { listVoiceModels, removeVoiceModel, resolveWhisperModelPath, selectVoiceModel, startVoiceModelDownload } from "./voice.ts";
import {
  actionArgs,
  compose,
  composeArgs,
  composeTarget,
  loadServices,
  prepareSlot,
  servicesGet,
  servicesLogs,
  shellCommand,
} from "./services.ts";

type Emit = (event: string, data: unknown) => void;

type StartSession = (input: {
  projectId: string;
  repo: string;
  branch: string | null;
  cwd: string;
  kind: Session["kind"];
  command: string[];
  title: string;
}) => Session;

const SERVICE_ACTIONS = new Set<ServiceAction>(["up", "down", "stop", "start", "restart", "build"]);

type UploadBatch = {
  id: string;
  files: { name: string; size: number; path: string }[];
};

function newId(): string {
  return Buffer.from(crypto.getRandomValues(new Uint8Array(8))).toString(
    "base64url",
  );
}

function parseTomlList(block: string, key: string): { name: string; run: string; dir?: string }[] {
  const items: { name: string; run: string; dir?: string }[] = [];
  const re = new RegExp(`\\[${key}\\.([^\\]]+)\\]([\\s\\S]*?)(?=\\n\\[|$)`, "g");
  let match: RegExpExecArray | null;
  while ((match = re.exec(block))) {
    const body = match[2] ?? "";
    items.push({
      name: match[1]!,
      run: /^\s*run\s*=\s*"([^"]*)"/m.exec(body)?.[1] ?? "",
      dir: /^\s*dir\s*=\s*"([^"]*)"/m.exec(body)?.[1],
    });
  }
  return items;
}

export function loadRepoConfig(path: string): RepoConfig {
  return loadDetectedRepoConfig(path);
}

/** Uploads, tests, repo config, pairing and worktree listing. */
export class RuntimeService {
  private readonly db: Database;
  private readonly catalog: CatalogService;
  private readonly paths: SaturnPaths;
  private readonly emit: Emit;
  private readonly token: string;
  private port = 0;
  private upload: UploadBatch | null = null;
  private readonly runs = new Map<string, TestRun>();
  private readonly svcBusy = new Map<string, string>();
  private readonly svcError = new Map<string, string>();
  private startSession: StartSession | null = null;
  private closed = false;
  private readonly updates: UpdateService;

  constructor(
    db: Database,
    catalog: CatalogService,
    emit: Emit,
    token: string,
    paths = saturnPaths(),
  ) {
    this.db = db;
    this.catalog = catalog;
    this.emit = emit;
    this.token = token;
    this.paths = paths;
    this.updates = new UpdateService(paths, emit);
    this.updates.startChecks();
    this.db.run(`create table if not exists test_runs (
      id text primary key,
      session_id text not null,
      name text not null,
      command text not null,
      cwd text not null,
      status text not null,
      started_at integer not null,
      ended_at integer,
      passed integer not null default 0,
      failed integer not null default 0,
      skipped integer not null default 0,
      failures text not null default '[]',
      output text not null default ''
    )`);
  }

  setPort(port: number): void {
    this.port = port;
  }

  androidLatest() {
    return latestAndroid(join(this.paths.state, "android"));
  }

  androidRead(params: Record<string, unknown>) {
    return readAndroid(join(this.paths.state, "android"), params.sha256, params.offset);
  }

  attach(startSession: StartSession): void {
    this.startSession = startSession;
  }

  close(): void {
    this.closed = true;
    this.updates.close();
  }

  supports(method: string): boolean {
    return (
      method === "upload.begin" ||
      method === "upload.chunk" ||
      method === "upload.cancel" ||
      method === "tests.list" ||
      method === "tests.run" ||
      method === "commands.run" ||
      method === "config.repo" ||
      method === "config.suggest" ||
      method === "config.write" ||
      method === "pair.link" ||
      method === "composer.paths" ||
      method === "update.status" ||
      method === "update.run" ||
      method === "update.rollback" ||
      method === "update.agent" ||
      method === "usage.spend" ||
      method === "usage.history" ||
      method === "android.latest" ||
      method === "android.read" ||
      method === "services.get" ||
      method === "services.action" ||
      method === "services.logs" ||
      method === "services.shell" ||
      method === "plugins.reload" ||
      method === "voice.transcribe" ||
      method === "voice.models.list" ||
      method === "voice.models.download" ||
      method === "voice.models.select" ||
      method === "voice.models.remove" ||
      method === "github.contributions"
    );
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    switch (method) {
      case "upload.begin":
        return this.beginUpload(params);
      case "upload.chunk":
        this.chunkUpload(params);
        return null;
      case "upload.cancel":
        this.upload = null;
        return null;
      case "tests.list":
        return this.listTests(String(params.sessionId ?? ""));
      case "tests.run":
        return this.runTests(String(params.sessionId ?? ""), String(params.name ?? ""));
      case "config.repo":
        return this.repoConfig(params);
      case "config.suggest":
        return this.suggestConfig(params);
      case "config.write":
        return this.writeConfig(params);
      case "pair.link":
        return this.pair();
      case "composer.paths":
        return this.composerPaths(params);
      case "update.status":
        return this.updates.handleStatus(params);
      case "update.run":
        this.updates.startUpdate(
          typeof params.channel === "string" ? params.channel : undefined,
          false,
        );
        return this.updates.status();
      case "update.rollback":
        this.updates.startUpdate(undefined, true);
        return this.updates.status();
      case "update.agent": {
        const name = String(params.name ?? "");
        void this.updates.updateAgent(name).catch((error) => {
          console.error(`saturnd: updating ${name}: ${error instanceof Error ? error.message : String(error)}`);
        });
        return this.updates.status();
      }
      case "usage.spend":
      case "usage.history":
        return [];
      case "android.latest":
        return latestAndroid(join(this.paths.state, "android"));
      case "android.read":
        return readAndroid(
          join(this.paths.state, "android"),
          params.sha256,
          params.offset,
        );
      case "services.get":
        return this.servicesState(String(params.sessionId ?? ""));
      case "services.action":
        return this.servicesAction(params);
      case "services.logs":
        return this.servicesLogs(params);
      case "services.shell":
        return this.servicesShell(params);
      case "voice.transcribe":
        return this.transcribe(params);
      case "voice.models.list":
        return listVoiceModels(this.paths);
      case "voice.models.download":
        return startVoiceModelDownload(this.paths, String(params.id ?? ""));
      case "voice.models.select":
        return selectVoiceModel(this.paths, typeof params.id === "string" && params.id ? params.id : null);
      case "voice.models.remove":
        return removeVoiceModel(this.paths, String(params.id ?? ""));
      case "github.contributions":
        return this.githubContributions(params);
      case "plugins.reload": {
        const { pluginState } = await import("./plugins.ts");
        const state = pluginState(this.paths);
        this.emit("plugins.changed", state);
        return state;
      }
      default:
        throw new Error(`Unknown runtime method: ${method}`);
    }
  }

  finishUpload(token: string): string[] {
    if (!this.upload || this.upload.id !== token) throw new Error("upload expired");
    for (const file of this.upload.files) {
      if (!existsSync(file.path) || statSync(file.path).size !== file.size) {
        this.upload = null;
        throw new Error("incomplete");
      }
    }
    const paths = this.upload.files.map((file) => file.path);
    this.upload = null;
    return paths;
  }

  /** Moves a finished upload into the chat session's tmp folder. */
  attachToChat(sessionId: string, token: string): string[] {
    const sources = this.finishUpload(token);
    const destDir = join(this.paths.state, "tmp", sessionId, "files", token);
    mkdirSync(destDir, { recursive: true });
    return sources.map((source) => {
      const dest = join(destDir, basename(source));
      copyFileSync(source, dest);
      return dest;
    });
  }

  private beginUpload(params: Record<string, unknown>): string {
    if (this.upload) throw new Error("another upload is in progress");
    const files = Array.isArray(params.files) ? params.files : [];
    if (files.length < 1) throw new Error("attach 1 to 8 files");
    const id = newId();
    const dir = join(this.paths.state, "tmp", id, "files");
    mkdirSync(dir, { recursive: true });
    this.upload = {
      id,
      files: files.map((file) => {
        const spec = file as { name?: string; size?: number };
        const name = String(spec.name ?? "file");
        const path = join(dir, name);
        writeFileSync(path, "");
        return { name, size: Number(spec.size ?? 0), path };
      }),
    };
    return id;
  }

  private chunkUpload(params: Record<string, unknown>): void {
    if (!this.upload || this.upload.id !== params.upload) throw new Error("upload expired");
    const file = this.upload.files[Number(params.index ?? -1)];
    if (!file) throw new Error("unknown file");
    const bytes = Buffer.from(String(params.data ?? ""), "base64");
    const offset = Number(params.offset ?? 0);
    const current = existsSync(file.path) ? statSync(file.path).size : 0;
    if (offset !== current || offset + bytes.length > file.size) {
      throw new Error("invalid file offset or length");
    }
    writeFileSync(file.path, bytes, { flag: "a" });
  }

  private listTests(sessionId: string): TestRun[] {
    return this.db
      .prepare("select * from test_runs where session_id=? order by started_at")
      .all(sessionId)
      .map((row) => this.toRun(row as Record<string, unknown>));
  }

  private runTests(sessionId: string, name: string): TestRun {
    const session = this.catalog.session(sessionId);
    const test = loadRepoConfig(session.cwd).tests.find((item) => item.name === name);
    if (!test) throw new Error(`no test called ${name}`);
    const run: TestRun = {
      id: newId(),
      sessionId,
      name,
      command: test.run,
      cwd: session.cwd,
      status: "running",
      startedAt: Date.now(),
      endedAt: null,
      passed: 0,
      failed: 0,
      skipped: 0,
      failures: [],
      output: "",
    };
    this.saveRun(run);
    this.emit("test.changed", run);
    const child = spawn(this.catalog.shellPath(), ["-lc", test.run], {
      cwd: session.cwd,
      env: process.env,
    });
    let output = "";
    child.stdout.on("data", (chunk) => {
      output += String(chunk);
    });
    child.stderr.on("data", (chunk) => {
      output += String(chunk);
    });
    child.on("close", (code) => {
      const failures = this.failures(output);
      const summary = /Tests:\s+(\d+) failed,\s+(\d+) passed,\s+(\d+) total/.exec(output);
      run.output = output;
      run.endedAt = Date.now();
      run.failures = failures;
      run.failed = summary ? Number(summary[1]) : failures.length;
      run.passed = summary ? Number(summary[2]) : code === 0 ? 1 : 0;
      run.skipped = 0;
      run.status = code === 0 ? "passed" : "failed";
      this.saveRun(run);
      this.emit("test.changed", run);
    });
    return run;
  }

  private failures(output: string): TestFailure[] {
    const failures: TestFailure[] = [];
    for (const line of output.split("\n")) {
      const match = /^(.+?):(\d+):\s+(.*)$/.exec(line);
      if (!match) continue;
      failures.push({
        name: match[3] ?? line,
        file: match[1] ?? null,
        line: Number(match[2]),
        col: null,
        message: match[3] ?? line,
      });
    }
    return failures;
  }

  private saveRun(run: TestRun): void {
    this.runs.set(run.id, run);
    this.db
      .prepare(
        `insert into test_runs (
          id, session_id, name, command, cwd, status, started_at, ended_at,
          passed, failed, skipped, failures, output
        ) values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        on conflict(id) do update set
          status=excluded.status, ended_at=excluded.ended_at, passed=excluded.passed,
          failed=excluded.failed, skipped=excluded.skipped, failures=excluded.failures,
          output=excluded.output`,
      )
      .run(
        run.id,
        run.sessionId,
        run.name,
        run.command,
        run.cwd,
        run.status,
        run.startedAt,
        run.endedAt,
        run.passed,
        run.failed,
        run.skipped,
        JSON.stringify(run.failures),
        run.output,
      );
  }

  private toRun(row: Record<string, unknown>): TestRun {
    return {
      id: String(row.id),
      sessionId: String(row.session_id),
      name: String(row.name),
      command: String(row.command),
      cwd: String(row.cwd),
      status: row.status as TestRun["status"],
      startedAt: Number(row.started_at),
      endedAt: row.ended_at == null ? null : Number(row.ended_at),
      passed: Number(row.passed),
      failed: Number(row.failed),
      skipped: Number(row.skipped),
      failures: JSON.parse(String(row.failures ?? "[]")) as TestFailure[],
      output: String(row.output ?? ""),
    };
  }

  private transcribe(params: Record<string, unknown>): string {
    const data = String(params.data ?? "");
    if (data.length > 2_560_000) throw new Error("Dictation exceeds one minute");
    const bytes = Buffer.from(data, "base64");
    const m4a = params.m4a === true;
    if (!m4a && (bytes.length < 3200 || bytes.length % 2 !== 0)) {
      throw new Error("Invalid 16 kHz microphone audio");
    }
    const model = resolveWhisperModelPath(this.paths);
    if (!model) throw new Error("Download a voice model in Settings → Voice (or set SATURN_WHISPER_MODEL)");
    const dir = mkdtempSync(join(tmpdir(), "saturn-voice-"));
    try {
      const wav = join(dir, "audio.wav");
      if (m4a) {
        const input = join(dir, "input.m4a");
        writeFileSync(input, bytes);
        execFileSync(
          "ffmpeg",
          [
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            "mov",
            "-i",
            input,
            "-t",
            "60",
            "-vn",
            "-ac",
            "1",
            "-ar",
            "16000",
            wav,
          ],
          { timeout: 60_000 },
        );
      } else {
        writeFileSync(wav, encodePcm16kMonoWav(bytes));
      }
      const language = params.language === "da" || params.language === "en" ? params.language : "auto";
      const text = execFileSync(
        "whisper-cli",
        ["--no-timestamps", "-m", model, "-l", language, "-f", wav],
        { encoding: "utf8", timeout: 600_000 },
      ).trim();
      if (!text) throw new Error("No speech was transcribed");
      return text;
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }

  private ghCache?: { data: GitHubContributions; at: number };

  private githubContributions(params: Record<string, unknown>): GitHubContributions {
    const refresh = params.refresh === true;
    if (!refresh && this.ghCache && Date.now() - this.ghCache.at < 15 * 60_000) {
      return this.ghCache.data;
    }
    const query = `query { viewer { login contributionsCollection { contributionCalendar { totalContributions weeks { contributionDays { date contributionCount contributionLevel } } } } } }`;
    const levels: Record<string, 0 | 1 | 2 | 3 | 4> = {
      NONE: 0,
      FIRST_QUARTILE: 1,
      SECOND_QUARTILE: 2,
      THIRD_QUARTILE: 3,
      FOURTH_QUARTILE: 4,
    };
    const login = process.env.SATURN_GITHUB_LOGIN?.trim();
    const env = { ...process.env };
    if (login) {
      try {
        const token = execFileSync("gh", ["auth", "token", "--hostname", "github.com", "--user", login], {
          encoding: "utf8",
          timeout: 10_000,
        }).trim();
        if (token) env.GH_TOKEN = token;
      } catch {
        // Fall back to active gh account
      }
    }
    let stdout: string;
    try {
      stdout = execFileSync("gh", ["api", "graphql", "-f", `query=${query}`], {
        encoding: "utf8",
        timeout: 15_000,
        maxBuffer: 4 * 1024 * 1024,
        env,
      });
    } catch {
      throw new Error("Sign in with `gh auth login` to show your GitHub year");
    }
    const parsed = JSON.parse(stdout) as {
      data?: {
        viewer?: {
          login: string;
          contributionsCollection: {
            contributionCalendar: {
              totalContributions: number;
              weeks: { contributionDays: { date: string; contributionCount: number; contributionLevel: string }[] }[];
            };
          };
        };
      };
    };
    const viewer = parsed.data?.viewer;
    if (!viewer) throw new Error("GitHub returned no viewer");
    const cal = viewer.contributionsCollection.contributionCalendar;
    const data: GitHubContributions = {
      login: viewer.login,
      total: cal.totalContributions,
      fetchedAt: new Date().toISOString(),
      days: cal.weeks.flatMap((w) =>
        w.contributionDays.map((d) => ({
          date: d.date,
          count: d.contributionCount,
          level: levels[d.contributionLevel] ?? 0,
        })),
      ),
    };
    this.ghCache = { data, at: Date.now() };
    return data;
  }

  private repoConfig(params: Record<string, unknown>): RepoConfig {
    const project = this.catalog.project(String(params.projectId ?? ""));
    const repo =
      project.repos.find((item) => item.name === params.repo) ?? project.repos[0];
    if (!repo) throw new Error("a project needs at least one folder");
    return loadRepoConfig(repo.path);
  }

  private suggestConfig(params: Record<string, unknown>) {
    const config = this.repoConfig(params);
    const content = existsSync(config.path)
      ? readFileSync(config.path, "utf8")
      : "[commands]\n";
    return { path: config.path, content };
  }

  private writeConfig(params: Record<string, unknown>): RepoConfig {
    const project = this.catalog.project(String(params.projectId ?? ""));
    const repo =
      project.repos.find((item) => item.name === params.repo) ?? project.repos[0];
    if (!repo) throw new Error("a project needs at least one folder");
    const body = String(params.content ?? "");
    writeFileSync(join(repo.path, "saturn.toml"), body.endsWith("\n") ? body : `${body}\n`);
    return loadRepoConfig(repo.path);
  }

  private pair(): PairLink {
    const url = `ws://127.0.0.1:${this.port}`;
    const link = `saturn://pair?url=${encodeURIComponent(url)}&token=${encodeURIComponent(this.token)}`;
    return {
      url,
      link,
      svg: `<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="220" height="220"></svg>`,
      localOnly: true,
    };
  }

  private composerPaths(params: Record<string, unknown>) {
    const cwd = params.sessionId
      ? this.catalog.session(String(params.sessionId)).cwd
      : this.catalog.project(String(params.projectId ?? "")).repos[0]?.path;
    if (!cwd) throw new Error("Choose a project or a session");
    try {
      return execFileSync(
        "git",
        ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "."],
        { cwd, encoding: "utf8" },
      )
        .split("\0")
        .filter(Boolean)
        .map((path) => ({ name: path, directory: false }));
    } catch {
      return [];
    }
  }

  private searchSessions(params: Record<string, unknown>) {
    const query = String(params.query ?? "").toLowerCase();
    return this.db
      .prepare("select * from sessions order by last_activity desc")
      .all()
      .map((row) => this.catalog.session(String((row as { id: string }).id)))
      .filter((session) =>
        `${session.title} ${session.prompt ?? ""}`.toLowerCase().includes(query),
      )
      .slice(0, Number(params.limit ?? 100));
  }

  private updateStatus(params: Record<string, unknown>): UpdateStatus {
    const configPath = join(this.paths.config, "config.toml");
    let config = existsSync(configPath) ? readFileSync(configPath, "utf8") : "";
    if (typeof params.channel === "string") {
      if (params.channel.startsWith("-") || !params.channel) {
        throw new Error("Not a branch name");
      }
      if (/^\s*channel\s*=/m.test(config)) {
        config = config.replace(/^\s*channel\s*=\s*"[^"]*"/m, `channel = "${params.channel}"`);
      } else if (/\[update\]/.test(config)) {
        config = config.replace("[update]", `[update]\nchannel = "${params.channel}"`);
      } else {
        config += `\n[update]\nchannel = "${params.channel}"\n`;
      }
      writeFileSync(configPath, config);
    }
    let channel =
      /\[update\][\s\S]*?channel\s*=\s*"([^"]*)"/.exec(config)?.[1] ??
      (typeof params.channel === "string" ? params.channel : "");
    const repoGuess = /\[update\][\s\S]*?repo\s*=\s*"([^"]*)"/.exec(config)?.[1] ?? "";
    if (!channel && repoGuess) {
      try {
        execFileSync("git", ["rev-parse", "nightly"], {
          cwd: repoGuess,
          stdio: "ignore",
        });
        channel = "nightly";
      } catch {
        channel = "stable";
      }
    }
    if (!channel) channel = "stable";
    if (channel.startsWith("-")) throw new Error("Not a branch name");
    const repo = /\[update\][\s\S]*?repo\s*=\s*"([^"]*)"/.exec(config)?.[1] ?? "";
    let latest: UpdateStatus["latest"] = null;
    let error: string | null = null;
    if (channel.startsWith("pr:")) {
      error = `refs/pull/${channel.slice(3)}/head`;
    } else if (repo && (params.check || typeof params.channel === "string")) {
      try {
        const ref = channel === "nightly" ? "nightly" : channel;
        const commit = execFileSync("git", ["rev-parse", ref], {
          cwd: repo,
          encoding: "utf8",
        }).trim();
        latest = { commit, time: null, dirty: false, channel };
      } catch (cause) {
        error = cause instanceof Error ? cause.message : String(cause);
      }
    }
    return {
      channel,
      repo,
      current: null,
      latest,
      available: false,
      changes: [],
      previous: null,
      checked: Date.now(),
      checking: false,
      error,
      job: null,
      log: [],
      agents: [],
    };
  }

  private worktrees(): Worktrees {
    return { cleanup: false, idleDays: 14, list: [] };
  }

  private servicesState(sessionId: string) {
    const target = composeTarget(this.catalog, sessionId, this.paths.state);
    return servicesGet(this.catalog, sessionId, {
      busy: this.svcBusy.get(target.cwd) ?? null,
      error: this.svcError.get(target.cwd) ?? null,
      stateDir: this.paths.state,
    });
  }

  private async servicesAction(params: Record<string, unknown>) {
    const sessionId = String(params.sessionId ?? "");
    const action = String(params.action ?? "") as ServiceAction;
    if (!SERVICE_ACTIONS.has(action)) throw new Error(`unknown service action ${action}`);
    const service =
      typeof params.service === "string" && params.service ? params.service : undefined;
    const t = composeTarget(this.catalog, sessionId, this.paths.state);
    if (!t.target) throw new Error("no compose file found in this checkout");
    const busy = this.svcBusy.get(t.cwd);
    if (busy) throw new Error(`still busy: ${busy}`);
    const verb = action === "build" ? "rebuild" : action;
    const label = service ? `${verb} ${service}` : verb;
    this.svcBusy.set(t.cwd, label);
    this.svcError.delete(t.cwd);
    const target = t.target;
    void this.finishAction(sessionId, t.cwd, t.slot, action, service, label, target);
    const state = await this.servicesState(sessionId);
    this.emit("services.changed", state);
    return state;
  }

  private async finishAction(
    sessionId: string,
    cwd: string,
    slot: number,
    action: ServiceAction,
    service: string | undefined,
    label: string,
    target: NonNullable<ReturnType<typeof composeTarget>["target"]>,
  ): Promise<void> {
    try {
      const ready = action === "down" ? target : await prepareSlot(target, slot, this.paths.state);
      const long = action === "up" || action === "build";
      await compose(ready, actionArgs(action, service), long ? 900_000 : 120_000);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      this.svcError.set(cwd, `${label}: ${message}`);
    } finally {
      this.svcBusy.delete(cwd);
    }
    if (this.closed) return;
    try {
      this.emit("services.changed", await this.servicesState(sessionId));
    } catch {
      // The session may have gone away while compose was running.
    }
  }

  private async servicesLogs(params: Record<string, unknown>) {
    const sessionId = String(params.sessionId ?? "");
    const service = String(params.service ?? "");
    const since = params.since == null ? null : String(params.since);
    const tail = Number(params.tail ?? 500);
    return {
      lines: await servicesLogs(
        this.catalog,
        sessionId,
        service,
        since,
        Number.isFinite(tail) ? tail : 500,
        this.paths.state,
      ),
    };
  }

  private servicesShell(params: Record<string, unknown>): Session {
    if (!this.startSession) throw new Error("sessions are not ready");
    const sessionId = String(params.sessionId ?? "");
    const service = String(params.service ?? "");
    const source = this.catalog.session(sessionId);
    const t = composeTarget(this.catalog, sessionId, this.paths.state);
    if (!t.target) throw new Error("no compose file in this checkout");
    const inner = [
      "docker",
      ...composeArgs(t.target, [
        "exec",
        service,
        "sh",
        "-c",
        "command -v bash >/dev/null && exec bash || exec sh",
      ]),
    ];
    return this.startSession({
      projectId: source.projectId,
      repo: source.repo,
      branch: source.branch,
      cwd: source.cwd,
      kind: "shell",
      command: shellCommand(this.catalog.shellPath(), inner),
      title: `${service} shell`,
    });
  }
}

export function encodePcm16kMonoWav(pcm: Buffer): Buffer {
  const maxBytes = 60 * 16_000 * 2;
  const payload = pcm.length > maxBytes ? pcm.subarray(0, maxBytes) : pcm;
  const header = Buffer.alloc(44);
  header.write("RIFF", 0, "ascii");
  header.writeUInt32LE(36 + payload.length, 4);
  header.write("WAVE", 8, "ascii");
  header.write("fmt ", 12, "ascii");
  header.writeUInt32LE(16, 16); // PCM format chunk size
  header.writeUInt16LE(1, 20); // PCM audio format
  header.writeUInt16LE(1, 22); // mono
  header.writeUInt32LE(16_000, 24); // sample rate
  header.writeUInt32LE(32_000, 28); // byte rate (16000 * 1 * 2)
  header.writeUInt16LE(2, 32); // block align (1 * 2)
  header.writeUInt16LE(16, 34); // bits per sample
  header.write("data", 36, "ascii");
  header.writeUInt32LE(payload.length, 40);
  return Buffer.concat([header, payload]);
}

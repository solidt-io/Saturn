import type { AgentDef, ProviderAuthStatus, ProviderKind, ProviderLoginState } from "@saturn/protocol";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { readConfig, removeTable, setTable, writeConfig } from "./config.ts";
import { agentBinary, agentsFromConfig, withInstalled } from "./drivers/models.ts";
import type { SaturnPaths } from "./home.ts";

type Emit = (event: string, data: unknown) => void;

const BUILTINS = new Set(["claude", "codex", "pi", "antigravity", "vibe", "cursor", "gemini"]);
const URL_RE = /https:\/\/[^\s"'<>)\]]+/;

type ActiveLogin = {
  id: string;
  name: string;
  kind: ProviderKind;
  home: string | null;
  needsCode: boolean;
  url: string | null;
  output: string;
  proc: ReturnType<typeof Bun.spawn>;
  stdin: { write(data: string): unknown; flush?: () => unknown } | null;
  urlWaiters: Array<() => void>;
  exitWaiters: Array<() => void>;
  exited: boolean;
};

function newId(): string {
  return Buffer.from(crypto.getRandomValues(new Uint8Array(6))).toString("base64url");
}

function findOnPath(bin: string): boolean {
  if (!bin) return false;
  if (bin.includes("/")) return existsSync(bin);
  for (const dir of (process.env.PATH ?? "").split(":")) {
    if (dir && existsSync(join(dir, bin))) return true;
  }
  return false;
}

export function providerKind(agent: Pick<AgentDef, "name" | "run" | "chat">): ProviderKind {
  const bin = agentBinary(agent.run)?.split("/").pop() ?? "";
  if (bin === "agy" || agent.name === "antigravity" || agent.name.startsWith("antigravity")) return "antigravity";
  if (agent.chat === "claude" || bin === "claude" || agent.name === "claude") return "claude";
  if (agent.chat === "codex" || bin === "codex" || agent.name === "codex") return "codex";
  if (agent.chat === "pi" || bin === "pi" || agent.name === "pi") return "pi";
  return "other";
}

async function execShort(
  cmd: string[],
  env?: Record<string, string | undefined>,
  timeoutMs = 2500,
): Promise<{ code: number; stdout: string; stderr: string }> {
  try {
    const proc = Bun.spawn(cmd, {
      stdin: "ignore",
      stdout: "pipe",
      stderr: "pipe",
      env: env ?? process.env,
    });
    const timer = setTimeout(() => {
      try {
        proc.kill("SIGKILL");
      } catch {
        // ignore
      }
    }, timeoutMs);
    const [stdout, stderr, code] = await Promise.all([
      new Response(proc.stdout).text(),
      new Response(proc.stderr).text(),
      proc.exited,
    ]);
    clearTimeout(timer);
    return { code, stdout, stderr };
  } catch {
    return { code: 1, stdout: "", stderr: "" };
  }
}

export class ProvidersService {
  private readonly paths: SaturnPaths;
  private readonly emit: Emit;
  private readonly logins = new Map<string, ActiveLogin>();

  constructor(paths: SaturnPaths, emit: Emit) {
    this.paths = paths;
    this.emit = emit;
  }

  supports(method: string): boolean {
    return (
      method === "providers.list" ||
      method === "providers.login" ||
      method === "providers.submitCode" ||
      method === "providers.cancelLogin" ||
      method === "providers.logout" ||
      method === "providers.add" ||
      method === "providers.remove"
    );
  }

  async handle(method: string, params: Record<string, unknown>): Promise<unknown> {
    switch (method) {
      case "providers.list":
        return this.list();
      case "providers.login":
        return this.login(String(params.name ?? ""), params.isolated !== false);
      case "providers.submitCode":
        return this.submitCode(String(params.name ?? ""), String(params.code ?? ""));
      case "providers.cancelLogin":
        return this.cancelLogin(String(params.name ?? ""));
      case "providers.logout":
        return this.logout(String(params.name ?? ""));
      case "providers.add":
        return this.add(
          String(params.base ?? "") as "antigravity" | "claude" | "codex" | "pi",
          String(params.name ?? ""),
        );
      case "providers.remove":
        return this.remove(String(params.name ?? ""));
      default:
        throw new Error(`Unknown providers method: ${method}`);
    }
  }

  close(): void {
    for (const active of this.logins.values()) {
      try {
        active.proc.kill("SIGTERM");
      } catch {
        // ignore
      }
    }
    this.logins.clear();
  }

  private isolatedDir(name: string): string {
    return join(this.paths.data, "providers", name);
  }

  private configuredAgents(): AgentDef[] {
    return agentsFromConfig(readConfig(this.paths));
  }

  private loginState(name: string): ProviderLoginState | null {
    const active = this.logins.get(name);
    if (!active) return null;
    return {
      id: active.id,
      url: active.url,
      needsCode: active.needsCode,
      output: active.output.slice(-1200),
    };
  }

  private async checkAuth(agent: AgentDef, kind: ProviderKind, installed: boolean): Promise<{ signedIn: boolean; account: string | null }> {
    if (!installed) return { signedIn: false, account: null };
    const bin = agentBinary(agent.run) ?? kind;

    if (kind === "antigravity") {
      if (agent.home) {
        const marker = join(agent.home, ".saturn-signed-in.json");
        if (existsSync(marker)) {
          try {
            const parsed = JSON.parse(readFileSync(marker, "utf8")) as { account?: string | null };
            return { signedIn: true, account: parsed.account ?? "Isolated Saturn account" };
          } catch {
            return { signedIn: true, account: "Isolated Saturn account" };
          }
        }
        const creds = [
          join(agent.home, "oauth_creds.json"),
          join(agent.home, "google_accounts.json"),
          join(agent.home, "antigravity-acp", "oauth_creds.json"),
          join(agent.home, "antigravity-acp", "google_accounts.json"),
        ];
        if (creds.some((p) => existsSync(p))) {
          return { signedIn: true, account: "Isolated Saturn account" };
        }
        return { signedIn: false, account: null };
      }
      const res = await execShort([bin, "login", "--status"]);
      return { signedIn: res.code === 0, account: res.code === 0 ? "Signed in" : null };
    }

    if (kind === "claude") {
      const env = agent.home ? { ...process.env, CLAUDE_CONFIG_DIR: agent.home } : process.env;
      if (agent.home && !existsSync(agent.home)) return { signedIn: false, account: null };
      const res = await execShort([bin, "auth", "status", "--json"], env);
      try {
        const parsed = JSON.parse(res.stdout) as { loggedIn?: boolean; email?: string; authMethod?: string };
        return {
          signedIn: Boolean(parsed.loggedIn),
          account: parsed.loggedIn ? (parsed.email || parsed.authMethod || "Signed in") : null,
        };
      } catch {
        return { signedIn: res.code === 0, account: null };
      }
    }

    if (kind === "codex") {
      if (agent.home && !existsSync(join(agent.home, "auth.json"))) {
        return { signedIn: false, account: null };
      }
      const env = agent.home ? { ...process.env, CODEX_HOME: agent.home } : process.env;
      const res = await execShort([bin, "login", "status"], env);
      const text = (res.stdout || res.stderr).trim();
      return {
        signedIn: res.code === 0,
        account: res.code === 0 ? (text.split("\n")[0] || "Signed in") : null,
      };
    }

    if (kind === "pi") {
      const dir = agent.home || process.env.PI_CODING_AGENT_DIR || join(homedir(), ".pi/agent");
      const authFile = join(dir, "auth.json");
      if (!existsSync(authFile)) return { signedIn: false, account: null };
      try {
        const parsed = JSON.parse(readFileSync(authFile, "utf8")) as Record<string, unknown>;
        const keys = Object.keys(parsed);
        return { signedIn: keys.length > 0, account: keys.length > 0 ? keys.join(", ") : null };
      } catch {
        return { signedIn: false, account: null };
      }
    }

    return { signedIn: false, account: null };
  }

  private async statusOf(agent: AgentDef): Promise<ProviderAuthStatus> {
    const kind = providerKind(agent);
    const bin = agentBinary(agent.run) ?? "";
    const installed = findOnPath(bin);
    const auth = await this.checkAuth(agent, kind, installed);
    return {
      name: agent.name,
      kind,
      builtin: BUILTINS.has(agent.name),
      installed,
      isolated: Boolean(agent.home),
      home: agent.home ?? null,
      signedIn: auth.signedIn,
      account: auth.account,
      login: this.loginState(agent.name),
    };
  }

  async list(): Promise<ProviderAuthStatus[]> {
    const agents = this.configuredAgents();
    return Promise.all(agents.map((agent) => this.statusOf(agent)));
  }

  private async broadcast(withAgents = false): Promise<ProviderAuthStatus[]> {
    if (withAgents) {
      const agents = withInstalled(agentsFromConfig(readConfig(this.paths)));
      this.emit("agents.changed", agents);
    }
    const providers = await this.list();
    this.emit("providers.changed", { providers });
    return providers;
  }

  async login(name: string, isolated = true): Promise<ProviderAuthStatus> {
    const agents = this.configuredAgents();
    let agent = agents.find((a) => a.name === name);
    if (!agent) throw new Error(`Unknown provider: ${name}`);

    const kind = providerKind(agent);
    if (kind === "other") throw new Error(`Sign-in is not supported for ${name}`);

    const bin = agentBinary(agent.run) ?? kind;
    if (!findOnPath(bin)) throw new Error(`${bin} is not installed on this machine.`);

    // Ensure isolated Saturn provider dir when requested (like T3 Code)
    let home = agent.home ?? null;
    let configChanged = false;
    if (isolated && !home) {
      home = this.isolatedDir(name);
      mkdirSync(home, { recursive: true });
      const next = setTable(readConfig(this.paths), `agents.${name}`, { home });
      writeConfig(this.paths, next);
      configChanged = true;
      agent = { ...agent, home };
    } else if (home) {
      mkdirSync(home, { recursive: true });
    }

    // Cancel any existing login for this provider
    const prev = this.logins.get(name);
    if (prev) {
      try {
        prev.proc.kill("SIGTERM");
      } catch {
        // ignore
      }
      this.logins.delete(name);
    }

    let cmd: string[];
    let env: Record<string, string | undefined> = { ...process.env };
    let needsCode = false;

    if (kind === "antigravity") {
      if (home) {
        cmd = [bin, "acp", "--gemini-dir", home, "--app-data-dir", "antigravity-acp", "--login"];
        needsCode = true;
      } else {
        cmd = [bin, "login", "--no-browser"];
        needsCode = true;
      }
    } else if (kind === "claude") {
      cmd = [bin, "auth", "login"];
      if (home) env.CLAUDE_CONFIG_DIR = home;
    } else if (kind === "codex") {
      cmd = [bin, "login"];
      if (home) env.CODEX_HOME = home;
    } else {
      cmd = [bin, "auth", "login"];
      if (home) env.PI_CODING_AGENT_DIR = home;
    }

    const proc = Bun.spawn(cmd, {
      stdin: "pipe",
      stdout: "pipe",
      stderr: "pipe",
      env,
    });

    const active: ActiveLogin = {
      id: newId(),
      name,
      kind,
      home,
      needsCode,
      url: null,
      output: "",
      proc,
      stdin: proc.stdin && typeof proc.stdin !== "number" ? proc.stdin : null,
      urlWaiters: [],
      exitWaiters: [],
      exited: false,
    };
    this.logins.set(name, active);

    const onChunk = (text: string) => {
      active.output = (active.output + text).slice(-4000);
      if (!active.url) {
        const match = URL_RE.exec(active.output);
        if (match) {
          active.url = match[0];
          for (const resolve of active.urlWaiters.splice(0)) resolve();
        }
      }
      void this.broadcast(false);
    };

    const pump = async (stream: ReadableStream<Uint8Array> | number | null | undefined) => {
      if (!stream || typeof stream === "number") return;
      const reader = stream.getReader();
      const decoder = new TextDecoder();
      try {
        while (true) {
          const { done, value } = await reader.read();
          if (done) break;
          onChunk(decoder.decode(value, { stream: true }));
        }
      } catch {
        // ignore
      }
    };

    void pump(proc.stdout);
    void pump(proc.stderr);

    void proc.exited.then((code) => {
      active.exited = true;
      if (code === 0 && kind === "antigravity" && home) {
        try {
          writeFileSync(
            join(home, ".saturn-signed-in.json"),
            JSON.stringify({ signedInAt: Date.now(), account: "Google (isolated)" }),
          );
        } catch {
          // ignore
        }
      }
      if (this.logins.get(name)?.id === active.id) {
        this.logins.delete(name);
      }
      for (const resolve of active.urlWaiters.splice(0)) resolve();
      for (const resolve of active.exitWaiters.splice(0)) resolve();
      void this.broadcast(true);
    });

    // Wait briefly for the OAuth URL to appear so the caller can open it right away
    if (!active.url && !active.exited) {
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, 2500);
        active.urlWaiters.push(() => {
          clearTimeout(timer);
          resolve();
        });
      });
    }

    const all = await this.broadcast(configChanged);
    return all.find((p) => p.name === name) ?? (await this.statusOf(agent));
  }

  async submitCode(name: string, code: string): Promise<ProviderAuthStatus> {
    const active = this.logins.get(name);
    if (!active || !active.stdin) {
      throw new Error(`No active sign-in for ${name}`);
    }
    const trimmed = code.trim();
    if (!trimmed) throw new Error("Paste the authorization code or callback URL first.");
    active.stdin.write(`${trimmed}\n`);
    active.stdin.flush?.();

    if (!active.exited) {
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, 4500);
        active.exitWaiters.push(() => {
          clearTimeout(timer);
          resolve();
        });
      });
    }

    const all = await this.broadcast(true);
    const found = all.find((p) => p.name === name);
    if (!found) throw new Error(`Unknown provider: ${name}`);
    return found;
  }

  async cancelLogin(name: string): Promise<ProviderAuthStatus> {
    const active = this.logins.get(name);
    if (active) {
      try {
        active.proc.kill("SIGTERM");
      } catch {
        // ignore
      }
      this.logins.delete(name);
    }
    const all = await this.broadcast(false);
    const found = all.find((p) => p.name === name);
    if (!found) throw new Error(`Unknown provider: ${name}`);
    return found;
  }

  async logout(name: string): Promise<ProviderAuthStatus> {
    const active = this.logins.get(name);
    if (active) {
      try {
        active.proc.kill("SIGTERM");
      } catch {
        // ignore
      }
      this.logins.delete(name);
    }
    const agent = this.configuredAgents().find((a) => a.name === name);
    if (!agent) throw new Error(`Unknown provider: ${name}`);
    const kind = providerKind(agent);
    const bin = agentBinary(agent.run) ?? kind;

    if (kind === "antigravity") {
      if (agent.home) {
        rmSync(join(agent.home, ".saturn-signed-in.json"), { force: true });
        rmSync(join(agent.home, "antigravity-acp"), { recursive: true, force: true });
        rmSync(join(agent.home, "oauth_creds.json"), { force: true });
        rmSync(join(agent.home, "google_accounts.json"), { force: true });
      } else if (findOnPath(bin)) {
        await execShort([bin, "logout"]);
      }
    } else if (kind === "claude") {
      const env = agent.home ? { ...process.env, CLAUDE_CONFIG_DIR: agent.home } : process.env;
      if (findOnPath(bin)) await execShort([bin, "auth", "logout"], env);
      if (agent.home) rmSync(join(agent.home, ".credentials.json"), { force: true });
    } else if (kind === "codex") {
      const env = agent.home ? { ...process.env, CODEX_HOME: agent.home } : process.env;
      if (findOnPath(bin)) await execShort([bin, "logout"], env);
      if (agent.home) rmSync(join(agent.home, "auth.json"), { force: true });
    } else if (kind === "pi") {
      const dir = agent.home || process.env.PI_CODING_AGENT_DIR || join(homedir(), ".pi/agent");
      rmSync(join(dir, "auth.json"), { force: true });
    }

    const all = await this.broadcast(true);
    return all.find((p) => p.name === name) ?? (await this.statusOf(agent));
  }

  async add(base: "antigravity" | "claude" | "codex" | "pi", rawName: string): Promise<ProviderAuthStatus[]> {
    if (!["antigravity", "claude", "codex", "pi"].includes(base)) {
      throw new Error(`Unsupported provider base: ${base}`);
    }
    const name = rawName.trim();
    if (!/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,40}$/.test(name)) {
      throw new Error("Account name must start with a letter or number and use only letters, numbers, '-' or '_'.");
    }
    if (this.configuredAgents().some((a) => a.name === name)) {
      throw new Error(`An account named "${name}" already exists.`);
    }
    const home = this.isolatedDir(name);
    mkdirSync(home, { recursive: true });
    const next = setTable(readConfig(this.paths), `agents.${name}`, { base, home });
    writeConfig(this.paths, next);
    return this.broadcast(true);
  }

  async remove(name: string): Promise<ProviderAuthStatus[]> {
    if (BUILTINS.has(name)) {
      throw new Error(`Built-in provider "${name}" cannot be removed.`);
    }
    const active = this.logins.get(name);
    if (active) {
      try {
        active.proc.kill("SIGTERM");
      } catch {
        // ignore
      }
      this.logins.delete(name);
    }
    const next = removeTable(readConfig(this.paths), `agents.${name}`);
    writeConfig(this.paths, next);
    return this.broadcast(true);
  }
}

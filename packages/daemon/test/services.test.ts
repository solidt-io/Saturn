import { describe, expect, it } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  actionArgs,
  bytes,
  composeArgs,
  composeFiles,
  composeProject,
  errorCounts,
  mergeServices,
  parsePs,
  parseStats,
  portEnv,
  slotOverride,
} from "../src/services.ts";

const ps = [
  {
    ID: "08f3e19fceae",
    Image: "oven/bun:1.4-alpine",
    Name: "saturn-demo-main-api-1",
    Service: "api",
    State: "running",
    Status: "Up 3 seconds",
    Health: "",
    Publishers: [
      { URL: "0.0.0.0", TargetPort: 3000, PublishedPort: 13000, Protocol: "tcp" },
      { URL: "::", TargetPort: 3000, PublishedPort: 13000, Protocol: "tcp" },
    ],
  },
  {
    ID: "21ef",
    Image: "postgres:18-alpine",
    Name: "saturn-demo-main-db-1",
    Service: "db",
    State: "exited",
    Status: "Exited (0) 2 minutes ago",
    Health: "",
    Publishers: [{ URL: "", TargetPort: 5432, PublishedPort: 0, Protocol: "tcp" }],
  },
];

describe("compose service helpers", () => {
  it("names compose projects per project and branch", () => {
    expect(composeProject("Demo API", "feat/rate-limit", 1)).toBe("saturn-demo-api-feat-rate-limit");
    expect(composeProject("demo", null, 0)).toBe("saturn-demo-main");
    expect(composeProject("demo", null, 3)).toBe("saturn-demo-slot3");
    expect(composeProject("x".repeat(80), "b", 0).length).toBeLessThanOrEqual(63);
    expect(composeProject("--", "//", 0)).toBe("saturn-project-main");
  });

  it("shifts ports by slot", () => {
    expect(portEnv({ API_PORT: 3000, DB_PORT: 5432 }, 0)).toEqual({
      SATURN_SLOT: "0",
      API_PORT: "3000",
      DB_PORT: "5432",
    });
    expect(portEnv({ API_PORT: 3000 }, 2)).toEqual({ SATURN_SLOT: "2", API_PORT: "3200" });
  });

  it("maps actions to compose arguments", () => {
    expect(actionArgs("up")).toEqual(["up", "-d"]);
    expect(actionArgs("build", "api")).toEqual(["up", "-d", "--build", "api"]);
    expect(actionArgs("down")).toEqual(["down"]);
    expect(actionArgs("down", "db")).toEqual(["rm", "-s", "-f", "db"]);
    expect(actionArgs("restart", "api")).toEqual(["restart", "api"]);
    expect(actionArgs("stop", "")).toEqual(["stop"]);
  });

  it("builds compose argv", () => {
    expect(
      composeArgs(
        { cwd: "/r", files: ["/r/a.yml", "/r/b.yml"], project: "saturn-x-main", env: {} },
        ["ps", "-a"],
      ),
    ).toEqual(["compose", "-p", "saturn-x-main", "-f", "/r/a.yml", "-f", "/r/b.yml", "ps", "-a"]);
  });

  it("parses compose ps as lines or as an array", () => {
    const lines = ps.map((row) => JSON.stringify(row)).join("\n");
    expect(parsePs(lines)).toEqual(parsePs(JSON.stringify(ps)));
    expect(parsePs(lines).map((row) => [row.container, row.info.state, row.info.ports])).toEqual([
      ["saturn-demo-main-api-1", "running", [":13000"]],
      ["saturn-demo-main-db-1", "exited", []],
    ]);
    expect(parsePs(lines)[0]?.info.health).toBeNull();
    expect(parsePs(lines)[0]?.info.image).toBe("oven/bun:1.4-alpine");
    expect(parsePs("not json\n")).toEqual([]);
  });

  it("parses docker stats", () => {
    expect(bytes("15.72MiB / 125.2GiB")).toBe(Math.round(15.72 * 1024 ** 2));
    expect(bytes("512kB")).toBe(512_000);
    expect(bytes("--")).toBeNull();
    expect(
      parseStats(
        '{"CPUPerc":"4.20%","MemUsage":"182MiB / 15GiB","Name":"saturn-demo-main-api-1"}',
      )["saturn-demo-main-api-1"],
    ).toEqual({ cpu: 4.2, mem: 182 * 1024 ** 2 });
  });

  it("counts errors per service from prefixed logs", () => {
    const out = [
      'api-1  | 2026-11-25T06:37:20Z {"level":50,"msg":"boom"}',
      "api-1  | 2026-11-25T06:37:21Z TypeError: x",
      "api-1  | 2026-11-25T06:37:21Z     at f (/app/a.js:1:1)",
      'my-worker-2  | 2026-11-25T06:37:22Z {"level":"error","msg":"again"}',
      "db-1  | 2026-11-25T06:37:22Z LOG:  database system is ready",
    ].join("\n");
    expect(errorCounts(out)).toEqual({ api: 2, "my-worker": 1, db: 0 });
  });

  it("lists services that are defined but not created", () => {
    const merged = mergeServices(
      ["api", "db", "mail"],
      parsePs(JSON.stringify(ps)),
      parseStats('{"CPUPerc":"1%","MemUsage":"1MiB / 1GiB","Name":"saturn-demo-main-api-1"}'),
      { api: 3 },
    );
    expect(merged.map((item) => [item.name, item.state, item.cpu, item.errors])).toEqual([
      ["api", "running", 1, 3],
      ["db", "exited", null, 0],
      ["mail", "missing", null, 0],
    ]);
    expect(merged[2]?.status).toBe("not created");
  });

  it("moves fixed host ports and container names for a worktree", () => {
    const config = JSON.stringify({
      services: {
        web: {
          container_name: "web",
          ports: [
            { target: 80, published: "80" },
            { target: 9000, published: "9000-9002", host_ip: "127.0.0.1" },
          ],
        },
        worker: { image: "x", ports: [{ target: 5000 }] },
        cache: { image: "redis" },
      },
    });
    expect(slotOverride(config, 2)).toBe(
      [
        "services:",
        '  "web":',
        "    container_name: !reset null",
        "    ports: !override",
        '      - {"target":80,"published":"280"}',
        '      - {"target":9000,"published":"9200-9202","host_ip":"127.0.0.1"}',
        "",
      ].join("\n"),
    );
    expect(slotOverride(JSON.stringify({ services: { cache: { image: "redis" } } }), 1)).toBeNull();
    expect(slotOverride("not json", 1)).toBeNull();
  });
});

describe("compose files on disk", () => {
  it("finds override files next to the compose file", () => {
    const dir = mkdtempSync(join(tmpdir(), "saturn-svc-"));
    try {
      expect(composeFiles(dir, null)).toEqual([]);
      writeFileSync(join(dir, "docker-compose.yml"), "services: {}\n");
      expect(composeFiles(dir, "docker-compose.yml")).toEqual([join(dir, "docker-compose.yml")]);
      writeFileSync(join(dir, "docker-compose.override.yml"), "services: {}\n");
      expect(composeFiles(dir, "docker-compose.yml")).toEqual([
        join(dir, "docker-compose.yml"),
        join(dir, "docker-compose.override.yml"),
      ]);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

import { describe, expect, it } from "bun:test";
import { Database } from "bun:sqlite";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Design } from "@saturn/protocol";
import { SaturnClient } from "@saturn/protocol/client";
import { DesignService } from "../src/design.ts";
import { startDesignServer } from "../src/server.ts";

function fixture() {
  const db = new Database(":memory:");
  const service = new DesignService(
    db,
    new Set(["project"]),
    new Map([["session", "project"]]),
  );
  return { db, service };
}

describe("TypeScript design service", () => {
  it("saves versions and preserves visual components", () => {
    const { db, service } = fixture();
    const component = {
      id: "save",
      kind: "button" as const,
      text: "Save",
      x: 10,
      y: 20,
      w: 120,
      h: 40,
    };
    const initial = service.handle("design.read", {
      projectId: "project",
    }) as Design;
    expect(initial.version).toBe(0);
    const saved = service.handle("design.save", {
      projectId: "project",
      version: 0,
      html: '<button id="save">Save</button>',
      components: [component],
      strokes: [
        [
          [10, 20],
          [30, 40],
        ],
      ],
      purposes: { save: "Publish" },
    }) as Design;
    expect(saved.version).toBe(1);
    expect(saved.components).toEqual([component]);
    expect(
      service.handle("design.read", { projectId: "project", version: 1 }),
    ).toBeNull();
    expect(
      service.handle("design.read", { projectId: "project", version: 0 }),
    ).toEqual(saved);
    expect(() =>
      service.handle("design.save", {
        projectId: "project",
        version: 0,
        html: "stale",
      }),
    ).toThrow("Design changed");
    db.close();
  });

  it("keeps history and proposal review independent from the published design", () => {
    const { db, service } = fixture();
    service.handle("design.save", {
      projectId: "project",
      version: 0,
      html: "one",
      purposes: { save: "One" },
    });
    const proposal = service.handle("design.propose", {
      session: "session",
      version: 1,
      html: "agent",
      components: [
        {
          id: "save",
          kind: "button",
          text: "Send",
          x: 10,
          y: 20,
          w: 120,
          h: 40,
        },
      ],
    }) as number;
    expect(
      service.handle("design.proposals", { projectId: "project" }),
    ).toEqual([{ id: proposal, session: "session", version: 1 }]);
    const preview = service.handle("design.preview", {
      projectId: "project",
      proposal,
    }) as Design;
    expect(preview.html).toBe("agent");
    expect(preview.components?.[0].text).toBe("Send");
    expect(
      (service.handle("design.read", { projectId: "project" }) as Design).html,
    ).toBe("one");
    const published = service.handle("design.save", {
      projectId: "project",
      version: 1,
      html: "two",
      proposal,
      purposes: { save: "Two" },
    }) as Design;
    expect(published.version).toBe(2);
    expect(service.handle("design.history", { projectId: "project" })).toEqual([
      1,
    ]);
    const earlier = service.handle("design.read", {
      projectId: "project",
      revision: 1,
    }) as Design;
    expect(earlier.html).toBe("one");
    expect(
      service.handle("design.dismiss", { projectId: "project", proposal: 999 }),
    ).toBe(false);
    db.close();
  });

  it("resolves projects and sessions from the existing database", () => {
    const db = new Database(":memory:");
    db.run("create table projects (id text primary key)");
    db.run(
      "create table sessions (id text primary key, project_id text not null)",
    );
    db.run("insert into projects values ('project')");
    db.run("insert into sessions values ('session', 'project')");
    const service = new DesignService(db);
    expect(
      (service.handle("design.read", { projectId: "project" }) as Design)
        .version,
    ).toBe(0);
    expect(
      (service.handle("design.read", { session: "session" }) as Design).version,
    ).toBe(0);
    expect(() =>
      service.handle("design.read", { projectId: "unknown" }),
    ).toThrow("Project unavailable");
    db.close();
  });

  it("persists designs in a file-backed database", () => {
    const directory = mkdtempSync(join(tmpdir(), "saturn-design-"));
    const path = join(directory, "design.db");
    try {
      const first = new DesignService(new Database(path), new Set(["project"]));
      first.handle("design.save", {
        projectId: "project",
        version: 0,
        html: "persistent",
      });
      first.close();
      const second = new DesignService(
        new Database(path),
        new Set(["project"]),
      );
      expect(
        (second.handle("design.read", { projectId: "project" }) as Design).html,
      ).toBe("persistent");
      second.close();
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  it("serves the same contract through SaturnClient", async () => {
    const { server, service } = startDesignServer({
      token: "secret",
      projects: new Set(["project"]),
      sessions: new Map([["session", "project"]]),
    });
    const bad = new SaturnClient(
      `ws://127.0.0.1:${server.port}`,
      "wrong",
      false,
    );
    await expect(bad.connect()).rejects.toThrow();
    bad.close();
    const client = new SaturnClient(
      `ws://127.0.0.1:${server.port}`,
      "secret",
      false,
    );
    try {
      await client.connect();
      const saved = (await client.call("design.save", {
        projectId: "project",
        version: 0,
        components: [
          {
            id: "save",
            kind: "button",
            text: "Save",
            x: 10,
            y: 20,
            w: 120,
            h: 40,
          },
        ],
      })) as Design;
      expect(saved.version).toBe(1);
      expect(
        ((await client.call("design.read", { projectId: "project" })) as Design)
          .components?.[0].id,
      ).toBe("save");
    } finally {
      client.close();
      server.stop(true);
      service.close();
    }
  });

  it("rejects invalid visual geometry and proposals that would erase strokes", () => {
    const { db, service } = fixture();
    expect(() =>
      service.handle("design.save", {
        projectId: "project",
        version: 0,
        components: [
          {
            id: "bad",
            kind: "button",
            text: "Bad",
            x: 1190,
            y: 0,
            w: 20,
            h: 20,
          },
        ],
      }),
    ).toThrow("outside");
    service.handle("design.save", {
      projectId: "project",
      version: 0,
      strokes: [
        [
          [1, 2],
          [3, 4],
        ],
      ],
    });
    expect(() =>
      service.handle("design.propose", {
        session: "session",
        version: 1,
        strokes: [],
      }),
    ).toThrow("sketches");
    db.close();
  });
});

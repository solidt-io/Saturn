import { Database } from "bun:sqlite";
import type { Design, DesignComponent } from "@saturn/protocol";
import { validateComponents } from "@saturn/protocol/visual";

export type DesignRequest = {
  projectId?: string;
  session?: string;
  version?: number;
  revision?: number;
  proposal?: number;
  html?: string;
  css?: string;
  purposes?: Record<string, string>;
  strokes?: [number, number][][];
  components?: DesignComponent[];
};

export type DesignProposal = { id: number; session: string; version: number };

const emptyDesign = (): Design => ({
  version: 0,
  html: "",
  css: "",
  purposes: {},
  strokes: [],
});
const bytes = new TextEncoder();

function encode(design: Design): string {
  const value = { ...design };
  if (!value.components?.length) delete value.components;
  return JSON.stringify(value);
}

function decode(value: string): Design {
  const parsed = JSON.parse(value) as Partial<Design>;
  return {
    version: parsed.version ?? 0,
    html: parsed.html ?? "",
    css: parsed.css ?? "",
    purposes: parsed.purposes ?? {},
    strokes: parsed.strokes ?? [],
    ...(parsed.components?.length ? { components: parsed.components } : {}),
  };
}

function validate(design: Design): void {
  if (
    design.strokes.length > 500 ||
    design.strokes.reduce((sum, row) => sum + row.length, 0) > 30_000
  ) {
    throw new Error("Invalid sketch or too many points");
  }
  for (const row of design.strokes) {
    for (const point of row) {
      if (
        point.length !== 2 ||
        point.some((value) => !Number.isInteger(value) || value < 0) ||
        point[0] > 1200 ||
        point[1] > 800
      ) {
        throw new Error("Invalid sketch or too many points");
      }
    }
  }
  const purposes = Object.entries(design.purposes);
  if (purposes.length > 500) throw new Error("Invalid element purpose");
  for (const [id, text] of purposes) {
    if (
      !id.trim() ||
      bytes.encode(id).length > 128 ||
      bytes.encode(text).length > 4096
    ) {
      throw new Error("Invalid element purpose");
    }
  }
  const invalid = design.components && validateComponents(design.components);
  if (invalid) throw new Error(invalid);
  if (bytes.encode(encode(design)).length > 1_000_000)
    throw new Error("Design exceeds 1 MB");
}

/** The design portion of saturnd, implemented without native platform code. */
export class DesignService {
  private readonly db: Database;
  private readonly projects?: ReadonlySet<string>;
  private readonly sessions?: ReadonlyMap<string, string>;

  constructor(
    db: Database,
    projects?: ReadonlySet<string>,
    sessions?: ReadonlyMap<string, string>,
  ) {
    this.db = db;
    this.projects = projects;
    this.sessions = sessions;
    this.db.run("pragma busy_timeout = 5000");
    this.db.run(`create table if not exists design_proposals (
      id integer primary key autoincrement,
      project text not null,
      session text not null,
      version integer not null,
      document text not null
    )`);
    this.db.run(
      "create index if not exists proposals_by_project on design_proposals(project,id)",
    );
    this.db.run(`create table if not exists design_history (
      project text not null,
      revision integer not null,
      document text not null,
      primary key(project, revision)
    )`);
    this.db.run(
      "create table if not exists kv (key text primary key, value text not null)",
    );
  }

  close(): void {
    this.db.close();
  }

  handle(method: string, params: DesignRequest): unknown {
    const project = this.project(params);
    switch (method) {
      case "design.history":
        return this.db
          .prepare(
            "select revision from design_history where project=? order by revision desc limit 50",
          )
          .all(project)
          .map((row) => Number((row as { revision: number }).revision));
      case "design.proposals":
        return this.db
          .prepare(
            "select id,session,version from design_proposals where project=? order by id desc limit 20",
          )
          .all(project)
          .map((row) => {
            const item = row as {
              id: number;
              session: string;
              version: number;
            };
            return {
              id: Number(item.id),
              session: item.session,
              version: Number(item.version),
            };
          });
      case "design.preview":
        return this.preview(project, this.proposal(params));
      case "design.dismiss": {
        const result = this.db
          .prepare("delete from design_proposals where project=? and id=?")
          .run(project, this.proposal(params));
        return result.changes === 1;
      }
      case "design.read":
        return this.read(project, params);
      case "design.save":
        return this.save(project, params);
      case "design.propose":
        return this.propose(project, params);
      default:
        throw new Error(`Unknown design method: ${method}`);
    }
  }

  private project(params: DesignRequest): string {
    if (Boolean(params.projectId) === Boolean(params.session)) {
      throw new Error("Select one project or session");
    }
    let id = params.projectId;
    if (!id && params.session) {
      id = this.sessions?.get(params.session);
      if (!id) {
        const row = this.db
          .prepare("select project_id from sessions where id=?")
          .get(params.session) as { project_id: string } | undefined;
        id = row?.project_id;
      }
    }
    if (!id || !this.projectExists(id)) throw new Error("Project unavailable");
    return id;
  }

  private projectExists(id: string): boolean {
    if (this.projects) return this.projects.has(id);
    return !!this.db.prepare("select id from projects where id=?").get(id);
  }

  private proposal(params: DesignRequest): number {
    if (params.proposal === undefined || !Number.isInteger(params.proposal)) {
      throw new Error("Select a proposal");
    }
    return params.proposal;
  }

  private raw(project: string): string | undefined {
    const row = this.db
      .prepare("select value from kv where key=?")
      .get(`design:${project}`) as { value: string } | undefined;
    return row?.value;
  }

  private current(project: string): Design {
    return decode(this.raw(project) ?? encode(emptyDesign()));
  }

  private read(project: string, params: DesignRequest): Design | null {
    const current = this.current(project);
    if (params.revision !== undefined) {
      if (
        params.version !== undefined ||
        !Number.isInteger(params.revision) ||
        params.revision <= 0
      ) {
        throw new Error("Invalid revision request");
      }
      if (current.version === params.revision) return current;
      const row = this.db
        .prepare(
          "select document from design_history where project=? and revision=?",
        )
        .get(project, params.revision) as { document: string } | undefined;
      if (!row) throw new Error("Design revision unavailable");
      return decode(row.document);
    }
    return params.version === current.version ? null : current;
  }

  private patch(current: Design, params: DesignRequest): Design {
    return {
      ...current,
      ...(params.html !== undefined ? { html: params.html } : {}),
      ...(params.css !== undefined ? { css: params.css } : {}),
      ...(params.purposes !== undefined
        ? { purposes: { ...params.purposes } }
        : {}),
      ...(params.strokes !== undefined ? { strokes: params.strokes } : {}),
      ...(params.components !== undefined
        ? { components: params.components }
        : {}),
    };
  }

  private save(project: string, params: DesignRequest): Design {
    if (params.version === undefined || !Number.isInteger(params.version)) {
      throw new Error("Design changed. Read the latest version before saving.");
    }
    const before = this.raw(project);
    const current = decode(before ?? encode(emptyDesign()));
    if (params.version !== current.version) {
      throw new Error("Design changed. Read the latest version before saving.");
    }
    const next = this.patch(current, params);
    validate(next);
    const encoded = encode({ ...next, version: current.version + 1 });
    if (bytes.encode(encoded).length > 1_000_000)
      throw new Error("Design exceeds 1 MB");
    const key = `design:${project}`;
    this.db.run("begin immediate");
    try {
      const changed =
        before === undefined
          ? this.db
              .prepare("insert or ignore into kv(key,value) values(?,?)")
              .run(key, encoded)
          : this.db
              .prepare("update kv set value=? where key=? and value=?")
              .run(encoded, key, before);
      if (changed.changes !== 1)
        throw new Error(
          "Design changed. Read the latest version before saving.",
        );
      if (params.proposal !== undefined) {
        this.db
          .prepare("delete from design_proposals where project=? and id=?")
          .run(project, params.proposal);
      }
      if (before !== undefined) {
        this.db
          .prepare(
            "insert into design_history(project,revision,document) values(?,?,?)",
          )
          .run(project, current.version, before);
        this.db
          .prepare("delete from design_history where project=? and revision<=?")
          .run(project, Math.max(0, current.version - 50));
      }
      this.db.run("commit");
    } catch (error) {
      this.db.run("rollback");
      throw error;
    }
    return decode(encoded);
  }

  private propose(project: string, params: DesignRequest): number {
    if (!params.session) throw new Error("Proposals require a session");
    if (params.strokes !== undefined)
      throw new Error("Proposals must preserve sketches");
    if (params.version === undefined || !Number.isInteger(params.version)) {
      throw new Error(
        "Design changed. Read the latest version before proposing.",
      );
    }
    const before = this.raw(project);
    const current = decode(before ?? encode(emptyDesign()));
    if (params.version !== current.version) {
      throw new Error(
        "Design changed. Read the latest version before proposing.",
      );
    }
    const next = this.patch(current, params);
    validate(next);
    const encoded = encode(next);
    if (bytes.encode(encoded).length > 999_990)
      throw new Error("Design exceeds 1 MB");
    if (encoded === (before ?? encode(emptyDesign())))
      throw new Error("No design changes");
    this.db.run("begin immediate");
    try {
      if (this.raw(project) !== before) {
        throw new Error(
          "Design changed. Read the latest version before proposing.",
        );
      }
      const result = this.db
        .prepare(
          "insert into design_proposals(project,session,version,document) values(?,?,?,?)",
        )
        .run(project, params.session, current.version, encoded);
      this.db
        .prepare(
          "delete from design_proposals where project=? and id not in (select id from design_proposals where project=? order by id desc limit 20)",
        )
        .run(project, project);
      this.db.run("commit");
      return Number(result.lastInsertRowid);
    } catch (error) {
      this.db.run("rollback");
      throw error;
    }
  }

  private preview(project: string, proposal: number): Design {
    const row = this.db
      .prepare("select document from design_proposals where project=? and id=?")
      .get(project, proposal) as { document: string } | undefined;
    if (!row) throw new Error("Proposal unavailable");
    return decode(row.document);
  }
}

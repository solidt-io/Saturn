import { describe, expect, it } from "bun:test";
import { parseFjList, parseFjView, parseGhList, parseGhView, rollup } from "../src/forge.ts";

describe("forge browse parsers", () => {
  it("lists GitHub pull requests with state and check rollup", () => {
    const items = parseGhList("github", "o/r", true, [
      {
        number: 61,
        title: "Forgejo issues",
        url: "https://github.com/o/r/pull/61",
        author: { login: "jdoe" },
        updatedAt: "2026-12-09T10:00:00Z",
        isDraft: false,
        headRefName: "feat/x",
        baseRefName: "main",
        additions: 412,
        deletions: 38,
        reviewDecision: "REVIEW_REQUIRED",
        isCrossRepository: false,
        labels: [{ name: "forge" }],
        state: "OPEN",
        statusCheckRollup: [
          { __typename: "CheckRun", name: "build", status: "COMPLETED", conclusion: "SUCCESS" },
          { __typename: "CheckRun", name: "e2e", status: "IN_PROGRESS", conclusion: "" },
        ],
      },
      { number: 52, title: "Handoff", url: "u", author: { login: "me" }, updatedAt: "2026-12-01T10:00:00Z", state: "MERGED", statusCheckRollup: [] },
    ]);
    expect(items).toHaveLength(2);
    expect(items[0]?.ci).toBe("pending");
    expect(items[0]?.labels).toEqual(["forge"]);
    expect(items[0]?.state).toBe("open");
    expect(items[1]?.state).toBe("merged");
    expect(items[1]?.ci).toBeNull();
  });

  it("collects GitHub reviewers, checks and comments", () => {
    const detail = parseGhView("github", "o/r", true, {
      number: 61,
      title: "T",
      url: "u",
      author: { login: "jdoe" },
      state: "OPEN",
      isDraft: false,
      body: "line one\r\nline two",
      createdAt: "2026-12-09T08:00:00Z",
      updatedAt: "2026-12-09T10:00:00Z",
      headRefName: "feat/x",
      baseRefName: "main",
      isCrossRepository: true,
      changedFiles: 9,
      labels: [],
      assignees: [{ login: "me" }],
      milestone: { title: "v0.4" },
      reviewRequests: [{ login: "magnus" }, { login: "cvl" }],
      latestReviews: [{ author: { login: "cvl" }, state: "APPROVED" }],
      statusCheckRollup: [{ __typename: "StatusContext", context: "ci/lint", state: "FAILURE" }],
      comments: [{ author: { login: "cvl" }, body: "nit", createdAt: "2026-12-09T09:00:00Z" }],
    });
    expect(detail.body).toBe("line one\nline two");
    expect(detail.fork).toBe(true);
    expect(detail.milestone).toBe("v0.4");
    expect(detail.reviewers.map((reviewer: { login: string; state: string }) => [reviewer.login, reviewer.state])).toEqual([
      ["cvl", "approved"],
      ["magnus", "requested"],
    ]);
    expect(detail.checks).toEqual([{ name: "ci/lint", state: "failure" }]);
    expect(detail.comments[0]?.author).toBe("cvl");
  });

  it("lists and views Forgejo items with merged state", () => {
    const listed = parseFjList("home", "me/notatis", true, [
      {
        number: 14,
        title: "Mail drafts",
        html_url: "h",
        user: { login: "me" },
        updated_at: "2026-12-09T10:00:00Z",
        state: "closed",
        merged: true,
        head: { ref: "feat/mail", sha: "abc", repo: { full_name: "me/notatis" } },
        base: { ref: "main" },
        labels: [{ name: "enhancement" }],
      },
      { number: 15, title: "Fork PR", state: "open", head: { ref: "x", repo: { full_name: "else/notatis" } } },
    ]);
    expect(listed[0]?.state).toBe("merged");
    expect(listed[0]?.fork).toBe(false);
    expect(listed[1]?.fork).toBe(true);
    const detail = parseFjView(
      "home",
      "me/notatis",
      { number: 14, body: "text", assignees: [{ login: "me" }], created_at: "2026-12-01T00:00:00Z" },
      {
        number: 14,
        title: "Mail drafts",
        html_url: "h",
        user: { login: "me" },
        updated_at: "2026-12-09T10:00:00Z",
        state: "closed",
        merged: true,
        head: { ref: "feat/mail", sha: "abc", repo: { full_name: "me/notatis" } },
        base: { ref: "main" },
        labels: [{ name: "enhancement" }],
      },
      [
        { user: { login: "cvl" }, state: "COMMENT" },
        { user: { login: "cvl" }, state: "APPROVED" },
      ],
      { statuses: [{ context: "test", status: "success" }] },
      [],
    );
    expect(detail.kind).toBe("pr");
    expect(detail.state).toBe("merged");
    expect(detail.reviewers).toEqual([{ login: "cvl", state: "approved" }]);
    expect(rollup(detail.checks)).toBe("success");
    expect(detail.assignees).toEqual(["me"]);
  });
});

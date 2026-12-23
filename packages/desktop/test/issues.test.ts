import { test, expect } from "bun:test";
import { issueLabels, matchingIssues, newIssue } from "@saturn/protocol/issues";
test("phone and desktop search shared tickets, respect filters and sort by priority", () => {
  const backlog = { ...newIssue(), id: 1, title: "Slow build", labels: ["CI"] };
  const urgent = { ...newIssue(1), id: 2, title: "Repair runner", body: "Build job", assignee: "Anne", priority: "urgent" as const };
  const all = [backlog, urgent];
  expect(matchingIssues(all, " BUILD ")).toEqual([urgent, backlog]);
  expect(matchingIssues(all, "sat-2", "", "@Anne", "urgent")).toEqual([urgent]);
  expect(matchingIssues(all, "", "CI", "-")).toEqual([backlog]);
  expect(matchingIssues(all, "anne", "CI")).toEqual([]);
  expect(issueLabels(" UI, CI,,  UI, ")).toEqual(["UI", "CI"]);
  expect(all[0]).toBe(backlog);
});

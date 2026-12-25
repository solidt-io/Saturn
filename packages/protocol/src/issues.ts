import type { HubIssue } from "./index.ts";

export const stages = { backlog: "Backlog", ready: "Ready", doing: "In progress", review: "Review", done: "Done" };
export const columns = Object.keys(stages) as HubIssue["stage"][];
export const priorities = ["urgent", "high", "normal", "low", "none"] as const;
export type Priority = (typeof priorities)[number];
export const priorityLabel = (p: Priority) => (p === "none" ? "No priority" : p[0].toUpperCase() + p.slice(1));
export function issueLabels(input: string) {
  return [
    ...new Set(
      input
        .split(",")
        .map((label) => label.trim())
        .filter(Boolean),
    ),
  ];
}
export function newIssue(parent?: number): HubIssue {
  return { id: 0, version: 0, title: "", body: "", labels: [], assignee: "", stage: "backlog", parent: parent ?? null, priority: "none" };
}
export function matchingIssues(issues: HubIssue[], search: string, label = "", person = "", priority = "") {
  const q = search.trim().toLowerCase();
  return issues
    .filter(
      (i) =>
        (!label || i.labels.includes(label)) &&
        (!person || (person === "-" ? !i.assignee : i.assignee === person.slice(1))) &&
        (!priority || priority === (i.priority ?? "none")) &&
        (!q || ["sat-" + i.id, i.title, i.body, i.assignee, ...i.labels].join(" ").toLowerCase().includes(q)),
    )
    .sort((a, b) => priorities.indexOf(a.priority ?? "none") - priorities.indexOf(b.priority ?? "none"));
}

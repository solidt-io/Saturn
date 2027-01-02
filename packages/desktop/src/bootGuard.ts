import { openIssue } from "./bugReport.ts";

// Captures fatal boot/module errors so Saturn never silently renders a blank black screen.
function showBootError(title: string, err: unknown): void {
  const root = document.getElementById("root");
  if (!root || root.childElementCount > 0) return;
  const detail = err instanceof Error ? err.stack || err.message : String(err);
  const box = document.createElement("div");
  box.style.cssText =
    "min-height:100vh;padding:32px;background:#0c0d0f;color:#f0f0f1;font:13px/1.5 system-ui,sans-serif;box-sizing:border-box;";
  const h = document.createElement("h1");
  h.textContent = title;
  h.style.cssText = "font-size:18px;margin:0 0 12px;color:#e5726b;";
  const pre = document.createElement("pre");
  pre.textContent = detail;
  pre.style.cssText =
    "white-space:pre-wrap;word-break:break-word;background:#16171a;border:1px solid #323438;border-radius:8px;padding:12px;font:12px/1.45 ui-monospace,monospace;overflow:auto;max-height:60vh;";
  const btn = document.createElement("button");
  btn.textContent = "Reload";
  btn.style.cssText =
    "margin-top:12px;padding:6px 14px;border-radius:7px;background:#232427;color:#f0f0f1;border:1px solid #323438;cursor:pointer;";
  btn.onclick = () => location.reload();
  const report = document.createElement("button");
  report.textContent = "Report a bug on GitHub";
  report.style.cssText = btn.style.cssText + "margin-left:8px;";
  report.onclick = () => void openIssue();
  box.append(h, pre, btn, report);
  root.replaceChildren(box);
}

window.addEventListener("error", (e) => {
  showBootError("Saturn failed to start", e.error ?? e.message);
});

window.addEventListener("unhandledrejection", (e) => {
  showBootError("Saturn encountered an unhandled startup error", e.reason);
});

export { showBootError };

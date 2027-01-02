import "./bootGuard.ts";
import "./host.ts";
import { openIssue } from "./bugReport.ts";
import "./theme.ts";
import { ErrorBoundary } from "solid-js";
import { render } from "solid-js/web";
import { App } from "./App.tsx";
import "./assets/dm-sans/dm-sans.css";
import "./styles.css";
import "./workspace.css";
import "./components/taskSpace.css";
import "./review.css";
import "./palettes.css";
import "./saturn.css";

render(
  () => (
    <ErrorBoundary
      fallback={(err, reset) => (
        <div
          style={{
            "min-height": "100vh",
            padding: "32px",
            background: "#0c0d0f",
            color: "#f0f0f1",
            font: "13px/1.5 system-ui, sans-serif",
          }}
        >
          <h1 style={{ "font-size": "18px", margin: "0 0 12px", color: "#e5726b" }}>Saturn hit a UI error</h1>
          <pre
            style={{
              "white-space": "pre-wrap",
              "word-break": "break-word",
              background: "#16171a",
              border: "1px solid #323438",
              "border-radius": "8px",
              padding: "12px",
              font: "12px/1.45 ui-monospace, monospace",
              overflow: "auto",
              "max-height": "60vh",
            }}
          >
            {err instanceof Error ? err.stack || err.message : String(err)}
          </pre>
          <div style={{ display: "flex", gap: "8px", "margin-top": "12px" }}>
            <button class="btn" onClick={reset}>
              Retry
            </button>
            <button class="btn" onClick={() => void openIssue()}>Report a bug on GitHub</button>
            <button class="btn primary" onClick={() => location.reload()}>
              Reload
            </button>
          </div>
        </div>
      )}
    >
      <App />
    </ErrorBoundary>
  ),
  document.getElementById("root")!,
);

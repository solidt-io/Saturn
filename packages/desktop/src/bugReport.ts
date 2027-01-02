import type { ChatState, Hello, Session } from "@saturn/protocol";
import type { Live } from "./phase.ts";

export const issueUrl = "https://github.com/solidt-io/Saturn/issues/new";

// This also works from the boot error screen, before application state is available.
export function openIssue() {
  if (window.saturnHost) return window.saturnHost.openExternal(issueUrl);
  const tab = window.open(issueUrl, "_blank");
  if (tab) tab.opener = null;
  else throw new Error("Popup blocked");
}

interface Snapshot {
  platform: string;
  view: string;
  connection: string;
  remote: boolean;
  hello?: Hello | null;
  session?: Session | null;
  chat?: ChatState;
  live?: Live;
  limited?: boolean;
  stale: boolean;
}

// Only emit known fields. Error messages, CLI arguments and even profile names
// can contain private information. Never serialize application state here.
export function diagnostics(s: Snapshot): string {
  const { hello, session, chat, live } = s;
  const lines = [
    "### Saturn diagnostics",
    "- Desktop: " + s.platform + (s.stale ? " (reload pending)" : ""),
    "- View: " + (s.view.startsWith("plugin:") ? "plugin" : s.view),
    "- Connection: " + (s.remote ? "remote " : "local ") + s.connection,
  ];
  if (hello) {
    const version = /^\d+\.\d+\.\d+$/.test(hello.version) ? hello.version : "unknown";
    const commit = /^[0-9a-f]{7,64}$/i.test(hello.commit ?? "") ? hello.commit!.slice(0, 12) : "unknown";
    lines.push(`- Daemon: ${version} (${commit}), protocol ${hello.protocol}`);
  }
  if (session) {
    lines.push(`- Session: ${session.view}, ${session.driver ?? "no driver"}, saved status ${session.status}`);
    if (session.view === "chat") {
      lines.push(`- Usage limited: ${!!s.limited}`);
      lines.push(live ? `- Live: busy ${live.busy}, approvals ${live.approvals.length}, background ${live.background ?? 0}` : "- Live status unavailable");
      if (chat) {
        let running = 0, failed = 0, notices = 0;
        for (const item of chat.items) {
          if (item.kind === "tool" && item.status === "running") running++;
          if (item.kind === "tool" && item.status === "error") failed++;
          if (item.kind === "notice" && item.tone === "error") notices++;
        }
        lines.push(`- Chat: ready ${chat.ready}, busy ${chat.busy}, ${running} running tools, ${failed} failed tools, ${notices} errors`);
      }
    }
  }
  return lines.join("\n");
}

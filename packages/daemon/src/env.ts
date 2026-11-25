/**
 * Variables an agent sets to tell its own children they run inside it. When saturnd itself was started from such a
 * session, its terminals and chats must not inherit them, or every agent there behaves as a child of that one.
 * Settings such as CLAUDE_CONFIG_DIR or CLAUDE_CODE_USE_BEDROCK are kept.
 */
const MARKERS = /^(CLAUDECODE|CLAUDE_CODE_(ENTRYPOINT|SESSION_ID|SESSION_ATTENDED|CHILD_.*|MESSAGING_.*|EXECPATH)|CLAUDE_PID|CLAUDE_AGENT_SDK_VERSION|CODEX_THREAD_ID|CODEX_SANDBOX.*)$/;

export function inheritedEnv(): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !MARKERS.test(k)) env[k] = v;
  return env;
}

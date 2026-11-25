//! Variables an agent sets to tell its own children they run inside it. When saturnd itself was started from such a
//! session, its terminals and chats must not inherit them, or every agent there behaves as a child of that one.
//! Settings such as CLAUDE_CONFIG_DIR or CLAUDE_CODE_USE_BEDROCK are kept.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

static MARKERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(CLAUDECODE|CLAUDE_CODE_(ENTRYPOINT|SESSION_ID|SESSION_ATTENDED|CHILD_.*|MESSAGING_.*|EXECPATH)|CLAUDE_PID|CLAUDE_AGENT_SDK_VERSION|CODEX_THREAD_ID|CODEX_SANDBOX.*)$").unwrap()
});

pub fn is_marker(k: &str) -> bool {
    MARKERS.is_match(k)
}

pub fn inherited_env() -> BTreeMap<String, String> {
    std::env::vars().filter(|(k, _)| !is_marker(k)).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn markers() {
        assert!(super::is_marker("CLAUDECODE"));
        assert!(super::is_marker("CLAUDE_CODE_ENTRYPOINT"));
        assert!(super::is_marker("CODEX_SANDBOX_NETWORK_DISABLED"));
        assert!(!super::is_marker("CLAUDE_CONFIG_DIR"));
        assert!(!super::is_marker("CLAUDE_CODE_USE_BEDROCK"));
    }
}

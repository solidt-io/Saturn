//! Declarative presentation options. There are deliberately no grants,
//! filesystem paths, server addresses or process settings in this table.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value,json};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct OptionValue {
    pub name: String,
    pub scope: String,
    pub value: Value,
    pub source: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Mapping {
    pub keys: String,
    pub id: String,
    pub scope: String,
    pub source: String,
}

pub fn schema() -> Value {
    json!([
        {"name":"keys.leader","default":"Space","allowed":"Space in navigation mode or a shortcut","scopes":["user"]},
        {"name":"keys.navigation","default":true,"allowed":"boolean","scopes":["user"]},
        {"name":"chat.font","default":14,"allowed":[10,32],"pane":"chat"},
        {"name":"chat.width","default":736,"allowed":[240,4096],"pane":"chat"},
        {"name":"editor.font","default":13,"allowed":[10,32],"pane":"editor"},
        {"name":"sidebar.font","default":13,"allowed":[10,24],"pane":"sidebar"},
        {"name":"workspace.split","default":50,"allowed":[15,85],"scopes":["user","session"]},
        {"name":"workspace.sidebar","default":true,"allowed":"boolean","scopes":["user","session"]}
    ])
}

pub fn valid_pane(s: &str) -> bool {
    matches!(s, "editor" | "chat" | "sidebar" | "terminal" | "workspace")
}

fn session(s: &str) -> bool {
    !s.is_empty() && s.len() <= 160 && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

pub(crate) fn validate(name: &str, scope: &str, value: &Value) -> Result<()> {
    let schema = schema();
    let spec = schema.as_array().unwrap().iter().find(|item| item["name"] == name)
        .ok_or_else(||anyhow::anyhow!("Unknown option {name}"))?;
    let parts: Vec<_> = scope.split(':').collect();
    let allowed = match parts.as_slice() {
        ["user"] => true,
        ["session", id] => !name.starts_with("keys.") && session(id),
        ["pane", pane] => spec["pane"] == *pane,
        ["pane", id, pane] => session(id) && spec["pane"] == *pane,
        _ => false,
    };
    ensure!(allowed, "Unsupported scope {scope:?} for {name}");
    let rule = &spec["allowed"];
    let valid = match name {
        "keys.leader" => value.as_str().is_some_and(|k| k.eq_ignore_ascii_case("space") || valid_shortcut(k) && !k.starts_with("<leader>")),
        "workspace.sidebar" | "keys.navigation" => value.is_boolean(),
        _ => value.as_i64().is_some_and(|v| rule[0].as_i64().unwrap() <= v && v <= rule[1].as_i64().unwrap()),
    };
    ensure!(valid, "Expected {rule} for option {name}");
    Ok(())
}

pub fn valid_shortcut(keys: &str) -> bool {
    if keys.len() > 64 || keys.contains(char::is_control) { return false; }
    if let Some(seq) = keys.strip_prefix("<leader>") {
        return !seq.is_empty() && seq.len() <= 8 && seq.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    }
    let lower=keys.to_ascii_lowercase();
    let mut parts = lower.split('+');
    let key=parts.next_back().unwrap_or_default();
    if key.is_empty() || key.contains(char::is_whitespace) {return false;}
    let mut mods=std::collections::BTreeSet::new();
    if !parts.all(|p| matches!(p,"alt"|"shift"|"ctrl"|"mod"|"super"|"meta"|"hyper"|"cmd") && mods.insert(p)) {
        return false;
    }
    mods.iter().any(|m| *m != "shift") || key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n|(1..=12).contains(&n))
}

/// Resolve one option without modifying the saved profile or a different window.
pub fn resolve<'a>(values: &'a [OptionValue], name: &str, session: &str, pane: &str) -> Option<&'a OptionValue> {
    values.iter().filter(|v| v.name == name).filter_map(|v| {
        let rank = if v.scope == "user" {0}
            else if v.scope.strip_prefix("session:") == Some(session) {1}
            else if v.scope.strip_prefix("pane:") == Some(pane) {2}
            else if v.scope.strip_prefix("pane:").and_then(|s|s.split_once(':')) == Some((session,pane)) {3}
            else {return None;};
        Some((rank,v))
    }).max_by_key(|(rank,_)| *rank).map(|(_,v)|v)
}

#[cfg(test)]
mod navigation_tests {
    use super::*;

    #[test]
    fn normal_mode_is_an_explicit_user_preference() {
        assert!(validate("keys.navigation","user",&json!(false)).is_ok());
        assert!(validate("keys.navigation","user",&json!("off")).is_err());
        assert!(validate("keys.navigation","session:abc",&json!(true)).is_err());
        assert!(validate("keys.leader","user",&json!("Space")).is_ok());
        assert!(validate("keys.leader","user",&json!("Ctrl+Space")).is_ok());
        assert!(validate("keys.leader","user",&json!("j")).is_err());
        assert!(!valid_shortcut("Space"));
    }
}

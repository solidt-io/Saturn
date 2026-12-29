use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use saturn_base::protocol::{CustomAction, CustomBinding, KeyConfig};
use serde_json::{Map, Value};

const MODS: [&str; 4] = ["Ctrl", "Alt", "Shift", "Meta"];

static FKEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^F([1-9]|1[0-2])$").unwrap());
static BARE_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]+$").unwrap());

/// A binding needs Ctrl, Alt or Meta, or an F-key, so it never swallows plain typing in a terminal.
pub fn valid_keys(keys: &str) -> bool {
    let mut parts: Vec<&str> = keys.split('+').collect();
    let key = parts.pop().unwrap_or("");
    if key.is_empty() || MODS.contains(&key) || parts.iter().any(|p| !MODS.contains(p)) {
        return false;
    }
    parts.iter().any(|p| *p != "Shift") || FKEY.is_match(key)
}

pub fn keys_file(dir: &Path) -> PathBuf {
    dir.join("keys.toml")
}

fn action(s: &str) -> Option<CustomAction> {
    match s {
        "command" => Some(CustomAction::Command),
        "test" => Some(CustomAction::Test),
        "shell" => Some(CustomAction::Shell),
        "prompt" => Some(CustomAction::Prompt),
        "view" => Some(CustomAction::View),
        _ => None,
    }
}

fn action_name(a: CustomAction) -> &'static str {
    match a {
        CustomAction::Command => "command",
        CustomAction::Test => "test",
        CustomAction::Shell => "shell",
        CustomAction::Prompt => "prompt",
        CustomAction::View => "view",
    }
}

/// Keeps the bindings and custom entries that are valid and drops the rest. Takes loose JSON because both keys.toml
/// and a client's keys.set may hold anything.
fn clean(
    bindings: &Map<String, Value>,
    custom: &[Value],
) -> (Vec<(String, String)>, Vec<CustomBinding>) {
    let mut b = Vec::new();
    for (id, v) in bindings {
        if let Some(v) = v.as_str().filter(|v| v.is_empty() || valid_keys(v)) {
            b.push((id.clone(), v.to_string()));
        }
    }
    let mut c = Vec::new();
    for raw in custom {
        let get = |k: &str| raw.get(k).and_then(Value::as_str);
        let Some(keys) = get("keys").filter(|k| valid_keys(k)) else {
            continue;
        };
        let (Some(action), Some(value)) = (
            get("action").and_then(action),
            get("value").filter(|v| !v.is_empty()),
        ) else {
            continue;
        };
        let label = get("label").filter(|l| !l.is_empty()).unwrap_or(value);
        c.push(CustomBinding {
            keys: keys.into(),
            label: label.into(),
            action,
            value: value.into(),
        });
    }
    (b, c)
}

/// Count recognized entries without including personal prompts, paths,
/// commands or parser diagnostics in the compatibility report.
pub(crate) fn check_for_migration(source: &str) -> Value {
    use serde_json::json;
    let Ok(keys) = source.parse::<toml::Table>() else {
        return json!({"status":"review"});
    };
    let Ok(raw) = serde_json::to_value(keys) else {return json!({"status":"review"});};
    let bindings = raw.get("bindings");
    let custom = raw.get("custom");
    let pairs = bindings.and_then(Value::as_object);
    let list = custom.and_then(Value::as_array);
    let (b,c) = clean(pairs.unwrap_or(&Map::new()), list.map_or(&[][..], Vec::as_slice));
    let valid = bindings.is_none_or(|v|v.as_object().is_some_and(|pairs|pairs.len() == b.len()))
        && custom.is_none_or(|v|v.as_array().is_some_and(|items|items.len() == c.len()));
    json!({
        "status":if valid{"shared"}else{"review"},
        "bindings":b.len(),"unbound":b.iter().filter(|(_,key)|key.is_empty()).count(),"custom":c.len()
    })
}

pub fn load_keys(dir: &Path) -> KeyConfig {
    let path = keys_file(dir);
    let shown = path.to_string_lossy().into_owned();
    let empty = |error: Option<String>| KeyConfig {
        path: shown.clone(),
        bindings: BTreeMap::new(),
        custom: vec![],
        error,
    };
    if !path.exists() {
        return empty(None);
    }
    let raw = std::fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|s| s.parse::<toml::Table>().map_err(|e| e.to_string()));
    let raw = match raw.and_then(|t| serde_json::to_value(t).map_err(|e| e.to_string())) {
        Ok(v) => v,
        Err(e) => return empty(Some(format!("{shown}: {}", e.trim()))),
    };
    let bindings = raw
        .get("bindings")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let custom = raw
        .get("custom")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let (bindings, custom) = clean(&bindings, &custom);
    KeyConfig {
        path: shown,
        bindings: bindings.into_iter().collect(),
        custom,
        error: None,
    }
}

/// `bindings` is an object of action id to keys and `custom` an array of custom bindings, as a client sends them;
/// anything else is treated as empty, and invalid entries are dropped.
pub fn save_keys(dir: &Path, bindings: &Value, custom: &Value) -> anyhow::Result<KeyConfig> {
    save_checked(dir,bindings,custom,None)
}

/// Saturn's key editor reads a complete snapshot before recording a chord.
/// Reject a stale edit from another window and preserve the original file if
/// an action is invalid. Legacy clients can still omit their base snapshot.
pub fn save_checked(dir:&Path,bindings:&Value,custom:&Value,expected:Option<&KeyConfig>)->anyhow::Result<KeyConfig>{
    use std::{fs,io::Write};
    use anyhow::{Context as _,ensure};
    fs::create_dir_all(dir)?;
    let parent=fs::File::open(dir)?;
    parent.try_lock().context("Another Saturn window is saving settings. Try again.")?;
    let path=keys_file(dir);
    let previous=match path.symlink_metadata(){
        Ok(meta)=>{ensure!(meta.is_file(),"Expected a regular keys.toml file");Some(meta)},
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>None,
        Err(e)=>return Err(e.into())
    };
    let (b, c) = clean(
        &bindings.as_object().cloned().unwrap_or_default(),
        custom.as_array().map_or(&[][..], Vec::as_slice),
    );
    if let Some(old)=expected{
        ensure!(old.error.is_none(),"Fix the invalid keys.toml before editing shortcuts");
        ensure!(bindings.as_object().is_some_and(|v|v.len()==b.len()) && custom.as_array().is_some_and(|v|v.len()==c.len()),
            "Invalid shortcut. Use Ctrl, Alt or Meta with a key, or F1 through F12.");
    }
    let text=format!(
            "# Saturn keybindings. Edit here or under Settings in the app.\n# bindings overrides built-in actions by id (\"\" unbinds one); custom adds your own.\n\n{}\n",
            stringify(&b, &c)
        );
    let mut temp=tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(text.as_bytes())?;
    if let Some(meta)=&previous{temp.as_file().set_permissions(meta.permissions())?;}
    temp.as_file().sync_all()?;
    if let Some(old)=expected {
        ensure!(&load_keys(dir)==old,"keys.toml changed in another editor. Reload the shortcuts and retry.");
    }
    if previous.is_some(){temp.persist(path)?;}else{temp.persist_noclobber(path)?;}
    parent.sync_all()?;
    Ok(load_keys(dir))
}

fn toml_str(s: &str) -> String {
    Value::from(s).to_string().replace('\x7f', "\\u007f")
}

fn toml_key(s: &str) -> String {
    if BARE_KEY.is_match(s) {
        s.into()
    } else {
        toml_str(s)
    }
}

/// Writes { bindings, custom } byte for byte as smol-toml's stringify did, in the order the client sent them, so files
/// written by the TS daemon and by this one look the same.
fn stringify(bindings: &[(String, String)], custom: &[CustomBinding]) -> String {
    let preamble = if custom.is_empty() {
        "custom = []\n"
    } else {
        ""
    };
    let entries: String = bindings
        .iter()
        .map(|(k, v)| format!("{} = {}\n", toml_key(k), toml_str(v)))
        .collect();
    let mut tables = if entries.is_empty() {
        "[bindings]".to_string()
    } else {
        format!("[bindings]\n{entries}")
    };
    let mut array = String::new();
    for x in custom {
        if !array.is_empty() {
            array.push('\n');
        }
        array.push_str("[[custom]]\n");
        for (k, v) in [
            ("keys", x.keys.as_str()),
            ("label", &x.label),
            ("action", action_name(x.action)),
            ("value", &x.value),
        ] {
            array.push_str(&format!("{k} = {}\n", toml_str(v)));
        }
    }
    if !array.is_empty() {
        tables.push('\n');
        tables.push_str(&array);
    }
    let out = if preamble.is_empty() {
        tables
    } else {
        format!("{preamble}\n{tables}")
    };
    if out.ends_with('\n') { out } else { out + "\n" }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_accepts_combos_that_cannot_swallow_plain_typing() {
        assert!(valid_keys("Ctrl+Shift+P"));
        assert!(valid_keys("Alt+R"));
        assert!(valid_keys("F5"));
        assert!(valid_keys("Shift+F5"));
        assert!(!valid_keys("Shift+A"));
        assert!(!valid_keys("A"));
        assert!(!valid_keys("Ctrl+Shift"));
        assert!(!valid_keys("Hyper+A"));
        assert!(!valid_keys(""));
        assert!(!valid_keys("F13"));
    }

    #[test]
    fn round_trips_through_keys_toml_and_drops_invalid_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let k = load_keys(tmp.path());
        assert!(k.bindings.is_empty() && k.custom.is_empty() && k.error.is_none());
        let k = save_keys(
            tmp.path(),
            &json!({ "palette": "Ctrl+K", "tab.close": "", "bad": "Q" }),
            &json!([
                { "keys": "Ctrl+Alt+G", "label": "", "action": "shell", "value": "git pull --rebase" },
                { "keys": "X", "label": "typing", "action": "shell", "value": "ls" },
                { "keys": "Alt+V", "label": "nope", "action": "explode", "value": "x" },
            ]),
        )
        .unwrap();
        assert_eq!(
            k.bindings,
            BTreeMap::from([
                ("palette".to_string(), "Ctrl+K".to_string()),
                ("tab.close".to_string(), String::new())
            ])
        );
        assert_eq!(
            k.custom,
            vec![CustomBinding {
                keys: "Ctrl+Alt+G".into(),
                label: "git pull --rebase".into(),
                action: CustomAction::Shell,
                value: "git pull --rebase".into()
            }]
        );
        assert!(
            std::fs::read_to_string(&k.path)
                .unwrap()
                .contains("\"tab.close\" = \"\"")
        );
    }

    #[test]
    fn writes_the_same_layout_as_smol_toml() {
        let c = |keys: &str, value: &str| CustomBinding {
            keys: keys.into(),
            label: "a".into(),
            action: CustomAction::View,
            value: value.into(),
        };
        let b = [
            ("palette".to_string(), "Ctrl+K".to_string()),
            ("tab.close".to_string(), String::new()),
        ];
        assert_eq!(
            stringify(
                &b,
                &[
                    c("F5", "echo \"hi\"\n\tx 'y' \\ ø \u{1}\u{7f}"),
                    c("F6", "b")
                ]
            ),
            "[bindings]\npalette = \"Ctrl+K\"\n\"tab.close\" = \"\"\n\n[[custom]]\nkeys = \"F5\"\nlabel = \"a\"\naction = \"view\"\nvalue = \"echo \\\"hi\\\"\\n\\tx 'y' \\\\ ø \\u0001\\u007f\"\n\n[[custom]]\nkeys = \"F6\"\nlabel = \"a\"\naction = \"view\"\nvalue = \"b\"\n"
        );
        assert_eq!(stringify(&[], &[]), "custom = []\n\n[bindings]\n");
        assert_eq!(
            stringify(&[], &[c("F1", "x")]),
            "[bindings]\n[[custom]]\nkeys = \"F1\"\nlabel = \"a\"\naction = \"view\"\nvalue = \"x\"\n"
        );
        let tmp = tempfile::tempdir().unwrap();
        let k = save_keys(tmp.path(), &json!({ "a b": "F1", "": "F2" }), &json!(null)).unwrap();
        assert_eq!(k.bindings.len(), 2);
        assert!(
            std::fs::read_to_string(&k.path)
                .unwrap()
                .contains("\"a b\" = \"F1\"\n\"\" = \"F2\"\n")
        );
    }

    #[test]
    fn reports_a_broken_file_instead_of_throwing() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("keys.toml"), "[bindings\n").unwrap();
        let k = load_keys(tmp.path());
        assert!(k.error.unwrap().contains("keys.toml"));
        assert!(k.custom.is_empty());
    }
}

#[test]
fn checked_save_rejects_stale_or_invalid_input_and_does_not_replace_a_symlink() -> anyhow::Result<()> {
    let dir=tempfile::tempdir()?;
    let path=dir.path();
    let empty=load_keys(path);
    let custom=serde_json::json!([]);
    let first=save_checked(path,&serde_json::json!({"view.wiki":"Ctrl+Shift+F8"}),&custom,Some(&empty))?;
    assert_eq!(first.bindings["view.wiki"],"Ctrl+Shift+F8");
    assert!(save_checked(path,&serde_json::json!({}),&custom,Some(&empty)).is_err());
    assert!(save_checked(path,&serde_json::json!({"pane.mode":"a"}),&custom,Some(&first)).is_err());
    assert_eq!(load_keys(path),first);
    #[cfg(unix)]{
        let outside=path.join("saved");
        std::fs::rename(keys_file(path),&outside)?;
        std::os::unix::fs::symlink(&outside,keys_file(path))?;
        assert!(save_checked(path,&serde_json::json!({}),&custom,Some(&first)).is_err());
        assert_eq!(load_keys(path),first);
        assert!(keys_file(path).is_symlink());
    }
    Ok(())
}

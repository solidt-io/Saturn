//! Saturn's [app] schema lives at the client boundary. Loading a sparse or
//! older config supplies defaults in memory and never rewrites another key.
use super::*;
use serde_json::Map;
use std::{cell::Cell, sync::OnceLock};

mod sounds;
mod ui;
pub(super) use ui::{general, thread};

pub(super) fn defaults() -> &'static Value {
    static DEFAULTS: OnceLock<Value> = OnceLock::new();
    DEFAULTS.get_or_init(||json!({
        "appearance":"dark","machine_icons":{},"send_key":"enter","while_busy":"queue",
        "tool_calls":"collapsed","reasoning":"collapsed","agent_cards":"shown",
        "chat_width":"comfortable","new_session":"last","default_agent":"","default_model":"",
        "default_view":"chat","confirm_archive":true,"sidebar_order":"project",
        "sound_input":false,"sound_done":false,"sync_parts":["app","keys","plugins"],
        "sync_to":[],"sync_auto":false,"snap_after":"attach","snap_delay":0,"snap_fps":30,
        "speech_language":"auto","snap_limit":5,"snap_pen":"medium","snap_color":"#ff3b30",
        "browser_links":"local","browser_home":"","browser_search":"duckduckgo","browser_zoom":100,
        "device_sdk":"",
        "terminal_engine":"auto","terminal_import_ghostty":true,"terminal_font_size":0,
        "terminal_cursor_style":"auto","terminal_external":""
    }))
}

fn valid(name: &str, value: &Value) -> bool {
    let allowed: &[&str] = match name {
        "appearance" => &["system", "light", "dark"],
        "send_key" => &["enter", "mod-enter"],
        "while_busy" => &["queue", "steer"],
        "tool_calls" | "reasoning" => &["collapsed", "expanded", "hidden"],
        "agent_cards" => &["shown", "hidden"],
        "chat_width" => &["narrow", "comfortable", "wide", "full"],
        "new_session" => &["last", "fixed"],
        "default_view" => &["chat", "terminal"],
        "sidebar_order" => &["project", "status"],
        "snap_after" => &["attach", "keep"],
        "speech_language" => &["auto", "da", "en"],
        "snap_pen" => &["thin", "medium", "thick"],
        "browser_links" => &["local", "all", "system"],
        "browser_search" => &["duckduckgo", "google", "kagi", "startpage"],
        "terminal_engine" => &["auto", "ghostty", "vt100"],
        "terminal_cursor_style" => &["auto", "block", "bar", "underline"],
        _ => {
            return match &defaults()[name] {
                Value::String(_) => value.is_string(),
                Value::Number(_) => value.is_u64(),
                Value::Bool(_) => value.is_boolean(),
                Value::Object(_) => value
                    .as_object()
                    .is_some_and(|m| m.values().all(Value::is_string)),
                Value::Array(_) => value
                    .as_array()
                    .is_some_and(|v| v.iter().all(Value::is_string)),
                _ => true,
            };
        }
    };
    value.as_str().is_some_and(|v| allowed.contains(&v))
}

fn clean(raw: &Value) -> Value {
    let mut values = defaults().clone();
    if let Some(fields) = raw.as_object() {
        for (k, v) in fields {
            if valid(k, v) {
                values[k] = v.clone();
            }
        }
    }
    values
}

/// Preserve a changed value only. A null means removal in the daemon's
/// patch API, including when a typed control returns to a shipped default.
pub(crate) fn sparse(mut patch: Value) -> Value {
    if let Some(values) = patch.as_object_mut() {
        for (key, value) in values {
            if defaults().get(key).is_some_and(|default| default == value) {
                *value = Value::Null;
            }
        }
    }
    patch
}

#[derive(Default)]
pub(super) struct Preferences {
    source: Value,
    saving: Map<String, Value>,
    queued: Map<String, Value>,
    host: Cell<Option<(bool, bool)>>,
    system_light: bool,
    sounds: sounds::Sounds,
    facts: [String; 4],
    query: TextEdit,
    picker: Option<&'static str>,
}

pub(super) fn light(s: &State) -> bool {
    match s.preference("appearance") {
        "system" => s.settings.preferences.system_light,
        "light" => true,
        _ => false,
    }
}

pub(crate) fn host(s: &State, cx: &Cx<State>) {
    let state = &s.settings.preferences;
    let now = (!cx.system_dark(), cx.window_focused());
    if state.host.replace(Some(now)) != Some(now)
        && let Some(wake) = &s.settings.layout_wake
    {
        wake();
    }
}

pub(crate) fn tick(s: &mut State, tx: &mut Tx) -> bool {
    let mut dirty = false;
    let prefs = &mut s.settings.preferences;
    let (light, focused) = prefs.host.get().unwrap_or((false, true));
    if prefs.system_light != light {
        prefs.system_light = light;
        if s.preference("appearance") == "system" {
            plugins::retheme(s);
            dirty = true;
        }
    }
    dirty | sounds::tick(s, focused, tx)
}

pub(crate) fn hello(s: &mut State, data: &Value) {
    s.settings.preferences.facts = ["machine", "version", "editor", "home"]
        .map(|k| data[k].as_str().unwrap_or_default().into());
}

fn refresh(s: &mut State) {
    let before = light(s);
    let p = &s.settings.preferences;
    let mut source = p.source.clone();
    for (name, value) in p.saving.iter().chain(&p.queued) {
        source[name] = value.clone();
    }
    let next = clean(&source);
    if s.settings.values == next {
        return;
    }
    s.settings.values = next;
    if light(s) != before {
        plugins::retheme(s);
    } else {
        s.apply_width();
    }
    crate::terminal::reconfigure(s);
}

pub(crate) fn apply(s: &mut State, data: &Value) {
    if !data.is_object() {
        return;
    }
    s.settings.generation = s.settings.generation.wrapping_add(1);
    s.settings.preferences.source = data.clone();
    refresh(s);
    environments::preferences(s, data);
}

fn flush(s: &mut State, tx: &mut Tx) {
    let ui = &mut s.settings.preferences;
    if !ui.saving.is_empty() || ui.queued.is_empty() {
        return;
    }
    ui.saving = std::mem::take(&mut ui.queued);
    let params = json!({"patch":ui.saving});
    s.request("", "app.set", params, |s, reply, tx| {
        s.settings.preferences.saving.clear();
        match reply {
            Ok(data) if data.is_object() => apply(s, &data),
            other => {
                s.settings.preferences.queued.clear();
                refresh(s);
                s.settings.error = Some(
                    other
                        .err()
                        .unwrap_or_else(|| "Invalid settings reply.".into()),
                );
                // A failed socket is ambiguous. Read back once, never replay
                // the update or copy user choices to a replacement endpoint.
                let generation = s.settings.generation;
                s.request("", "app.get", json!({}), move |s, result, _| {
                    if generation == s.settings.generation
                        && let Ok(data) = result
                    {
                        apply(s, &data);
                    }
                });
            }
        }
        flush(s, tx);
    });
    tx.request_poll();
}

pub(super) fn set(s: &mut State, patch: Value, tx: &mut Tx) {
    let Value::Object(changes) = sparse(patch) else {
        return;
    };
    if changes.is_empty() {
        return;
    }
    s.settings.error = None;
    s.settings.generation = s.settings.generation.wrapping_add(1);
    s.settings.preferences.queued.extend(changes);
    refresh(s);
    flush(s, tx);
}

pub(crate) fn patch(s: &mut State, key: &str, value: Value, tx: &mut Tx) {
    set(s, json!({(key):value}), tx);
}

pub(super) fn enter(s: &mut State) {
    let p = &mut s.settings.preferences;
    p.query.clear();
    p.picker = None;
}

#[cfg(test)]
mod tests;

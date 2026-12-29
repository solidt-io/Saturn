//! Only the theme, board layout and, on desktop, the last authenticated
//! origin. A failed connection never replaces the saved server.
use crate::Appearance;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub server: String,
    pub light: bool,
    #[serde(default)]
    pub list: bool,
}

pub(super) fn page_id(fragment: &str) -> Option<u64> {
    fragment
        .strip_prefix("page-")?
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    #[cfg(not(target_os = "android"))]
    use std::env;
    use std::{fs, path::PathBuf};
    fn path() -> Option<PathBuf> {
        #[cfg(target_os = "windows")]
        let base = PathBuf::from(env::var_os("APPDATA")?);
        #[cfg(target_os = "macos")]
        let base = PathBuf::from(env::var_os("HOME")?).join("Library/Application Support");
        #[cfg(target_os = "android")]
        let base = rune_ui::android::files_dir()?;
        #[cfg(target_os = "ios")]
        let base = PathBuf::from(env::var_os("HOME")?).join("Library/Application Support");
        #[cfg(not(any(
            target_os = "windows",
            target_os = "macos",
            target_os = "android",
            target_os = "ios"
        )))]
        let base = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| env::var_os("HOME").map(|v| PathBuf::from(v).join(".config")))?;
        base.is_absolute()
            .then(|| base.join("saturn-spaces/preferences.json"))
    }

    pub(crate) fn load() -> Preferences {
        let read = || {
            let path = path()?;
            let metadata = path.symlink_metadata().ok()?;
            if !metadata.is_file() || metadata.len() > 4096 {
                return None;
            }
            let mut value: Preferences = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
            value.server = crate::member::origin(&value.server).ok()?;
            Some(value)
        };
        read().unwrap_or_else(|| Preferences {
            server: if cfg!(any(target_os = "android", target_os = "ios")) {
                String::new()
            } else {
                "http://127.0.0.1:7490".into()
            },
            light: false,
            list: false,
        })
    }

    pub(crate) fn save(server: Option<&str>, light: bool, list: bool) {
        let Some(path) = path() else { return };
        let Some(dir) = path.parent() else { return };
        let preferences = Preferences {
            server: server.map(str::to_owned).unwrap_or_else(|| load().server),
            light,
            list,
        };
        if fs::create_dir_all(dir).is_ok()
            && let Ok(file) = tempfile::NamedTempFile::new_in(dir)
            && serde_json::to_writer(&file, &preferences).is_ok()
        {
            let _ = file.persist(path);
        }
    }

    pub(crate) fn initial_page() -> Option<u64> {
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) use native::{initial_page, load, save};

#[cfg(target_arch = "wasm32")]
fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

#[cfg(target_arch = "wasm32")]
pub(super) fn load() -> Preferences {
    Preferences {
        server: web_sys::window()
            .and_then(|win| win.location().origin().ok())
            .unwrap_or_default(),
        light: storage()
            .and_then(|store| store.get_item("spaces.theme").ok().flatten())
            .is_some_and(|theme| theme == "light"),
        list: storage()
            .and_then(|store| store.get_item("saturn.issues.view").ok().flatten())
            .is_some_and(|view| view == "list"),
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn save(_: Option<&str>, light: bool, list: bool) {
    if let Some(store) = storage() {
        let _ = store.set_item("spaces.theme", if light { "light" } else { "dark" });
        let _ = store.set_item("saturn.issues.view", if list { "list" } else { "board" });
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn initial_page() -> Option<u64> {
    page_id(
        web_sys::window()?
            .location()
            .hash()
            .ok()?
            .strip_prefix('#')?,
    )
}

pub fn palette(light: bool) -> Appearance {
    if !light {
        return Appearance::default();
    }
    Appearance {
        side: 0xf5f6fa,
        background: 0xf8f8fc,
        surface_start: 0xebebfb,
        rail_start: 0xebeafc,
        space: 0x5246be,
        accent: 0x5545ae,
        ink: 0x5c4bc0,
        code: 0xeeeff5,
        button: 0xe7e6f4,
        panel: 0xffffff,
        elevated: 0xffffff,
        text: 0x242331,
        muted: 0x545365,
        dim: 0x67677a,
        divider: 0xdadbe6,
        border: 0xcfcfdf,
        selected: 0xe1dff9,
        hover: 0xeeeeff,
        idle: 0x12724e,
        working: 0x155bb4,
        waiting: 0x8c4a0b,
        error: 0xb5143c,
        offline: 0xaa2441,
        stopped: 0x636472,
        ..Default::default()
    }
}

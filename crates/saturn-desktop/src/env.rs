use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::native::FILE_CHOOSER_SCHEMA;

/// Process-wide fixes that must be in place before GTK and WebKit start, while we are still single-threaded.
pub fn prepare() {
    // WebKitGTK's DMA-BUF renderer can't allocate buffers on NVIDIA's driver, and the window stays blank.
    if Path::new("/proc/driver/nvidia/version").exists()
        && std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none()
    {
        set("WEBKIT_DISABLE_DMABUF_RENDERER", "1".into());
    }
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| saturn_base::paths::home().join(".local/share"));
    let also: Vec<PathBuf> = [
        Some(data_home.join("glib-2.0/schemas")),
        std::env::var_os("GSETTINGS_SCHEMA_DIR").map(PathBuf::from),
    ]
    .into_iter()
    .flatten()
    .collect();
    if let Some(dirs) = with_schemas(
        std::env::var_os("XDG_DATA_DIRS"),
        &also,
        &schema_candidates(),
    ) {
        set("XDG_DATA_DIRS", dirs);
    }
}

fn set(key: &str, value: OsString) {
    // SAFETY: called first thing in main, before any other thread exists.
    unsafe { std::env::set_var(key, value) };
}

fn has_schema(dir: &Path) -> bool {
    dir.join(format!("{FILE_CHOOSER_SCHEMA}.gschema.xml"))
        .is_file()
        && dir.join("gschemas.compiled").is_file()
}

/// Places that may hold GTK's schemas when the session has none (NixOS has no /usr/share): the `share` dir
/// next to the binary, then the data dirs of the environment it was built in (`nix develop` provides them).
fn schema_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(prefix) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent()?.parent().map(Path::to_path_buf))
    {
        out.push(prefix.join("share"));
    }
    if let Some(built) = option_env!("XDG_DATA_DIRS") {
        out.extend(std::env::split_paths(built));
    }
    out
}

/// The XDG_DATA_DIRS to use, or None when GLib already finds the file chooser's schema in the current one or in
/// `also` (schema dirs it searches besides XDG_DATA_DIRS).
fn with_schemas(
    current: Option<OsString>,
    also: &[PathBuf],
    candidates: &[PathBuf],
) -> Option<OsString> {
    let current = current
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&current).collect();
    if dirs
        .iter()
        .map(|d| d.join("glib-2.0/schemas"))
        .chain(also.iter().cloned())
        .any(|d| has_schema(&d))
    {
        return None;
    }
    let found = candidates
        .iter()
        .find(|d| has_schema(&d.join("glib-2.0/schemas")))?;
    dirs.insert(0, found.clone());
    std::env::join_paths(dirs).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_a_schema_dir_only_when_missing() {
        let base = std::env::temp_dir().join(format!("saturn-schemas-{}", std::process::id()));
        let good = base.join("good");
        let schemas = good.join("glib-2.0/schemas");
        std::fs::create_dir_all(&schemas).unwrap();
        std::fs::write(
            schemas.join(format!("{FILE_CHOOSER_SCHEMA}.gschema.xml")),
            "",
        )
        .unwrap();
        std::fs::write(schemas.join("gschemas.compiled"), "").unwrap();
        let empty = base.join("empty");

        let got = with_schemas(
            Some(empty.clone().into()),
            &[],
            &[base.join("nope"), good.clone()],
        )
        .unwrap();
        assert_eq!(
            std::env::split_paths(&got).collect::<Vec<_>>(),
            vec![good.clone(), empty.clone()]
        );
        assert!(
            with_schemas(Some(good.clone().into()), &[], std::slice::from_ref(&good)).is_none()
        );
        assert!(
            with_schemas(
                Some(empty.clone().into()),
                &[schemas],
                std::slice::from_ref(&good)
            )
            .is_none()
        );
        assert!(with_schemas(Some(empty.into()), &[], &[]).is_none());
        std::fs::remove_dir_all(&base).unwrap();
    }
}

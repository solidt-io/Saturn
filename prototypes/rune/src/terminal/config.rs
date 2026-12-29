//! Terminal configuration: reads Saturn's `[terminal]` table, optionally
//! imports the user's Ghostty config (`~/.config/ghostty/config`), and lets
//! Settings `[app]` overrides take live effect without killing running PTYs.

use crate::Appearance;
use saturn_ghostty_vt::CursorStyle;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EngineKind {
    #[default]
    Auto,
    Ghostty,
    Vt100,
}

impl EngineKind {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "ghostty" | "libghostty" | "libghostty-vt" => Self::Ghostty,
            "vt100" | "builtin" => Self::Vt100,
            _ => Self::Auto,
        }
    }

    pub fn effective(self) -> Self {
        match self {
            Self::Auto => {
                if saturn_ghostty_vt::AVAILABLE {
                    Self::Ghostty
                } else {
                    Self::Vt100
                }
            }
            Self::Ghostty => {
                if saturn_ghostty_vt::AVAILABLE {
                    Self::Ghostty
                } else {
                    Self::Vt100
                }
            }
            Self::Vt100 => Self::Vt100,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalConfig {
    pub engine: EngineKind,
    pub import_ghostty: bool,
    pub ghostty_config: Option<PathBuf>,
    pub ghostty_loaded: Option<PathBuf>,
    pub font_family: Option<String>,
    pub font_size: Option<f32>,
    pub background: Option<u32>,
    pub foreground: Option<u32>,
    pub cursor_color: Option<u32>,
    pub cursor_style: Option<CursorStyle>,
    pub cursor_blink: Option<bool>,
    pub selection_background: Option<u32>,
    pub selection_foreground: Option<u32>,
    pub palette: [Option<u32>; 16],
    pub padding_x: Option<f32>,
    pub padding_y: Option<f32>,
    pub scrollback_bytes: Option<usize>,
    pub external: Option<String>,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            engine: EngineKind::Auto,
            import_ghostty: true,
            ghostty_config: None,
            ghostty_loaded: None,
            font_family: None,
            font_size: None,
            background: None,
            foreground: None,
            cursor_color: None,
            cursor_style: None,
            cursor_blink: None,
            selection_background: None,
            selection_foreground: None,
            palette: [None; 16],
            padding_x: None,
            padding_y: None,
            scrollback_bytes: None,
            external: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedStyle {
    pub fg: u32,
    pub bg: u32,
    pub cursor: u32,
    pub cursor_style: CursorStyle,
    pub cursor_blink: bool,
    pub selection_bg: u32,
    pub ansi: [u32; 16],
    pub font_size: f32,
    pub padding_x: f32,
    pub padding_y: f32,
    pub scrollback_bytes: usize,
    pub dark: bool,
}

impl TerminalConfig {
    /// Load configuration for a live desktop session:
    /// 1. `[terminal]` in `~/.config/saturn/config.toml`
    /// 2. Ghostty config (`~/.config/ghostty/config`) when `import_ghostty` is enabled
    /// 3. Saturn `[terminal]` keys take precedence over imported Ghostty values
    pub fn load_live(config_dir: &Path, import_override: Option<bool>) -> Self {
        let mut saturn = Self::default();
        if let Ok(raw) = saturn_base::config::read_raw(config_dir) {
            saturn.apply_toml_table(saturn_base::config::table(&raw, "terminal"));
        }
        let should_import = import_override.unwrap_or(saturn.import_ghostty);
        saturn.import_ghostty = should_import;
        if !should_import {
            return saturn;
        }
        let mut merged = Self::default();
        merged.import_ghostty = true;
        if let Some(path) = saturn
            .ghostty_config
            .clone()
            .or_else(default_ghostty_config_path)
            && path.is_file()
        {
            let mut visited = HashSet::new();
            merged.load_ghostty_file(&path, &mut visited);
            merged.ghostty_loaded = Some(path);
        }
        merged.overlay_from(&saturn);
        merged
    }

    pub fn with_app_overrides(
        mut self,
        engine_pref: &str,
        import_pref: bool,
        font_size_pref: u64,
        cursor_style_pref: &str,
        external_pref: &str,
    ) -> Self {
        if !engine_pref.is_empty() && engine_pref != "auto" {
            self.engine = EngineKind::parse(engine_pref);
        }
        self.import_ghostty = import_pref;
        if (8..=40).contains(&font_size_pref) {
            self.font_size = Some(font_size_pref as f32);
        }
        if let Some(style) = parse_cursor_style(cursor_style_pref) {
            self.cursor_style = Some(style);
        }
        let ext = external_pref.trim();
        if !ext.is_empty() {
            self.external = Some(ext.to_owned());
        }
        self
    }

    pub fn resolve(&self, theme: &Appearance) -> ResolvedStyle {
        let mut ansi = theme.ansi;
        for (i, slot) in self.palette.iter().enumerate() {
            if let Some(rgb) = slot {
                ansi[i] = *rgb;
            }
        }
        let bg = self.background.unwrap_or(theme.term_background);
        let fg = self.foreground.unwrap_or(theme.term_foreground);
        let cursor = self.cursor_color.unwrap_or(theme.term_cursor);
        let selection_bg = self.selection_background.unwrap_or(theme.term_selection);
        let [r, g, b] = rgb_bytes(bg);
        let dark = (u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) < 128_000;
        ResolvedStyle {
            fg,
            bg,
            cursor,
            cursor_style: self.cursor_style.unwrap_or(CursorStyle::Block),
            cursor_blink: self.cursor_blink.unwrap_or(false),
            selection_bg,
            ansi,
            font_size: self.font_size.unwrap_or(theme.code_font).clamp(8., 40.),
            padding_x: self.padding_x.unwrap_or(12.).clamp(0., 64.),
            padding_y: self.padding_y.unwrap_or(8.).clamp(0., 64.),
            scrollback_bytes: self
                .scrollback_bytes
                .unwrap_or(10_000_000)
                .clamp(64 * 1024, 128 * 1024 * 1024),
            dark,
        }
    }

    fn apply_toml_table(&mut self, t: &toml::Table) {
        if let Some(v) = t.get("engine").and_then(toml::Value::as_str) {
            self.engine = EngineKind::parse(v);
        }
        if let Some(v) = t.get("import_ghostty").and_then(toml::Value::as_bool) {
            self.import_ghostty = v;
        }
        if let Some(v) = t.get("ghostty_config").and_then(toml::Value::as_str) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                self.ghostty_config = Some(PathBuf::from(saturn_base::paths::expand_home(trimmed)));
            }
        }
        if let Some(v) = t.get("font_family").and_then(toml::Value::as_str)
            && !v.trim().is_empty()
        {
            self.font_family = Some(v.trim().to_owned());
        }
        if let Some(v) = t
            .get("font_size")
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
        {
            let f = v as f32;
            if (8.0..=40.0).contains(&f) {
                self.font_size = Some(f);
            }
        }
        if let Some(v) = t.get("background").and_then(toml::Value::as_str) {
            self.background = parse_rgb(v);
        }
        if let Some(v) = t.get("foreground").and_then(toml::Value::as_str) {
            self.foreground = parse_rgb(v);
        }
        if let Some(v) = t.get("cursor_color").and_then(toml::Value::as_str) {
            self.cursor_color = parse_rgb(v);
        }
        if let Some(v) = t.get("cursor_style").and_then(toml::Value::as_str) {
            self.cursor_style = parse_cursor_style(v);
        }
        if let Some(v) = t.get("cursor_blink").and_then(toml::Value::as_bool) {
            self.cursor_blink = Some(v);
        }
        if let Some(v) = t.get("selection_background").and_then(toml::Value::as_str) {
            self.selection_background = parse_rgb(v);
        }
        if let Some(v) = t.get("selection_foreground").and_then(toml::Value::as_str) {
            self.selection_foreground = parse_rgb(v);
        }
        if let Some(arr) = t.get("palette").and_then(toml::Value::as_array) {
            for (i, item) in arr.iter().take(16).enumerate() {
                if let Some(s) = item.as_str() {
                    if let Some((idx, rgb)) = parse_palette(s) {
                        if usize::from(idx) < 16 {
                            self.palette[usize::from(idx)] = Some(rgb);
                        }
                    } else if let Some(rgb) = parse_rgb(s) {
                        self.palette[i] = Some(rgb);
                    }
                }
            }
        }
        if let Some(v) = t
            .get("padding_x")
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
        {
            self.padding_x = Some((v as f32).clamp(0., 64.));
        }
        if let Some(v) = t
            .get("padding_y")
            .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
        {
            self.padding_y = Some((v as f32).clamp(0., 64.));
        }
        if let Some(v) = t.get("scrollback").and_then(toml::Value::as_integer)
            && v > 0
        {
            self.scrollback_bytes = Some(v as usize);
        }
        if let Some(v) = t.get("external").and_then(toml::Value::as_str)
            && !v.trim().is_empty()
        {
            self.external = Some(v.trim().to_owned());
        }
    }

    fn overlay_from(&mut self, other: &Self) {
        if other.engine != EngineKind::Auto {
            self.engine = other.engine;
        }
        self.import_ghostty = other.import_ghostty;
        if other.ghostty_config.is_some() {
            self.ghostty_config = other.ghostty_config.clone();
        }
        if other.font_family.is_some() {
            self.font_family = other.font_family.clone();
        }
        if other.font_size.is_some() {
            self.font_size = other.font_size;
        }
        if other.background.is_some() {
            self.background = other.background;
        }
        if other.foreground.is_some() {
            self.foreground = other.foreground;
        }
        if other.cursor_color.is_some() {
            self.cursor_color = other.cursor_color;
        }
        if other.cursor_style.is_some() {
            self.cursor_style = other.cursor_style;
        }
        if other.cursor_blink.is_some() {
            self.cursor_blink = other.cursor_blink;
        }
        if other.selection_background.is_some() {
            self.selection_background = other.selection_background;
        }
        if other.selection_foreground.is_some() {
            self.selection_foreground = other.selection_foreground;
        }
        for i in 0..16 {
            if other.palette[i].is_some() {
                self.palette[i] = other.palette[i];
            }
        }
        if other.padding_x.is_some() {
            self.padding_x = other.padding_x;
        }
        if other.padding_y.is_some() {
            self.padding_y = other.padding_y;
        }
        if other.scrollback_bytes.is_some() {
            self.scrollback_bytes = other.scrollback_bytes;
        }
        if other.external.is_some() {
            self.external = other.external.clone();
        }
    }

    fn load_ghostty_file(&mut self, path: &Path, visited: &mut HashSet<PathBuf>) {
        let Ok(canon) = path.canonicalize() else {
            return;
        };
        if visited.len() >= 8 || !visited.insert(canon.clone()) {
            return;
        }
        let Ok(text) = std::fs::read_to_string(&canon) else {
            return;
        };
        let parent = canon.parent().unwrap_or_else(|| Path::new("."));
        self.parse_ghostty_text(&text, Some(parent), visited);
    }

    #[cfg(test)]
    pub fn parse_ghostty_str(&mut self, text: &str) {
        let mut visited = HashSet::new();
        self.parse_ghostty_text(text, None, &mut visited);
    }

    fn parse_ghostty_text(
        &mut self,
        text: &str,
        base_dir: Option<&Path>,
        visited: &mut HashSet<PathBuf>,
    ) {
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((raw_key, raw_val)) = line.split_once('=') else {
                continue;
            };
            let key = raw_key.trim();
            let val = unquote(raw_val.trim());
            match key {
                "config-file" => {
                    if let Some(dir) = base_dir {
                        let clean = val.strip_prefix('?').unwrap_or(val).trim();
                        if !clean.is_empty() {
                            let target = if clean.starts_with('/') || clean.starts_with('~') {
                                PathBuf::from(saturn_base::paths::expand_home(clean))
                            } else {
                                dir.join(clean)
                            };
                            self.load_ghostty_file(&target, visited);
                        }
                    }
                }
                "font-family" if !val.is_empty() => {
                    self.font_family = Some(val.to_owned());
                }
                "font-size" => {
                    if let Ok(sz) = val.parse::<f32>()
                        && (8.0..=40.0).contains(&sz)
                    {
                        self.font_size = Some(sz);
                    }
                }
                "background" => {
                    if let Some(rgb) = parse_rgb(val) {
                        self.background = Some(rgb);
                    }
                }
                "foreground" => {
                    if let Some(rgb) = parse_rgb(val) {
                        self.foreground = Some(rgb);
                    }
                }
                "cursor-color" => {
                    if let Some(rgb) = parse_rgb(val) {
                        self.cursor_color = Some(rgb);
                    }
                }
                "cursor-style" => {
                    if let Some(style) = parse_cursor_style(val) {
                        self.cursor_style = Some(style);
                    }
                }
                "cursor-style-blink" => {
                    if let Ok(b) = val.parse::<bool>() {
                        self.cursor_blink = Some(b);
                    }
                }
                "selection-background" => {
                    if let Some(rgb) = parse_rgb(val) {
                        self.selection_background = Some(rgb);
                    }
                }
                "selection-foreground" => {
                    if let Some(rgb) = parse_rgb(val) {
                        self.selection_foreground = Some(rgb);
                    }
                }
                "palette" => {
                    if let Some((idx, rgb)) = parse_palette(val)
                        && usize::from(idx) < 16
                    {
                        self.palette[usize::from(idx)] = Some(rgb);
                    }
                }
                "window-padding-x" => {
                    if let Some(first) = val.split(',').next()
                        && let Ok(px) = first.trim().parse::<f32>()
                    {
                        self.padding_x = Some(px.clamp(0., 64.));
                    }
                }
                "window-padding-y" => {
                    if let Some(first) = val.split(',').next()
                        && let Ok(px) = first.trim().parse::<f32>()
                    {
                        self.padding_y = Some(px.clamp(0., 64.));
                    }
                }
                "scrollback-limit" => {
                    if let Ok(bytes) = val.parse::<usize>()
                        && bytes > 0
                    {
                        self.scrollback_bytes = Some(bytes);
                    }
                }
                _ => {}
            }
        }
    }
}

pub fn default_ghostty_config_path() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(xdg).join("ghostty/config");
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        let unix = PathBuf::from(&home).join(".config/ghostty/config");
        if unix.is_file() {
            return Some(unix);
        }
        #[cfg(target_os = "macos")]
        {
            let mac = PathBuf::from(&home)
                .join("Library/Application Support/com.mitchellh.ghostty/config");
            if mac.is_file() {
                return Some(mac);
            }
        }
    }
    None
}

pub fn rgb_bytes(color: u32) -> [u8; 3] {
    [
        ((color >> 16) & 0xff) as u8,
        ((color >> 8) & 0xff) as u8,
        (color & 0xff) as u8,
    ]
}

pub fn bytes_rgb([r, g, b]: [u8; 3]) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}

fn parse_rgb(s: &str) -> Option<u32> {
    saturn_ghostty_vt::parse_color(s).map(bytes_rgb)
}

fn parse_palette(s: &str) -> Option<(u8, u32)> {
    saturn_ghostty_vt::parse_palette_entry(s).map(|(i, rgb)| (i, bytes_rgb(rgb)))
}

fn parse_cursor_style(s: &str) -> Option<CursorStyle> {
    match s.trim().to_ascii_lowercase().as_str() {
        "block" => Some(CursorStyle::Block),
        "bar" | "beam" => Some(CursorStyle::Bar),
        "underline" => Some(CursorStyle::Underline),
        "block_hollow" | "hollow" => Some(CursorStyle::Hollow),
        _ => None,
    }
}

fn unquote(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

/// Launch the user's configured external terminal (or auto-detect Ghostty /
/// Kitty / Alacritty / WezTerm / Foot) in `cwd`.
pub fn launch_external(command_template: Option<&str>, cwd: &str, session_id: &str) -> Result<String, String> {
    let dir = Path::new(cwd);
    if !dir.is_dir() {
        return Err(format!("Working directory does not exist: {cwd}"));
    }
    if let Some(tpl) = command_template.map(str::trim).filter(|s| !s.is_empty()) {
        let argv = split_args(tpl);
        let (program, rest) = argv
            .split_first()
            .ok_or_else(|| "External terminal command is empty.".to_owned())?;
        let args: Vec<String> = rest
            .iter()
            .map(|a| a.replace("{cwd}", cwd).replace("{session}", session_id))
            .collect();
        spawn_detached(program, &args, dir)?;
        return Ok(format!("Opened {program}"));
    }

    let candidates: &[(&str, &[&str])] = &[
        ("ghostty", &[]),
        ("kitty", &[]),
        ("alacritty", &[]),
        ("wezterm", &["start", "--cwd", cwd]),
        ("foot", &[]),
        ("konsole", &[]),
        ("gnome-terminal", &[]),
        ("xterm", &[]),
    ];
    for &(program, extra) in candidates {
        if find_on_path(program) {
            let args: Vec<String> = extra.iter().map(|s| (*s).to_owned()).collect();
            spawn_detached(program, &args, dir)?;
            return Ok(format!("Opened {program}"));
        }
    }
    Err("No external terminal found on PATH. Set one in Settings → Terminal.".into())
}

fn spawn_detached(program: &str, args: &[String], cwd: &Path) -> Result<(), String> {
    use std::process::{Command, Stdio};
    Command::new(program)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not launch {program}: {e}"))
}

fn find_on_path(bin: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| dir.join(bin).is_file())
}

fn split_args(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_ghostty_config_and_lets_saturn_override() {
        let mut cfg = TerminalConfig::default();
        cfg.parse_ghostty_str(
            r#"
            # Magnus' Ghostty config
            font-family = JetBrainsMono Nerd Font
            font-size = 16
            background = 1c2128
            foreground = e8e6e3
            cursor-color = 7ec8c8
            cursor-style = bar
            cursor-style-blink = true
            palette = 0=22272e
            palette = 1=#f47067
            selection-background = 2c3640
            window-padding-x = 6
            window-padding-y = 8
            scrollback-limit = 10000000
            "#,
        );
        assert_eq!(cfg.font_family.as_deref(), Some("JetBrainsMono Nerd Font"));
        assert_eq!(cfg.font_size, Some(16.));
        assert_eq!(cfg.background, Some(0x1c2128));
        assert_eq!(cfg.foreground, Some(0xe8e6e3));
        assert_eq!(cfg.cursor_color, Some(0x7ec8c8));
        assert_eq!(cfg.cursor_style, Some(CursorStyle::Bar));
        assert_eq!(cfg.cursor_blink, Some(true));
        assert_eq!(cfg.palette[0], Some(0x22272e));
        assert_eq!(cfg.palette[1], Some(0xf47067));
        assert_eq!(cfg.selection_background, Some(0x2c3640));
        assert_eq!(cfg.padding_x, Some(6.));
        assert_eq!(cfg.padding_y, Some(8.));
        assert_eq!(cfg.scrollback_bytes, Some(10_000_000));

        let mut saturn = TerminalConfig::default();
        let raw: toml::Table = r#"
            font_size = 14
            cursor_style = "underline"
            external = "kitty --directory {cwd}"
        "#
        .parse()
        .unwrap();
        saturn.apply_toml_table(&raw);
        cfg.overlay_from(&saturn);
        assert_eq!(cfg.font_size, Some(14.));
        assert_eq!(cfg.cursor_style, Some(CursorStyle::Underline));
        assert_eq!(cfg.background, Some(0x1c2128));
        assert_eq!(cfg.external.as_deref(), Some("kitty --directory {cwd}"));
    }

    #[test]
    fn splits_external_command_with_quotes() {
        assert_eq!(
            split_args("ghostty --title=\"Saturn Shell\" --working-directory={cwd}"),
            vec!["ghostty", "--title=Saturn Shell", "--working-directory={cwd}"]
        );
    }
}

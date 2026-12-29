//! Import the literal colour tokens of a Saturn theme. No selectors are
//! evaluated against the native tree and no external resources are loaded.
use crate::{
    Appearance,
    appearance::{ANSI_NAMES, LIGHT_ANSI},
};
use rune_ui::Color;
use std::collections::BTreeMap;

fn literal(value: &str) -> Option<(u32, f32)> {
    if let Some(hex) = value.strip_prefix('#') {
        if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let n = u32::from_str_radix(hex, 16).ok()?;
        return match hex.len() {
            3 | 4 => {
                let long: String = hex.chars().flat_map(|c| [c, c]).collect();
                literal(&format!("#{long}"))
            }
            6 => Some((n, 1.)),
            8 => Some((n >> 8, (n & 255) as f32 / 255.)),
            _ => None,
        };
    }
    let (function, args) = value.strip_suffix(')')?.split_once('(')?;
    let mut args = args.split(',').map(str::trim);
    let mut channel = || args.next()?.parse::<u8>().ok();
    let rgb = u32::from_be_bytes([0, channel()?, channel()?, channel()?]);
    let alpha = match function {
        "rgb" => 1.,
        "rgba" => args.next()?.parse::<f32>().ok()?,
        _ => return None,
    };
    (args.next().is_none() && (0.0..=1.0).contains(&alpha)).then_some((rgb, alpha))
}

// Accept only top-level root declarations. Braces and semicolons in strings,
// comments or nested rule sets must not introduce additional declarations.
fn tokens(css: &str, light: bool) -> Option<BTreeMap<&'static str, (u32, f32)>> {
    const KEYS: &[&str] = &[
        "win",
        "content",
        "side",
        "term",
        "elev",
        "elev-2",
        "btn",
        "sep",
        "sep-2",
        "hover",
        "text",
        "sec",
        "ter",
        "green",
        "red",
        "orange",
        "acc",
        "term-foreground",
        "term-cursor",
        "term-selection-background",
    ];
    let mut root = BTreeMap::new();
    let mut overrides = BTreeMap::new();
    let mut light_rule = None;
    let mut depth = 0usize;
    let mut parentheses = 0usize;
    let mut part = String::new();
    let mut chars = css.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.next_if_eq(&'*').is_some() => {
                while chars.next()? != '*' || chars.next_if_eq(&'/').is_none() {}
                part.push(' ');
            }
            '"' | '\'' => {
                part.push(c);
                loop {
                    let ch = chars.next()?;
                    part.push(ch);
                    if ch == c {
                        break;
                    }
                    if ch == '\\' {
                        part.push(chars.next()?);
                    }
                }
            }
            '\\' => {
                part.push(c);
                part.push(chars.next()?);
            }
            '(' => {
                parentheses += 1;
                part.push(c);
            }
            ')' => {
                parentheses = parentheses.checked_sub(1)?;
                part.push(c);
            }
            _ if parentheses > 0 => part.push(c),
            '{' => {
                if depth == 0 {
                    light_rule = match part.trim() {
                        ":root" => Some(false),
                        ":root[data-theme=\"light\"]"
                        | ":root[data-theme='light']"
                        | ":root[data-theme=light]"
                            if light =>
                        {
                            Some(true)
                        }
                        _ => None,
                    };
                }
                depth += 1;
                part.clear();
            }
            ';' | '}' => {
                if depth == 1
                    && let Some(specific) = light_rule
                    && let Some((key, value)) = part.split_once(':')
                    && let Some(name) = key.trim().strip_prefix("--")
                    && let Some(&key) = KEYS.iter().chain(&ANSI_NAMES).find(|&&k| k == name)
                    && let Some(color) = literal(value.trim())
                {
                    let map = if specific { &mut overrides } else { &mut root };
                    map.insert(key, color);
                }
                if c == '}' {
                    depth = depth.checked_sub(1)?;
                }
                part.clear();
            }
            _ => part.push(c),
        }
    }
    root.append(&mut overrides);
    (depth == 0 && parentheses == 0 && !root.is_empty()).then_some(root)
}

fn mix(bg: u32, fg: u32, alpha: f32) -> u32 {
    let mut channels = bg.to_be_bytes();
    for (a, b) in channels.iter_mut().zip(fg.to_be_bytes()) {
        *a = (*a as f32 + (b as f32 - *a as f32) * alpha).round() as u8;
    }
    u32::from_be_bytes(channels)
}

fn contrast(a: u32, b: u32) -> f32 {
    let [a, b] = [a, b].map(|rgb| Color::srgb(rgb).luminance() + 0.05);
    a.max(b) / a.min(b)
}

/// Default light palette from Saturn's desktop theme. The same token
/// importer preserves explicit Rune layout colors and typography.
pub(super) fn light(base:&Appearance)->Option<Appearance> {
    apply(base,":root {
        --win:#fbfbfc;--side:#eeeef0;--content:#ffffff;--elev:#ffffff;--elev-2:#f3f3f5;
        --text:#1d1d1f;--sec:rgba(60,60,67,0.64);--ter:rgba(60,60,67,0.36);
        --sep:rgba(0,0,0,0.09);--sep-2:rgba(0,0,0,0.15);--hover:rgba(0,0,0,0.04);
        --term:#fdfdfd;--btn:#ffffff;--green:#28b446;--red:#ff3b30;--orange:#ff9500;--acc:#1463c6
    }",true)
}

pub(super) fn apply(base: &Appearance, css: &str, light: bool) -> Option<Appearance> {
    let vars = tokens(css, light)?;
    let get = |name: &str, bg: u32, fallback: u32| {
        vars.get(name)
            .map_or(fallback, |&(fg, alpha)| mix(bg, fg, alpha))
    };
    // Default ui.rn repeats the stock colours. Preserve individual custom
    // colours and all script-provided labels and measurements across reloads.
    let stock = Appearance::default();
    let mut t = base.clone();
    macro_rules! set {
        ($field:ident, $color:expr) => {
            if base.$field == stock.$field {
                t.$field = $color;
            }
        };
    }
    let window = get("win", t.background, t.background);
    set!(background, get("content", window, window));
    let bg = t.background;
    let window = if vars.contains_key("win") { window } else { bg };
    let foreground = if contrast(t.text, bg) >= 4.5 {
        t.text
    } else if contrast(0, bg) > contrast(0xffffff, bg) {
        0
    } else {
        0xffffff
    };
    set!(text, get("text", bg, foreground));
    let fg = t.text;
    let surface = vars.contains_key("content") || vars.contains_key("win");
    let color = |name, existing, derived| get(name, bg, if surface { derived } else { existing });
    let tone = |name, existing, opacity| color(name, existing, mix(bg, fg, opacity));
    set!(side, color("side", t.side, window));
    set!(code, color("term", t.code, bg));
    set!(elevated, tone("elev", t.elevated, 0.05));
    set!(panel, tone("elev-2", t.panel, 0.09));
    set!(button, color("btn", t.button, t.panel));
    set!(border, tone("sep-2", t.border, 0.16));
    set!(divider, tone("sep", t.divider, 0.10));
    set!(hover, tone("hover", t.hover, 0.07));
    if [bg, t.side, t.panel, t.elevated, t.code]
        .iter()
        .any(|&c| contrast(fg, c) < 4.5)
    {
        return None;
    }

    // Secondary colours in desktop themes are often translucent. Keep small
    // labels legible over both the sidebar and the conversation background.
    let readable = |color, minimum| {
        (0..10)
            .map(|i| mix(color, fg, i as f32 / 10.))
            .find(|&c| contrast(c, bg).min(contrast(c, t.side)) >= minimum)
            .unwrap_or(fg)
    };
    set!(muted, readable(tone("sec", t.muted, 0.72), 4.5));
    set!(dim, readable(tone("ter", t.dim, 0.55), 3.2));
    set!(stopped, t.dim);
    set!(idle, readable(get("green", bg, t.idle), 3.5));
    set!(waiting, readable(get("orange", bg, t.waiting), 3.5));
    if surface || vars.contains_key("red") {
        set!(error, readable(get("red", bg, t.error), 3.5));
        set!(offline, t.error);
        set!(error_panel, mix(bg, t.error, 0.18));
    }
    if surface || vars.contains_key("acc") {
        let accent = get("acc", bg, t.ink);
        set!(ink, accent);
        set!(space, readable(accent, 3.0));
        set!(accent, readable(accent, 4.5));
        set!(working, t.accent);
        set!(surface_start, mix(window, accent, 0.08));
        set!(rail_start, mix(t.side, accent, 0.14));
        set!(selected, mix(t.side, accent, 0.26));
        set!(bubble, mix(bg, accent, 0.20));
        set!(offer, mix(bg, accent, 0.15));
    }
    if surface {
        set!(active_caption, mix(t.side, t.ink, 0.1));
        set!(active_button, mix(t.button, t.ink, 0.23));
    }

    let terminal = color("term", t.term_background, bg);
    set!(term_background, terminal);
    let terminal = t.term_background;
    set!(term_foreground, get("term-foreground", terminal, fg));
    if contrast(t.term_foreground, terminal) < 4.5 {
        set!(
            term_foreground,
            if contrast(0, terminal) > contrast(0xffffff, terminal) {
                0
            } else {
                0xffffff
            }
        );
    }
    set!(term_cursor, get("term-cursor", terminal, t.working));
    set!(
        term_selection,
        get("term-selection-background", terminal, t.working)
    );
    for (index, key) in ANSI_NAMES.iter().enumerate() {
        if base.ansi[index] == stock.ansi[index] {
            let fallback = if Color::srgb(terminal).luminance() > 0.45 {
                LIGHT_ANSI[index]
            } else {
                stock.ansi[index]
            };
            t.ansi[index] = get(key, terminal, fallback);
        }
    }
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    const NORD: &str = include_str!("../../../../crates/saturn-tools/plugins/nord/style.css");
    const PAPER: &str = include_str!("../../../../crates/saturn-tools/plugins/paper/style.css");

    #[test]
    fn stock_palettes_keep_text_legible_in_both_modes() {
        for (css, light, bg, ink) in [
            (NORD, false, 0x2e3440, 0x5e81ac),
            (NORD, true, 0xf4f6f9, 0x5e81ac),
            (PAPER, false, 0x1a1815, 0xc8743a),
            (PAPER, true, 0xfbf8f1, 0xb0581e),
        ] {
            let t = apply(&Appearance::default(), css, light).unwrap();
            assert_eq!((t.background, t.ink), (bg, ink));
            for color in [t.text, t.muted, t.accent] {
                assert!(contrast(color, bg) >= 4.5);
                assert!(contrast(color, t.side) >= 4.5);
            }
        }
    }

    #[test]
    fn terminal_uses_theme_ansi_tokens_and_keeps_user_colours() {
        let base = Appearance::default();
        let dark = apply(&base, NORD, false).unwrap();
        assert_eq!(
            (dark.term_background, dark.term_foreground),
            (0x2b303b, 0xd8dee9)
        );
        assert_eq!((dark.ansi[1], dark.ansi[15]), (0xbf616a, 0xeceff4));
        let light = apply(&base, PAPER, true).unwrap();
        assert_eq!(light.ansi, LIGHT_ANSI);
        let custom = base
            .with_overrides(
                BTreeMap::from([("term_red".into(), 0xba0004)]),
                BTreeMap::new(),
                BTreeMap::new(),
            )
            .unwrap();
        assert_eq!(apply(&custom, NORD, true).unwrap().ansi[1], 0xba0004);
        assert_eq!(apply(&custom, PAPER, true).unwrap().ansi[1], 0xba0004);
    }

    #[test]
    fn rune_customizations_take_precedence() {
        let base = Appearance {
            accent: 0x9fe5ca,
            panel: 0x172221,
            split: 43.,
            brand: "User".into(),
            ..Default::default()
        };
        let t = apply(&base, NORD, false).unwrap();
        assert_eq!((t.accent, t.panel), (base.accent, base.panel));
        assert_eq!((t.split, t.brand), (base.split, base.brand));
        assert_eq!(t.side, 0x3b4252);
        assert_eq!(t.divider, mix(t.background, 0xd8dee9, 0.1));
    }

    #[test]
    fn accepts_only_known_root_colours_and_honours_specificity() {
        let css = r#"
          /* :root { --content: #fff } */
          :root[data-theme='light'] { --acc: rgb(68, 34, 17) }
          :root { --acc: #abc; --sep: #fff8; --hover: rgba(255,255,255,.5) }
          .md { color: red; content: "}; :root { --acc:#fff }"; }
          @media print { :root { --acc: #000 } }
        "#;
        let base = Appearance::default();
        let dark = apply(&base, css, false).unwrap();
        assert_eq!(dark.ink, 0xaabbcc);
        assert_eq!(dark.divider, mix(base.background, 0xffffff, 8. / 15.));
        assert_eq!(dark.hover, mix(base.background, 0xffffff, 0.5));
        assert_eq!(dark.panel, base.panel);
        assert_eq!(apply(&base, css, true).unwrap().ink, 0x442211);
    }

    #[test]
    fn partial_light_palette_derives_legible_surfaces() {
        let t = apply(&Appearance::default(), ":root { --content: #fff }", false).unwrap();
        for bg in [
            t.background,
            t.panel,
            t.elevated,
            t.side,
            t.code,
            t.rail_start,
            t.surface_start,
        ] {
            assert!(contrast(t.text, bg) >= 4.5);
        }
    }

    #[test]
    fn no_partial_palette_from_invalid_or_unsupported_css() {
        for css in [
            "",
            ":root { --other: #fff }",
            ":root { --other: url(data:abc;--acc:#abc;) }",
            ":root { --side:#fff; }",
            "body { --acc: #fff }",
            ":root { --acc: var(--color) }",
            ":root { --acc: rgb(200, 300, 10) }",
            ":root { --acc: rgba(0,0,0,NaN) }",
            ":root { --acc: #000 } /*",
            ":root { --acc: #000;",
            ":root { --text: #111; --content: #111 }",
        ] {
            assert!(apply(&Appearance::default(), css, false).is_none(), "{css}");
        }
    }
}

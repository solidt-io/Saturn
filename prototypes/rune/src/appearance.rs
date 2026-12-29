//! Presentation values that the workspace accepts from ui.rn.

use std::collections::BTreeMap;

pub const ANSI_NAMES: [&str; 16] = [
    "term-black",
    "term-red",
    "term-green",
    "term-yellow",
    "term-blue",
    "term-magenta",
    "term-cyan",
    "term-white",
    "term-bright-black",
    "term-bright-red",
    "term-bright-green",
    "term-bright-yellow",
    "term-bright-blue",
    "term-bright-magenta",
    "term-bright-cyan",
    "term-bright-white",
];

pub const LIGHT_ANSI: [u32; 16] = [
    0x1d1d1f, 0xd70015, 0x248a3d, 0xa05a00, 0x0040dd, 0x8944ab, 0x0071a4, 0x8e8e93, 0x636366,
    0xff3b30, 0x28b446, 0xc77c02, 0x007aff, 0xaf52de, 0x0a84c2, 0xaeaeb2,
];

const DARK_ANSI: [u32; 16] = [
    0x292d33, 0xff8598, 0x63deb0, 0xf5d686, 0x86b9ff, 0xda8fff, 0x70d7ff, 0xdce1e8, 0x9099a5,
    0xff8a84, 0x6de58a, 0xffe45c, 0x7abaff, 0xe5b0ff, 0x9ae4ff, 0xf3f5f7,
];

macro_rules! appearance {
    (colors { $($color:ident = $rgb:literal,)* }
     sizes { $($size:ident = $px:literal in $min:literal..=$max:literal,)* }
     labels { $($label:ident = $text:literal,)* }) => {
        #[derive(Clone, Debug, PartialEq)]
        pub struct Appearance {
            pub ansi: [u32;16],
            $(pub $color: u32,)*
            $(pub $size: f32,)*
            $(pub $label: String,)*
        }

        impl Default for Appearance {
            fn default() -> Self {
                Self {
                    ansi: DARK_ANSI,
                    $($color: $rgb,)*
                    $($size: $px as f32,)*
                    $($label: $text.into(),)*
                }
            }
        }

        impl Appearance {
            pub fn with_overrides(
                self,
                colors: BTreeMap<String, u32>,
                sizes: BTreeMap<String, u32>,
                labels: BTreeMap<String, String>,
            ) -> Result<Self, String> {
                let mut theme = self;
                for (key, value) in colors {
                    match key.as_str() {
                        $(stringify!($color) => theme.$color = value,)*
                        _ => {
                            let name = key.replace('_', "-");
                            let index = ANSI_NAMES.iter().position(|k| *k == name)
                                .ok_or_else(|| format!("Unknown color '{key}'"))?;
                            theme.ansi[index] = value;
                        }
                    }
                }
                for (key, value) in sizes {
                    match key.as_str() {
                        $(stringify!($size) => {
                            if !($min..=$max).contains(&value) {
                                return Err(format!("Expected {key} to be {}–{} px", $min, $max));
                            }
                            theme.$size = value as f32;
                        },)*
                        _ => return Err(format!("Unknown size '{key}'")),
                    }
                }
                for (key, value) in labels {
                    match key.as_str() {
                        $(stringify!($label) => theme.$label = value.into(),)*
                        _ => return Err(format!("Unknown label '{key}'")),
                    }
                }
                Ok(theme)
            }
        }
    };
}

appearance! {
    colors {
        space = 0x9a8bfa,
        accent = 0xb8aff9,
        side = 0x0b0c0e,
        surface_start = 0x1c1c28,
        rail_start = 0x232236,
        ink = 0x8a7ae2,
        button = 0x22252a,
        elevated = 0x181a1d,
        background = 0x101113,
        panel = 0x20212a,
        text = 0xf3f5f7,
        muted = 0xb7bdc6,
        dim = 0x9099a5,
        border = 0x383a40,
        divider = 0x2a2b31,
        selected = 0x3d3b58,
        hover = 0x282834,
        bubble = 0x303046,
        code = 0x0b0c0e,
        active_caption = 0x151721,
        active_button = 0x292d33,
        term_background = 0x0e0f11,
        term_foreground = 0xf3f5f7,
        term_cursor = 0x69adff,
        term_selection = 0x69adff,
        idle = 0x63deb0,
        working = 0x69adff,
        waiting = 0xffb678,
        stopped = 0x9099a5,
        offline = 0xff8598,
        error = 0xff8598,
        error_panel = 0x5a2020,
        offer = 0x24304a,
    }
    sizes {
        titlebar_height = 48 in 32..=100,
        tabs_height = 41 in 30..=100,
        caption_height = 31 in 20..=70,
        split = 50 in 10..=90,
        code_font = 13 in 8..=40,
        chat_font = 14 in 8..=40,
        sidebar_font = 13 in 8..=40,
        small_font = 12 in 8..=36,
        meta_font = 11 in 8..=32,
        message_width = 736 in 120..=4096,
        bubble_width = 568 in 120..=4096,
        bubble_radius = 14 in 0..=64,
        message_x = 20 in 0..=96,
        message_y = 14 in 0..=96,
        input_radius = 14 in 0..=64,
        composer_padding = 16 in 0..=96,
        sidebar_padding = 10 in 0..=64,
        thread_padding = 6 in 0..=40,
        thread_radius = 9 in 0..=40,
        status_dot = 7 in 1..=24,
    }
    labels {
        brand = "Saturn",
        new_thread = "New thread",
        main_chat = "Main chat",
        editor = "Editor",
        search = "Search",
        projects = "Projects",
        placeholder = "Message codex · @ files, $ skills, / commands",
        plugins = "Plugins",
        no_threads = "No threads",
        choose_thread = "Choose a thread on the left.",
        empty_chat = "No messages yet.",
        loading = "Loading the conversation…",
        thinking = "Thinking…",
        thought = "Thought",
        busy = "Working…",
        awaiting = "Waiting for you",
    }
}

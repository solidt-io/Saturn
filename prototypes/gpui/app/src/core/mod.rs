//! The views Saturn comes with. Users see them as one plugin, Core, and can turn off each part of it.

mod chat;
mod layout;
mod sidebar;

use saturn_sdk::{CHAT, LAYOUT, SIDEBAR, gpui_plug::Plugin};

pub static CORE: Plugin = Plugin {
    name: "Core",
    about: "Comes with Saturn",
    parts: &[LAYOUT.fill(layout::make), SIDEBAR.fill(sidebar::make), CHAT.fill(chat::make)],
};

//! What Saturn and its plugins share: gpui, the components, the sessions and the slots a plugin may fill.

pub mod chat;
pub mod store;

pub use gpui;
pub use gpui_base;
pub use gpui_component;
pub use gpui_platform;
pub use gpui_plug;
pub use saturn_base::protocol;
pub use serde_json;

use gpui::{Entity, actions};
use gpui_plug::{Slot, SlotView};
use store::Store;

actions!(
    saturn,
    [
        /// Opens or closes the list of plugins, which belongs to the app and cannot be replaced.
        ShowPlugins
    ]
);

/// The layout places the other slots, whichever view fills them. A slot that is off has no view, and the layout should
/// leave no gap for it.
#[derive(Clone)]
pub struct Parts {
    pub store: Entity<Store>,
    pub sidebar: Entity<SlotView<Entity<Store>>>,
    pub chat: Entity<SlotView<Entity<Store>>>,
}

pub static LAYOUT: Slot<Parts> = Slot::new("layout").title("Layout").required();
pub static SIDEBAR: Slot<Entity<Store>> = Slot::new("sidebar").title("Sidebar");
pub static CHAT: Slot<Entity<Store>> = Slot::new("chat").title("Chat");

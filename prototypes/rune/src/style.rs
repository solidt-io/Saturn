//! Stock Rune UI primitives for desktop controls.
mod common;
use crate::State;
pub use common::*;
use rune_ui::{El, Tx, row};

pub fn button(
    key: impl Into<String>,
    description: impl Into<String>,
    action: impl Into<String>,
) -> El {
    let action = action.into();
    row()
        .key(key.into())
        .label(description.into())
        .role("button")
        .focusable(true)
        .center()
        .radius(20.)
        .h(29.)
        .hover(c(0x8b8b9b).alpha(0.16))
        .on_press(move |s: &mut State, tx: &mut Tx| s.dispatch(&action, tx))
}

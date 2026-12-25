//! Saturn's own chat as a plugin, to measure what being a plugin costs.

#[path = "../../../app/src/core/chat.rs"]
mod chat;

saturn_sdk::gpui_plug::export! { saturn_sdk::CHAT => chat::make }

//! Shared, data-only project designs and an inert Rune UI preview.
//! No platform web view, daemon internals or remote execution.
#![forbid(unsafe_code)]
mod document;
mod ink;
mod preview;
pub use ink::sketch;

pub use document::{Conflict, Difference, Document, Proposal, Stroke};
pub use preview::Preview;

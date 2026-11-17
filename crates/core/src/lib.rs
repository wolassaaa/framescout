//! FrameScout core. Source photos are read-only everywhere in this crate.

pub mod bursts;
pub mod derive;
pub mod formats;
pub mod library;
pub mod meta;
pub mod scan;

pub use derive::DerivedKind;
pub use library::{Library, MarkUpdate, Photo, Shoot, COLORS};

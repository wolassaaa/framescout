//! FrameScout core. Photos are read-only everywhere in this crate. The one
//! step that changes a photo folder is [`finish`], after the user confirms:
//! it writes XMP sidecars and moves rejected photos to the Recycle Bin. A
//! card import ([`ingest`]) only adds new files and never replaces one; the
//! card itself is only read.

pub mod afpoints;
pub mod analyze;
pub mod bursts;
pub mod derive;
pub mod dupes;
pub mod export;
pub mod finish;
pub mod formats;
pub mod holding;
pub mod ingest;
pub mod library;
pub mod meta;
#[cfg(windows)]
pub mod nvjpeg;
pub mod recycle;
pub mod scan;
#[cfg(windows)]
mod wic;
pub mod xmp;

pub use derive::DerivedKind;
pub use export::{ExportPlan, ExportProgress, ExportReport};
pub use finish::{Destination, FinishOptions, FinishPlan, FinishReport, FinishSummary, UndoReport};
pub use holding::{Held, HoldingFolder};
pub use ingest::{Card, CopyPlan, CopyProgress, CopyReport};
pub use library::{Library, MarkUpdate, Photo, Shoot, SubjectJob, COLORS};
pub use recycle::{RecycleBin, SystemBin};
pub use xmp::LabelNames;

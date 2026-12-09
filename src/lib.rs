//! Undone: keeps every saved version of the files in protected folders and
//! can put any earlier state back. History is append-only: an undo is itself
//! recorded, so nothing that was once saved is ever lost.

pub mod agents;
pub mod ai;
pub mod analyze;
pub mod engine;
pub mod mcp;
pub mod model;
pub mod ontask;
pub mod startup;
pub mod store;
pub mod tui;
pub mod update;
pub mod watch;
pub mod web;

pub use engine::{
    Asked, Counts, DiffItem, Error, History, MarkOutcome, PointInfo, Result, Status, UndoReport,
    UndoThat,
};
pub use model::{Change, ChangeKind, Config, Entry, Guard, Point, PointKind, Root, State, Updates};

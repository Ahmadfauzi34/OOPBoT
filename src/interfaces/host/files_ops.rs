//! Tahap 2 file-manager operations: trash/restore/purge and move/copy.
//!
//! Unlike rename (which refuses a symlink), these move the link itself and
//! never follow it: a folder holding a symlink out of the root trashes,
//! moves, copies, and purges without touching the link's target. Every
//! source is resolved lexically under the canonical root with its parent
//! canonicalized inside the root, so an intermediate symlink out of the
//! root is refused while the entry itself may be a link. Overwrite is
//! refused atomically where the platform allows (renameat2
//! RENAME_NOREPLACE via `rename_noreplace`, `create_new` for copies).

//! Split by operation family (perawatan P3, pure move): shared helpers in
//! `common`, then trash, transfer, editor write, chunk transfer, and
//! search. This module stays the dispatch surface `browse_files` and the
//! tests call (`super::files_ops::*`); the re-exports below keep every
//! name exactly where it was.

mod chunk;
mod common;
mod search;
mod transfer;
mod trash;
mod write;

pub(super) use chunk::{read_chunk, upload_chunk};
pub(super) use search::{search, search_with_limits, SearchLimits};
pub(super) use transfer::transfer;
pub(super) use trash::{purge, restore, trash, trash_list};
pub(super) use write::write_file;

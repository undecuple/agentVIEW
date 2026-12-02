//! Manual review labels for drafts (the removed Pre-PR review page). No command reads or writes them any more; the table is still
//! created on open and every stored label is kept as it is.
use super::{db, Result};
use rusqlite::Transaction;

pub(super) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    db(tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS manual_reviews (
           path TEXT PRIMARY KEY, sha256 TEXT NOT NULL, checks TEXT NOT NULL,
           reviewed_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now')));"))
}

//! Human confirmation of an agent's Operation (plan 0.4, C2a): the limits
//! the schema of migration 0018 shares with the executor, and the sweep
//! of what the retention lets go.
//!
//! A confirmation lives [`CONFIRM_TTL`] while pending and is kept
//! [`CONFIRMATION_RETENTION`] after it was created; the database refuses
//! (AP012) any other DELETE. The counts of the hourly ceilings are kept as
//! long. [`sweep_confirmations`] deletes, as the shredder, what is past it.

use std::time::Duration;

use aprumo::id::RootId;
use tokio_postgres::Client;

use crate::{Error, begin_root, uuid_text};

/// How long a confirmation waits for a person (design §4.1). The same
/// value is the CHECK `expires_at = created_at + interval '24 hours'` of
/// migration 0018; a test checks they agree.
pub const CONFIRM_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// How long a confirmation, its views and the hourly counts are kept
/// after they were created (design §4.1). The same value is the DELETE
/// rule of AP012 in migration 0018; a test checks they agree.
pub const CONFIRMATION_RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Most rows [`sweep_confirmations`] deletes per transaction (each one
/// stays well under the 5 s limit of the app's roles).
pub const CONFIRMATION_SWEEP_BATCH: usize = 500;

/// Deletes, as the shredder, the confirmations of `root` older than
/// [`CONFIRMATION_RETENTION`] that are no longer live (their views go with
/// them) and the hourly count windows as old, in transactions of at most
/// [`CONFIRMATION_SWEEP_BATCH`] rows each. Returns how many confirmations
/// and windows it deleted.
///
/// # Errors
/// [`Error`] when the database fails or refuses; what earlier batches
/// deleted stays deleted.
pub async fn sweep_confirmations(shredder: &mut Client, root: RootId) -> Result<u64, Error> {
    let retention = f64::from(u32::try_from(CONFIRMATION_RETENTION.as_secs()).unwrap_or(u32::MAX));
    let batch = i64::try_from(CONFIRMATION_SWEEP_BATCH).unwrap_or(i64::MAX);
    let root_text = uuid_text(root.raw());
    let mut deleted = 0;
    loop {
        let tx = begin_root(shredder, root).await?;
        let gone = tx
            .execute(
                "DELETE FROM aprumo.confirmations
                 WHERE root = $1::text::uuid
                   AND id IN (SELECT id FROM aprumo.confirmations
                              WHERE root = $1::text::uuid
                                AND created_at < now() - make_interval(secs => $2::float8)
                                AND NOT (state = 'pending' AND expires_at > now())
                              ORDER BY created_at
                              LIMIT $3::int8)",
                &[&root_text, &retention, &batch],
            )
            .await?;
        tx.commit().await?;
        deleted += gone;
        if gone < u64::try_from(batch).unwrap_or(u64::MAX) {
            break;
        }
    }
    loop {
        let tx = begin_root(shredder, root).await?;
        let gone = tx
            .execute(
                "DELETE FROM aprumo.confirmation_counts
                 WHERE root = $1::text::uuid
                   AND (behalf, window_start) IN (
                       SELECT behalf, window_start FROM aprumo.confirmation_counts
                       WHERE root = $1::text::uuid
                         AND window_start < now() - make_interval(secs => $2::float8)
                       ORDER BY window_start
                       LIMIT $3::int8)",
                &[&root_text, &retention, &batch],
            )
            .await?;
        tx.commit().await?;
        deleted += gone;
        if gone < u64::try_from(batch).unwrap_or(u64::MAX) {
            break;
        }
    }
    Ok(deleted)
}

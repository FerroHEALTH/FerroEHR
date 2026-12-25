// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One dump into a location, and one load of an archive, at a time.
//!
//! The work goes on when its client leaves, so an operator who lost the
//! answer may ask for it again while it runs. A lock on a file at the
//! location refuses the second one, from any replica that shares the file
//! system, and the operating system lifts it when the work ends in whatever
//! way. No openEHR spec governs the archive: our own design.

use std::fs::{File, TryLockError};
use std::path::Path;

use super::file_not_writable;
use crate::error::ServiceError;

/// The file a dump holds locked at its location while it runs.
const DUMP_LOCK: &str = ".dump.lock";

/// Holds `dir` for one dump, for as long as the returned file is open.
///
/// # Errors
/// The `409` of a location another dump is writing to, and
/// `file_not_writable`.
pub(super) fn hold_location(dir: &Path) -> Result<File, ServiceError> {
    std::fs::create_dir_all(dir).map_err(|e| file_not_writable(dir, &e))?;
    let path = dir.join(DUMP_LOCK);
    let file = File::create(&path).map_err(|e| file_not_writable(&path, &e))?;
    lock(&path, &file, "a dump into this location is still running")?;
    Ok(file)
}

/// Removes the lock file of the finished dump into `dir`; one that stays is
/// logged, and holds up no later dump.
pub(super) fn leave_location(dir: &Path, held: File) {
    let path = dir.join(DUMP_LOCK);
    if let Err(error) = std::fs::remove_file(&path) {
        tracing::warn!(path = %path.display(), %error, "the lock file of a finished dump stays");
    }
    drop(held);
}

/// Holds the archive at `path` for one load, for as long as the returned file
/// is open.
///
/// # Errors
/// The `409` of an archive another load is reading, and `file_not_writable`.
pub(super) fn hold_archive(path: &Path) -> Result<File, ServiceError> {
    let file = File::open(path).map_err(|e| file_not_writable(path, &e))?;
    lock(path, &file, "a load of this archive is still running")?;
    Ok(file)
}

/// Locks `file`, or answers the conflict `held`.
fn lock(path: &Path, file: &File, held: &'static str) -> Result<(), ServiceError> {
    match file.try_lock() {
        Ok(()) => Ok(()),
        Err(TryLockError::WouldBlock) => Err(ServiceError::conflict(held)),
        // NOTE: std File::try_lock, a file system without locks reports it here; the work is
        // allowed there, and the log says that nothing keeps a second one out.
        Err(TryLockError::Error(error)) => {
            tracing::warn!(path = %path.display(), %error, "the archive's file system takes no lock");
            Ok(())
        }
    }
}

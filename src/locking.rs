// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! Process locks for a catalogue's complete read/modify/write operation.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use crate::errors::{Error, Result};
use crate::pyerr;

/// Holds the OS lock on `<data>/.lamp.lock` until dropped. The file stays in
/// place: unlinking it would let another process lock a different inode.
/// The operating system releases the lock after a crash.
/// ponytail: writers share one lock per data directory. Seller-level locks
/// would also need a coordinated manifest writer if concurrent runs are needed.
pub struct CatalogueLock {
    file: File,
}

impl CatalogueLock {
    pub fn acquire(data_dir: &Path) -> Result<CatalogueLock> {
        let root = pyerr::resolve(data_dir);
        pyerr::mkdir_parents(&root).map_err(Error::Os)?;
        let path = root.join(".lamp.lock");
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(&path)
            .map_err(|e| Error::Os(pyerr::os_error(&e, pyerr::Call::Open, &path)))?;
        let busy = || {
            Error::Busy(format!(
                "catalogue is already in use: {}",
                pyerr::path_str(&root)
            ))
        };
        if cfg!(windows) {
            prepare_lock_byte(&mut file, &path)?;
        }
        file.try_lock().map_err(|e| lock_error(e, busy(), &path))?;
        Ok(CatalogueLock { file })
    }
}

// msvcrt.locking needs a byte to lock. A failure here is a file error.
fn prepare_lock_byte(file: &mut File, path: &Path) -> Result<()> {
    let error = |e| Error::Os(pyerr::os_error(&e, pyerr::Call::Os, path));
    if file.seek(SeekFrom::End(0)).map_err(error)? == 0 {
        file.write_all(b"\0").map_err(error)?;
        file.flush().map_err(error)?;
    }
    Ok(())
}

/// `busy` when another process holds the lock, else the system's own error:
/// a file system without locks would read as a catalogue forever in use.
fn lock_error(error: TryLockError, busy: Error, path: &Path) -> Error {
    match error {
        TryLockError::WouldBlock => busy,
        TryLockError::Error(e) => Error::Os(pyerr::os_error(&e, pyerr::Call::Os, path)),
    }
}

impl Drop for CatalogueLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_byte_write_failure_is_a_file_error() {
        let temp = tempfile::NamedTempFile::new().unwrap();
        let path = temp.path();
        let mut read_only = File::open(path).unwrap();
        assert!(matches!(
            prepare_lock_byte(&mut read_only, path),
            Err(Error::Os(_))
        ));
        let mut file = File::options().append(true).open(path).unwrap();
        prepare_lock_byte(&mut file, path).unwrap();
        prepare_lock_byte(&mut read_only, path).unwrap();
        assert_eq!(file.metadata().unwrap().len(), 1);
    }

    #[test]
    fn only_a_held_lock_reads_as_a_catalogue_in_use() {
        let path = Path::new(".lamp.lock");
        let error = |e| lock_error(e, Error::Busy("in use".into()), path);
        assert!(matches!(error(TryLockError::WouldBlock), Error::Busy(_)));
        let unsupported = std::io::Error::from(std::io::ErrorKind::Unsupported);
        assert!(matches!(
            error(TryLockError::Error(unsupported)),
            Error::Os(_)
        ));
    }
}

//! Secure chunked file transfer with `path_guard` sanitization and `Permission::FileTransfer` gating.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use zeropulse_core::path_guard::{sanitize_relative_path, PathError};
use zeropulse_core::{FileTransferMessage, Permission, PermissionError, SessionPermissions};

pub const FILE_CHUNK_SIZE: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum FileTransferError {
    #[error("permission error: {0}")]
    Permission(#[from] PermissionError),

    #[error("unsafe relative path rejected: {0}")]
    InvalidPath(#[from] PathError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Splits a local file into `FileTransferMessage` chunks and returns `(chunks, sha256_hex)`.
pub fn prepare_outgoing_file(
    permissions: SessionPermissions,
    transfer_id: u64,
    relative_path: &str,
    source_path: &Path,
) -> Result<(Vec<FileTransferMessage>, [u8; 32]), FileTransferError> {
    permissions.require(Permission::FileTransfer)?;
    let _ = sanitize_relative_path(relative_path)?;

    let mut file = File::open(source_path)?;
    let mut hasher = Sha256::new();
    let mut chunks = Vec::new();
    let mut offset: u64 = 0;
    let mut buf = vec![0u8; FILE_CHUNK_SIZE];

    loop {
        let read_bytes = file.read(&mut buf)?;
        if read_bytes == 0 {
            if chunks.is_empty() {
                chunks.push(FileTransferMessage {
                    transfer_id,
                    relative_path: relative_path.to_owned(),
                    offset: 0,
                    data: Vec::new(),
                    is_last: true,
                });
            } else if let Some(last) = chunks.last_mut() {
                last.is_last = true;
            }
            break;
        }
        let slice = &buf[..read_bytes];
        hasher.update(slice);
        chunks.push(FileTransferMessage {
            transfer_id,
            relative_path: relative_path.to_owned(),
            offset,
            data: slice.to_vec(),
            is_last: false,
        });
        offset += read_bytes as u64;
    }

    let digest: [u8; 32] = hasher.finalize().into();
    Ok((chunks, digest))
}

/// Receives file chunks into `destination_root`, validating every path via `sanitize_relative_path`.
pub struct FileTransferReceiver {
    destination_root: PathBuf,
    completed: HashMap<u64, PathBuf>,
}

impl FileTransferReceiver {
    pub fn new(destination_root: PathBuf) -> Self {
        Self {
            destination_root,
            completed: HashMap::new(),
        }
    }

    /// Handles an incoming `FileTransferMessage`, returning `Some(path)` when `is_last` completes the file.
    pub fn receive_chunk(
        &mut self,
        permissions: SessionPermissions,
        msg: &FileTransferMessage,
    ) -> Result<Option<PathBuf>, FileTransferError> {
        permissions.require(Permission::FileTransfer)?;
        let safe_rel = sanitize_relative_path(&msg.relative_path)?;
        let target_path = self.destination_root.join(&safe_rel);

        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent)?;
        }

        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(msg.offset == 0)
            .open(&target_path)?;
        file.seek(SeekFrom::Start(msg.offset))?;
        file.write_all(&msg.data)?;
        file.flush()?;

        if msg.is_last {
            self.completed.insert(msg.transfer_id, target_path.clone());
            Ok(Some(target_path))
        } else {
            Ok(None)
        }
    }
}

/// Computes the SHA-256 digest of a file on disk.
pub fn file_sha256(path: &Path) -> Result<[u8; 32], std::io::Error> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

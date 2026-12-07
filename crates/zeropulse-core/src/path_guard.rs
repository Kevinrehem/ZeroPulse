//! Strict relative path sanitization for file-transfer operations.
//!
//! Blocks path traversal (`..`), drive prefixes (`C:\`), UNC paths (`\\server\share`),
//! NTFS Alternate Data Streams (`:`), Windows reserved device names, and invalid characters
//! before any filesystem I/O occurs.

use std::path::PathBuf;

use thiserror::Error;

const RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Errors returned when validating an untrusted relative file path.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PathError {
    #[error("path cannot be empty")]
    EmptyPath,

    #[error("path traversal component ('..') is forbidden")]
    TraversalAttempt,

    #[error("absolute paths and drive prefixes are forbidden")]
    AbsoluteOrDrivePrefix,

    #[error("UNC network paths are forbidden")]
    UncPath,

    #[error("NTFS alternate data streams or colon characters are forbidden")]
    AlternateDataStream,

    #[error("invalid character in path segment: {0:?}")]
    InvalidChar(char),

    #[error("reserved Windows device name: {0}")]
    ReservedDeviceName(String),

    #[error("path segment cannot end with a space or dot")]
    TrailingDotOrSpace,
}

/// Validates and normalizes an untrusted relative path into a safe `PathBuf`.
pub fn sanitize_relative_path(raw: &str) -> Result<PathBuf, PathError> {
    if raw.is_empty() {
        return Err(PathError::EmptyPath);
    }

    if raw.starts_with("\\\\") || raw.starts_with("//") {
        return Err(PathError::UncPath);
    }

    if raw.starts_with('\\') || raw.starts_with('/') {
        return Err(PathError::AbsoluteOrDrivePrefix);
    }

    if raw.contains(':') {
        // Blocks both drive prefixes (`C:\foo`) and NTFS ADS (`foo:stream::$DATA`).
        return Err(if raw.as_bytes().get(1) == Some(&b':') {
            PathError::AbsoluteOrDrivePrefix
        } else {
            PathError::AlternateDataStream
        });
    }

    let mut normalized = PathBuf::new();
    for segment in raw.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            return Err(PathError::InvalidChar('/'));
        }
        if segment == ".." {
            return Err(PathError::TraversalAttempt);
        }

        if segment.ends_with(' ') || segment.ends_with('.') {
            return Err(PathError::TrailingDotOrSpace);
        }

        for ch in segment.chars() {
            if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                return Err(PathError::InvalidChar(ch));
            }
        }

        let stem = segment.split('.').next().unwrap_or(segment);
        let upper = stem.to_ascii_uppercase();
        if RESERVED_NAMES.contains(&upper.as_str()) {
            return Err(PathError::ReservedDeviceName(segment.to_owned()));
        }

        normalized.push(segment);
    }

    if normalized.as_os_str().is_empty() {
        return Err(PathError::EmptyPath);
    }

    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    // TP-03: Sanitização de caminho relativo válido
    #[test]
    fn tp03_valid_relative_paths_accepted() {
        let p1 = sanitize_relative_path("pasta/arquivo.txt").expect("valid path");
        assert_eq!(p1, PathBuf::from("pasta").join("arquivo.txt"));

        let p2 = sanitize_relative_path("Relatórios 2026/captura_tela_01.png")
            .expect("unicode and spaces should be accepted");
        assert_eq!(
            p2,
            PathBuf::from("Relatórios 2026").join("captura_tela_01.png")
        );
    }

    // TE-03: Path traversal, drive prefix, UNC e NTFS ADS
    #[test]
    fn te03_malicious_paths_rejected() {
        assert_eq!(
            sanitize_relative_path("../../Windows/System32/cmd.exe"),
            Err(PathError::TraversalAttempt)
        );
        assert_eq!(
            sanitize_relative_path(r"C:\Windows\System32\cmd.exe"),
            Err(PathError::AbsoluteOrDrivePrefix)
        );
        assert_eq!(
            sanitize_relative_path(r"\\server\share\payload.exe"),
            Err(PathError::UncPath)
        );
        assert_eq!(
            sanitize_relative_path("foo:stream::$DATA"),
            Err(PathError::AlternateDataStream)
        );
        assert_eq!(
            sanitize_relative_path("CON.txt"),
            Err(PathError::ReservedDeviceName("CON.txt".to_owned()))
        );
    }
}

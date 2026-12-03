//! 上書きしない移動（A-03）。sorter 本体と sd_meta_cleanup が共有する。
//!
//! ハードリンクで原子的な no-replace 移動を行い、使えない場合は `create_new` で
//! 排他作成してからコピーする。既存ファイルは決して切り詰めない。

use std::fs;
use std::path::Path;

/// 転送の結果。`DestinationExists` は dest を変更していない（既存ファイルを守る）。
#[derive(Debug, Eq, PartialEq)]
pub enum Transfer {
    Done,
    DestinationExists,
    /// dest への転送は完了したが、元ファイルを削除できなかった（REQ-TRN-02）。
    SourceRemains(String),
}

// Hard links provide an atomic no-replace move on the same filesystem. If unavailable,
// create_new reserves the destination before copying; never truncate an existing file.
pub fn transfer_no_replace(source: &Path, dest: &Path, copy: bool) -> Result<Transfer, String> {
    let metadata = fs::symlink_metadata(source).map_err(|e| format!("Source metadata failed: {}", e))?;
    if !metadata.file_type().is_file() {
        return Err("Source is not a regular file".to_string());
    }
    if !copy {
        match fs::hard_link(source, dest) {
            Ok(()) => {
                return match fs::remove_file(source) {
                    Ok(()) => Ok(Transfer::Done),
                    Err(e) => Ok(Transfer::SourceRemains(format!(
                        "Source removal failed after linking: {}",
                        e
                    ))),
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return Ok(Transfer::DestinationExists)
            }
            Err(_) => {} // Cross-device or unsupported: use an exclusive copy.
        }
    }
    let mut input = fs::File::open(source).map_err(|e| format!("Open source failed: {}", e))?;
    let mut output = match fs::OpenOptions::new().write(true).create_new(true).open(dest) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Ok(Transfer::DestinationExists)
        }
        Err(e) => return Err(format!("Create destination failed: {}", e)),
    };
    if let Err(e) = std::io::copy(&mut input, &mut output) {
        drop(output);
        return match fs::remove_file(dest) {
            Ok(()) => Err(format!("Copy failed: {}", e)),
            Err(cleanup) => Err(format!("Copy failed: {}; cannot remove incomplete destination: {}", e, cleanup)),
        };
    }
    drop(output);
    if !copy {
        return match fs::remove_file(source) {
            Ok(()) => Ok(Transfer::Done),
            Err(e) => Ok(Transfer::SourceRemains(format!(
                "Source removal failed after copying: {}",
                e
            ))),
        };
    }
    Ok(Transfer::Done)
}

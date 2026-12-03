//! リンク／ジャンクションの判定と更新時刻のスタンプ（FR-TGT-06・FR-SCN-03・FR-MOV-02）。

use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Windows の `FILE_ATTRIBUTE_REPARSE_POINT`。
#[cfg_attr(not(windows), allow(dead_code))]
pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

#[cfg(windows)]
fn has_reparse_attribute(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FR-TGT-06: `is_symlink()` だけではジャンクションを取りこぼし得るため属性で判定する。
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn has_reparse_attribute(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

/// リンクを辿らない属性（`symlink_metadata`）でリンク／リパースポイントかを判定する。
/// `fs::metadata` はリンク先の情報を返すため代用できない。
pub fn metadata_is_reparse(metadata: &fs::Metadata) -> bool {
    has_reparse_attribute(metadata)
}

/// `symlink_metadata` でリンク／リパースポイントかを判定する。
/// 属性取得自体の失敗は呼び出し側でフォルダ単位エラーとして扱う。
pub fn is_reparse_point(path: &Path) -> std::io::Result<bool> {
    let metadata = fs::symlink_metadata(path)?;
    Ok(metadata_is_reparse(&metadata))
}

/// 相 1 スナップショットに記録するサイズと更新時刻（FR-MOV-02 の移動直前再検証で使う）。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileStamp {
    pub size: u64,
    pub modified: Option<(u64, u32)>,
}

impl FileStamp {
    /// サイズ・更新時刻の取得に失敗した場合はファイル単位エラーにする（§7.2 相 1）。
    pub fn from_metadata(metadata: &fs::Metadata) -> std::io::Result<Self> {
        let modified = metadata.modified()?;
        Ok(FileStamp {
            size: metadata.len(),
            modified: system_time_parts(modified),
        })
    }

    /// 移動直前の再検証（FR-MOV-02）。スナップショットと一致するか。
    /// Phase 2 の移動実装で使う（Phase 1 では単体テストのみ）。
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn matches(&self, metadata: &fs::Metadata) -> bool {
        let current = FileStamp {
            size: metadata.len(),
            modified: metadata.modified().ok().and_then(system_time_parts),
        };
        *self == current
    }
}

fn system_time_parts(time: SystemTime) -> Option<(u64, u32)> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|elapsed| (elapsed.as_secs(), elapsed.subsec_nanos()))
}

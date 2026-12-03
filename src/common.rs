//! 両バイナリで共有する小さな定義（対応拡張子）。

use std::path::Path;

/// 仕分け／戻しの対象拡張子（A-06、FR-SCN-02）。大小文字は区別しない。
pub const SUPPORTED_IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "avif"];

/// 対象拡張子を持つパスか。拡張子の無いパスは対象外。
pub fn is_supported_image_path(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        let extension = extension.to_string_lossy();
        SUPPORTED_IMAGE_EXTENSIONS
            .iter()
            .any(|supported| extension.eq_ignore_ascii_case(supported))
    })
}

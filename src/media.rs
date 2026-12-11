//! 仕分け対象の種別（画像・動画・音声）とフォルダ名の派生。
//!
//! sorter 本体だけが使う。`common.rs` は sd_meta_cleanup との共有面なので触らない
//! （cleanup の対象拡張子・分類結果を現行のまま固定するため）。

use std::path::Path;

use fast_meta::Format;

/// 仕分け先の種別。種別は拡張子ではなく実形式（`ScanOutcome.format`）で決める。
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum MediaKind {
    Image,
    Video,
    Audio,
}

impl MediaKind {
    /// フォルダ名の派生に使うサフィックス。画像は既定名をそのまま使う。
    pub fn suffix(self) -> Option<&'static str> {
        match self {
            MediaKind::Image => None,
            MediaKind::Video => Some("_video"),
            MediaKind::Audio => Some("_audio"),
        }
    }

    pub fn all() -> [MediaKind; 3] {
        [MediaKind::Image, MediaKind::Video, MediaKind::Audio]
    }
}

/// sorter 本体が扱う拡張子（画像の現行 5 種＋動画・音声・GIF）。
/// 大小文字は区別しない。cleanup 側の `common::SUPPORTED_IMAGE_EXTENSIONS` とは別管理。
pub const SUPPORTED_MEDIA_EXTENSIONS: &[&str] = &[
    // 画像（現行）
    "png", "jpg", "jpeg", "webp", "avif",
    // 動画・音声・GIF（追加）
    "gif", "mp4", "mov", "m4v", "mkv", "webm", "m4a", "flac", "ogg", "opus", "mp3", "wav", "aiff",
    "aif",
];

/// 拡張子が対象か（大小文字を区別しない）。
pub fn is_supported_media_path(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        let extension = extension.to_string_lossy();
        SUPPORTED_MEDIA_EXTENSIONS
            .iter()
            .any(|supported| extension.eq_ignore_ascii_case(supported))
    })
}

/// 実形式から種別を決める。AVIF は fast_meta v3 が Mp4 として返すため、
/// 拡張子 .avif かつ Mp4 のときだけ画像として扱う（ユーザー決定）。
pub fn kind_of_format(format: Format, path: &Path) -> MediaKind {
    if format == Format::Mp4 && is_avif_path(path) {
        return MediaKind::Image;
    }
    match format {
        Format::Png | Format::Jpeg | Format::Webp | Format::Gif => MediaKind::Image,
        Format::Mp4 | Format::Mov | Format::Mkv | Format::Webm => MediaKind::Video,
        Format::M4a | Format::Flac | Format::Mp3 | Format::Opus | Format::Vorbis | Format::Wav
        | Format::Aiff => MediaKind::Audio,
    }
}

fn is_avif_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.to_string_lossy().eq_ignore_ascii_case("avif"))
}

/// 画像用フォルダ名から種別ごとのフォルダ名を派生する。
///
/// 末尾が `_img`（大小不問）ならその部分を `_video` / `_audio` に置き換え、
/// そうでなければ末尾に付加する（U-2）。
pub fn derive_folder_name(base: &str, kind: MediaKind) -> String {
    let Some(suffix) = kind.suffix() else {
        return base.to_string();
    };
    if base.len() >= 4 && base.is_char_boundary(base.len() - 4) {
        let (head, tail) = base.split_at(base.len() - 4);
        if tail.eq_ignore_ascii_case("_img") {
            return format!("{}{}", head, suffix);
        }
    }
    format!("{}{}", base, suffix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_video_and_audio_names_from_img_names() {
        assert_eq!(derive_folder_name("comfyui_img", MediaKind::Image), "comfyui_img");
        assert_eq!(derive_folder_name("comfyui_img", MediaKind::Video), "comfyui_video");
        assert_eq!(derive_folder_name("comfyui_img", MediaKind::Audio), "comfyui_audio");
        // 大小不問の `_img` 置換。
        assert_eq!(derive_folder_name("WebUI_IMG", MediaKind::Video), "WebUI_video");
        assert_eq!(derive_folder_name("NovelAI_img", MediaKind::Audio), "NovelAI_audio");
        // `_img` で終わらないカスタム名は付加する。
        assert_eq!(derive_folder_name("MyComfy", MediaKind::Video), "MyComfy_video");
        assert_eq!(derive_folder_name("MyComfy", MediaKind::Audio), "MyComfy_audio");
        // 末尾が `_img` でも 4 文字未満は付加。
        assert_eq!(derive_folder_name("_img", MediaKind::Video), "_video");
        assert_eq!(derive_folder_name("img", MediaKind::Video), "img_video");
    }

    #[test]
    fn maps_formats_to_media_kinds() {
        use Format::*;
        for (format, expected) in [
            (Png, MediaKind::Image),
            (Jpeg, MediaKind::Image),
            (Webp, MediaKind::Image),
            (Gif, MediaKind::Image),
            (Mp4, MediaKind::Video),
            (Mov, MediaKind::Video),
            (Mkv, MediaKind::Video),
            (Webm, MediaKind::Video),
            (M4a, MediaKind::Audio),
            (Flac, MediaKind::Audio),
            (Mp3, MediaKind::Audio),
            (Opus, MediaKind::Audio),
            (Vorbis, MediaKind::Audio),
            (Wav, MediaKind::Audio),
            (Aiff, MediaKind::Audio),
        ] {
            assert_eq!(kind_of_format(format, Path::new("x.bin")), expected, "{format:?}");
        }
        // AVIF は Mp4 として返るが画像として扱う（拡張子で判定）。
        assert_eq!(
            kind_of_format(Format::Mp4, Path::new("photo.AVIF")),
            MediaKind::Image
        );
    }

    #[test]
    fn recognises_new_and_existing_extensions() {
        for name in ["a.gif", "a.mp4", "a.MOV", "a.m4v", "a.mkv", "a.webm", "a.m4a", "a.flac", "a.ogg", "a.opus", "a.mp3", "a.wav", "a.aiff", "a.AIF", "a.png", "a.avif"] {
            assert!(is_supported_media_path(Path::new(name)), "{name}");
        }
        // 対象外は既知の制限どおり。
        for name in ["a.m4b", "a.oga", "a.mka", "a.aifc", "a.txt", "a"] {
            assert!(!is_supported_media_path(Path::new(name)), "{name}");
        }
    }
}

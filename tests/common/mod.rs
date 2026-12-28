//! テスト共通の最小フィクスチャビルダー。
//!
//! 画像本体はダミー、プロンプト本文はダミー。複数のテストファイルで同じビルダーと
//! 同じ NovelAI 設定 JSON を共有し、構成のドリフトを避ける。

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// テスト用の一時ディレクトリ。pid 再利用時の残留を混入させないため、必ず
/// 事前に掃除してから作り、Drop で削除する。
pub struct TempDir {
    pub path: PathBuf,
}

impl TempDir {
    pub fn new() -> Self {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "sd-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        Self::create(path)
    }

    pub fn with_tag(tag: &str) -> Self {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "sd-test-{}-{}-{}",
            tag,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        Self::create(path)
    }

    fn create(path: PathBuf) -> Self {
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// 実サンプル形の NovelAI 設定 JSON（プロンプト等はダミー、固有キーを含む）。
/// 複数のテストファイルでこの 1 つの定義を共有する。
pub const NOVELAI_SETTINGS_JSON: &str = r#"{"prompt": "a cat", "uc": "lowres", "steps": 28, "sampler": "k_euler_ancestral", "seed": 1, "scale": 5, "sm": true, "sm_dyn": true, "noise_schedule": "karras", "n_samples": 1, "cfg_rescale": 0}"#;

// ---- PNG ----

pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    !crc
}

pub fn adler32(bytes: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// zlib の「無圧縮（stored）」ストリーム。手書きで作れる最小の zlib データ。
pub fn zlib_stored(data: &[u8]) -> Vec<u8> {
    // 0x78 0x01 は FCHECK を満たすヘッダ。
    let mut out = vec![0x78, 0x01];
    for (index, chunk) in data.chunks(65535).enumerate() {
        let last = 1u8; // ブロックは 1 チャンク（または最後のチャンク）
        let _ = index;
        let len = chunk.len() as u16;
        out.push(last); // BFINAL=1, BTYPE=00（stored）
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

pub fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = Vec::new();
    chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(data);
    chunk.extend_from_slice(&crc32(&chunk[4..]).to_be_bytes());
    chunk
}

pub fn text_chunk(keyword: &str, text: &str) -> Vec<u8> {
    let mut data = keyword.as_bytes().to_vec();
    data.push(0);
    data.extend_from_slice(text.as_bytes());
    png_chunk(b"tEXt", &data)
}

/// iTXt（非圧縮）: keyword \0 flag(0) method(0) lang \0 translated \0 text
pub fn itxt_chunk(keyword: &str, text: &str) -> Vec<u8> {
    let mut data = keyword.as_bytes().to_vec();
    data.push(0);
    data.push(0); // compression flag = 0（非圧縮）
    data.push(0); // compression method = 0
    data.push(0); // language tag（空）
    data.push(0); // translated keyword（空）
    data.extend_from_slice(text.as_bytes());
    png_chunk(b"iTXt", &data)
}

/// zTXt（zlib 無圧縮ストリーム）: keyword \0 method(0) zlib(body)
pub fn ztxt_chunk(keyword: &str, text: &str) -> Vec<u8> {
    let mut data = keyword.as_bytes().to_vec();
    data.push(0);
    data.push(0); // compression method = 0
    data.extend_from_slice(&zlib_stored(text.as_bytes()));
    png_chunk(b"zTXt", &data)
}

pub fn png_bytes(metadata: &[Vec<u8>]) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&1u32.to_be_bytes());
    ihdr.extend_from_slice(&1u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    png.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
    for chunk in metadata {
        png.extend_from_slice(chunk);
    }
    png.extend_from_slice(&png_chunk(b"IDAT", &[120, 156, 99, 96, 0, 2, 0, 0, 5, 0, 1]));
    png.extend_from_slice(&png_chunk(b"IEND", &[]));
    png
}

pub fn write_png(directory: &Path, name: &str, metadata: &[Vec<u8>]) {
    fs::create_dir_all(directory).unwrap();
    fs::write(directory.join(name), png_bytes(metadata)).unwrap();
}

// ---- JPEG / EXIF ----

pub fn jpeg_com(json: &str) -> Vec<u8> {
    let mut jpeg = b"\xff\xd8".to_vec();
    jpeg.extend_from_slice(&[0xff, 0xfe]);
    jpeg.extend_from_slice(&((json.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(json.as_bytes());
    jpeg.extend_from_slice(b"\xff\xda");
    jpeg
}

/// 1 エントリだけを持つリトルエンディアンの IFD0（Software など IFD0 に置くタグ用）。
pub fn tiff_ifd0(tag: u16, field_type: u16, value: &[u8]) -> Vec<u8> {
    let value_offset = 8 + 2 + 12 + 4;
    let mut tiff = b"II*\0".to_vec();
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend_from_slice(&tag.to_le_bytes());
    tiff.extend_from_slice(&field_type.to_le_bytes());
    tiff.extend_from_slice(&(value.len() as u32).to_le_bytes());
    tiff.extend_from_slice(&(value_offset as u32).to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.extend_from_slice(value);
    tiff
}

/// 標準の Exif IFD 配置: IFD0 に ExifIFDPointer（0x8769）を置き、Exif IFD に
/// 1 エントリ（UserComment など）を持つ。
pub fn tiff_exif_ifd(tag: u16, field_type: u16, value: &[u8]) -> Vec<u8> {
    const IFD0_OFFSET: u32 = 8;
    const EXIF_IFD_OFFSET: u32 = 8 + 2 + 12 + 4; // 26
    const VALUE_OFFSET: u32 = EXIF_IFD_OFFSET + 2 + 12 + 4; // 44
    let mut tiff = b"II*\0".to_vec();
    tiff.extend_from_slice(&IFD0_OFFSET.to_le_bytes());
    // IFD0: ExifIFDPointer 1 件。
    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend_from_slice(&0x8769u16.to_le_bytes());
    tiff.extend_from_slice(&4u16.to_le_bytes()); // LONG
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&EXIF_IFD_OFFSET.to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes()); // next IFD
    // Exif IFD: 対象タグ 1 件。
    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend_from_slice(&tag.to_le_bytes());
    tiff.extend_from_slice(&field_type.to_le_bytes());
    tiff.extend_from_slice(&(value.len() as u32).to_le_bytes());
    tiff.extend_from_slice(&VALUE_OFFSET.to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes()); // next IFD
    tiff.extend_from_slice(value);
    tiff
}

pub fn jpeg_with_exif(tiff: &[u8]) -> Vec<u8> {
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(tiff);
    let mut jpeg = b"\xff\xd8".to_vec();
    jpeg.extend_from_slice(&[0xff, 0xe1]);
    jpeg.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(&payload);
    jpeg.extend_from_slice(b"\xff\xda");
    jpeg
}

/// 標準の Exif IFD 配置で 1 タグを持つ JPEG（UserComment など）。
pub fn jpeg_with_exif_ifd(tag: u16, field_type: u16, value: &[u8]) -> Vec<u8> {
    jpeg_with_exif(&tiff_exif_ifd(tag, field_type, value))
}

/// IFD0 配置で 1 タグを持つ JPEG（Software など）。
pub fn jpeg_with_exif_ifd0(tag: u16, field_type: u16, value: &[u8]) -> Vec<u8> {
    jpeg_with_exif(&tiff_ifd0(tag, field_type, value))
}

//! 実物由来の最小フィクスチャ。
//!
//! 実際のサンプルで確認したメタデータの形だけを残し、画像本体とプロンプト本文は
//! ダミーに置換した最小ファイルをテスト内で組み立てる（実ファイル自体は入れない）。
//! 各ビルダーのコメントに来歴（どの実例から最小化したか、置換した部分）を残す。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "sd-sorter-minfx-{}-{}-{}",
            std::process::id(),
            tag,
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn run(dir: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_sd_meta_sorter"))
        .arg(dir)
        .output()
        .expect("run sd_meta_sorter")
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

// ---- 1 エントリだけを持つリトルエンディアンの TIFF（EXIF 本体） ----

fn tiff_with_tag(tag: u16, field_type: u16, value: &[u8]) -> Vec<u8> {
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

fn jpeg_with_app1(payload_with_identifier: &[u8]) -> Vec<u8> {
    let mut jpeg = b"\xff\xd8".to_vec();
    jpeg.extend_from_slice(&[0xff, 0xe1]);
    jpeg.extend_from_slice(&((payload_with_identifier.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(payload_with_identifier);
    // SOS 以降の画像本体は省略（走査は SOS で止まる）。
    jpeg.extend_from_slice(b"\xff\xda");
    jpeg
}

fn jpeg_with_exif_tag(tag: u16, field_type: u16, value: &[u8]) -> Vec<u8> {
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(&tiff_with_tag(tag, field_type, value));
    jpeg_with_app1(&payload)
}

// ---- 最小 PNG ----

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    !crc
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = Vec::new();
    chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(data);
    chunk.extend_from_slice(&crc32(&chunk[4..]).to_be_bytes());
    chunk
}

fn text_chunk(keyword: &str, text: &str) -> Vec<u8> {
    let mut data = keyword.as_bytes().to_vec();
    data.push(0);
    data.extend_from_slice(text.as_bytes());
    png_chunk(b"tEXt", &data)
}

/// 最小構成の 1x1 PNG（metadata のチャンクを任意個）。
fn png_bytes(metadata: &[Vec<u8>]) -> Vec<u8> {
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

// ---- フィクスチャ 1: JPEG COM の NovelAI 設定 JSON ----

/// 来歴: 実例は `260829\mallangmallang2 August 2026\Ibuki Chikan 0803\NovelAI_img`
/// に仕分けられた JPEG（COM に NovelAI 設定 JSON、workflow / prompt は無し）。
/// 最小化のため、画像本体（SOS 以降）を省略し、`prompt` / `uc` の本文はダミーに置換、
/// 設定キーは実例と同じ構成（`sm` / `sm_dyn` / `noise_schedule` / `n_samples` /
/// `cfg_rescale` を含む）を残した。
fn jpeg_com_novelai_json() -> Vec<u8> {
    let json = r#"{"prompt": "a cat", "uc": "lowres", "steps": 28, "sampler": "k_euler_ancestral", "seed": 1, "scale": 5, "sm": true, "sm_dyn": true, "noise_schedule": "karras", "n_samples": 1, "cfg_rescale": 0}"#;
    let mut jpeg = b"\xff\xd8".to_vec();
    jpeg.extend_from_slice(&[0xff, 0xfe]);
    jpeg.extend_from_slice(&((json.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(json.as_bytes());
    jpeg.extend_from_slice(b"\xff\xda");
    jpeg
}

// ---- フィクスチャ 2: EXIF UserComment の A1111 互換 parameters（Version: ComfyUI） ----

/// 来歴: 実例は ComfyUI の保存系ノードが書く JPEG（EXIF `UserComment` に A1111 形式本文、
/// 設定行の末尾が `Version: ComfyUI`）。最小化のため、画像本体を省略し、本文のプロンプト
/// 部分はダミーに置換、設定行は `Version: ComfyUI` を含む形だけを残した。
fn jpeg_exif_a1111_comfy_version() -> Vec<u8> {
    let mut value = b"ASCII\0\0\0".to_vec();
    value.extend_from_slice(
        b"a cat\nNegative prompt: blur\nSteps: 20, Sampler: euler, CFG scale: 8.0, Seed: 1, Version: ComfyUI",
    );
    jpeg_with_exif_tag(0x9286, 7, &value)
}

// ---- フィクスチャ 3: Software のみ非AIソフト名 ----

/// 来歴: 実例は非AIツールで保存された画像の EXIF `Software`（Photoshop の Software 値）。
/// 最小化のため、画像本体を省略し、Software の値だけを残した。
fn jpeg_exif_software_photoshop() -> Vec<u8> {
    jpeg_with_exif_tag(0x0131, 2, b"Adobe Photoshop 25.0\0")
}

/// 来歴: 実例は Celsys Studio Tool で保存された PNG の tEXt `Software`。
/// 最小化のため、Software のチャンクだけを残した（値は実例と同じソフト名）。
fn png_text_software_celsys() -> Vec<u8> {
    png_bytes(&[text_chunk("Software", "Celsys Studio Tool")])
}

// ---- フィクスチャ 4: XMP のみ ----

/// 来歴: 実例は XMP のみを持つ画像の CreatorTool（Midjourney）。
/// 最小化のため、XMP パケットの CreatorTool だけを残した（本文・caption は入れない）。
fn png_xmp_midjourney() -> Vec<u8> {
    let packet = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:xmp='http://ns.adobe.com/xap/1.0/' xmp:CreatorTool='Midjourney'/></rdf:RDF></x:xmpmeta>";
    png_bytes(&[text_chunk("XML:com.adobe.xmp", packet)])
}

/// 来歴: 実例は XMP のみを持つ画像の UserComment（Draw Things の生成パラメータ JSON）。
/// 最小化のため、`size` などの付随値は残しつつ caption 本文はダミーに置換した。
fn png_xmp_draw_things() -> Vec<u8> {
    let packet = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:e='http://ns.adobe.com/exif/1.0/'><e:UserComment>{\"c\":\"a cat\",\"uc\":\"blur\",\"steps\":20,\"sampler\":\"euler\",\"seed\":1,\"size\":\"512x512\"}</e:UserComment></rdf:Description></rdf:RDF></x:xmpmeta>";
    png_bytes(&[text_chunk("XML:com.adobe.xmp", packet)])
}

/// 実物由来フィクスチャの分類を固定する（sorter のバイナリ経由で fast_meta から判定）。
#[test]
fn jpeg_com_novelai_json_fixture_is_novelai() {
    let dir = TempDir::new("com");
    fs::write(dir.path.join("com_novelai.jpg"), jpeg_com_novelai_json()).unwrap();
    let output = run(&dir.path);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    assert!(out.contains("  -> NovelAI: 1"), "{out}");
    assert!(dir.path.join("NovelAI_img/com_novelai.jpg").is_file(), "{out}");
}

#[test]
fn jpeg_exif_a1111_comfy_version_fixture_is_comfyui() {
    let dir = TempDir::new("ver");
    fs::write(
        dir.path.join("exif_comfy_version.jpg"),
        jpeg_exif_a1111_comfy_version(),
    )
    .unwrap();
    let output = run(&dir.path);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    assert!(out.contains("  -> ComfyUI: 1"), "{out}");
    assert!(
        dir.path.join("comfyui_img/exif_comfy_version.jpg").is_file(),
        "{out}"
    );
}

#[test]
fn software_only_fixtures_stay_unsorted() {
    let dir = TempDir::new("soft");
    fs::write(
        dir.path.join("software_photoshop.jpg"),
        jpeg_exif_software_photoshop(),
    )
    .unwrap();
    fs::write(
        dir.path.join("software_celsys.png"),
        png_text_software_celsys(),
    )
    .unwrap();
    let output = run(&dir.path);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    assert!(out.contains("  -> Skipped (no metadata): 2"), "{out}");
    assert!(dir.path.join("software_photoshop.jpg").is_file(), "{out}");
    assert!(dir.path.join("software_celsys.png").is_file(), "{out}");
}

#[test]
fn xmp_only_fixtures_are_classified_as_webui() {
    let dir = TempDir::new("xmp");
    fs::write(dir.path.join("xmp_midjourney.png"), png_xmp_midjourney()).unwrap();
    fs::write(dir.path.join("xmp_drawthings.png"), png_xmp_draw_things()).unwrap();
    let output = run(&dir.path);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    assert!(out.contains("  -> WebUI: 2"), "{out}\n{out}");
    assert!(dir.path.join("webui_img/xmp_midjourney.png").is_file(), "{out}");
    assert!(dir.path.join("webui_img/xmp_drawthings.png").is_file(), "{out}");
}

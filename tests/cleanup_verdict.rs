//! sd_meta_cleanup の verdict 回帰テスト。
//!
//! 共有分類器（src/classifier.rs）の判定が cleanup の verdict（残留／戻し）に
//! どう効くかを代表ケースで固定する。cleanup 本体のファイルは変更しない。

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
            "sd-cleanup-verdict-{}-{}-{}",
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

// ---- 最小フィクスチャのビルダー（画像本体はダミー、プロンプトはダミー） ----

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

fn jpeg_with_exif_tag(tag: u16, field_type: u16, value: &[u8]) -> Vec<u8> {
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(&tiff_with_tag(tag, field_type, value));
    let mut jpeg = b"\xff\xd8".to_vec();
    jpeg.extend_from_slice(&[0xff, 0xe1]);
    jpeg.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(&payload);
    jpeg.extend_from_slice(b"\xff\xda");
    jpeg
}

fn jpeg_com(json: &str) -> Vec<u8> {
    let mut jpeg = b"\xff\xd8".to_vec();
    jpeg.extend_from_slice(&[0xff, 0xfe]);
    jpeg.extend_from_slice(&((json.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(json.as_bytes());
    jpeg.extend_from_slice(b"\xff\xda");
    jpeg
}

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

fn run_dry(folder: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_sd_meta_cleanup"))
        .args(["--dry-run"])
        .arg(folder)
        .output()
        .expect("run sd_meta_cleanup")
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// 1 ファイルを指定フォルダに置いて dry-run し、集計とフォルダの扱いを返す。
fn verdict(folder_name: &str, file_name: &str, bytes: &[u8]) -> String {
    let dir = TempDir::new("case");
    let folder = dir.path.join(folder_name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(file_name), bytes).unwrap();
    let output = run_dry(&folder);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    out
}

const NOVELAI_COM_JSON: &str = r#"{"prompt": "a cat", "uc": "lowres", "steps": 28, "sampler": "k_euler_ancestral", "seed": 1, "sm": true, "sm_dyn": true, "noise_schedule": "karras", "n_samples": 1, "cfg_rescale": 0}"#;
const A1111_COMFY_VERSION: &str =
    "a cat\nNegative prompt: blur\nSteps: 20, Sampler: euler, Version: ComfyUI";

/// JPEG COM の NovelAI JSON は NovelAI_img では正しい仕分けとして残る。
#[test]
fn novelai_com_in_novelai_img_is_kept() {
    let out = verdict("NovelAI_img", "com.jpg", &jpeg_com(NOVELAI_COM_JSON));
    assert!(out.contains("残留（正しい仕分け） 1"), "{out}");
    assert!(out.contains("戻し（None） 0 + 戻し（誤配置） 0"), "{out}");
    assert!(out.contains("フォルダ: 存続予定（残留のため削除しない）"), "{out}");
}

/// JPEG COM の NovelAI JSON は webui_img / comfyui_img では誤配置として戻る。
#[test]
fn novelai_com_in_other_folders_is_returned() {
    for folder in ["webui_img", "comfyui_img"] {
        let out = verdict(folder, "com.jpg", &jpeg_com(NOVELAI_COM_JSON));
        assert!(
            out.contains("戻し（None） 0 + 戻し（誤配置） 1"),
            "{folder}: {out}"
        );
        assert!(out.contains("戻し予定: com.jpg（誤配置）"), "{folder}: {out}");
        assert!(out.contains("フォルダ: 削除予定"), "{folder}: {out}");
    }
}

/// EXIF UserComment の A1111 本文（Version: ComfyUI）は comfyui_img で残り、webui_img で戻る。
#[test]
fn comfy_version_user_comment_verdict() {
    let mut value = b"ASCII\0\0\0".to_vec();
    value.extend_from_slice(A1111_COMFY_VERSION.as_bytes());
    let bytes = jpeg_with_exif_tag(0x9286, 7, &value);

    let kept = verdict("comfyui_img", "v.jpg", &bytes);
    assert!(kept.contains("残留（正しい仕分け） 1"), "{kept}");
    assert!(kept.contains("フォルダ: 存続予定（残留のため削除しない）"), "{kept}");

    let returned = verdict("webui_img", "v.jpg", &bytes);
    assert!(returned.contains("戻し予定: v.jpg（誤配置）"), "{returned}");
}

/// 非AIソフト名のみの Software は分類なし（None）として戻る。
#[test]
fn software_only_non_ai_is_returned_as_none() {
    let bytes = jpeg_with_exif_tag(0x0131, 2, b"Adobe Photoshop 25.0\0");
    let out = verdict("webui_img", "photo.jpg", &bytes);
    assert!(
        out.contains("戻し（None） 1 + 戻し（誤配置） 0") || out.contains("戻し（None） 1"),
        "{out}"
    );
    assert!(out.contains("戻し予定: photo.jpg（None）"), "{out}");
}

/// XMP のみの CreatorTool=Midjourney は WebUI なので webui_img で残る。
#[test]
fn xmp_midjourney_is_kept_in_webui_img() {
    let packet = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:xmp='http://ns.adobe.com/xap/1.0/' xmp:CreatorTool='Midjourney'/></rdf:RDF></x:xmpmeta>";
    let bytes = png_bytes(&[text_chunk("XML:com.adobe.xmp", packet)]);
    let out = verdict("webui_img", "xmp.png", &bytes);
    assert!(out.contains("残留（正しい仕分け） 1"), "{out}");
    assert!(out.contains("フォルダ: 存続予定（残留のため削除しない）"), "{out}");
}

/// XMP のみの UserComment が Draw Things 形式なら WebUI なので webui_img で残る。
#[test]
fn xmp_draw_things_is_kept_in_webui_img() {
    let packet = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:e='http://ns.adobe.com/exif/1.0/'><e:UserComment>{\"c\":\"a cat\",\"uc\":\"blur\",\"steps\":20,\"sampler\":\"euler\",\"seed\":1,\"size\":\"512x512\"}</e:UserComment></rdf:Description></rdf:RDF></x:xmpmeta>";
    let bytes = png_bytes(&[text_chunk("XML:com.adobe.xmp", packet)]);
    let out = verdict("webui_img", "dt.png", &bytes);
    assert!(out.contains("残留（正しい仕分け） 1"), "{out}");
    assert!(out.contains("フォルダ: 存続予定（残留のため削除しない）"), "{out}");
}

/// PNG Comment の NovelAI 設定 JSON は NovelAI_img で残る（共有分類器の経路）。
#[test]
fn png_comment_novelai_json_is_kept_in_novelai_img() {
    let bytes = png_bytes(&[text_chunk("Comment", NOVELAI_COM_JSON)]);
    let out = verdict("NovelAI_img", "nai.png", &bytes);
    assert!(out.contains("残留（正しい仕分け） 1"), "{out}");
}

/// 汎用 JSON の COM は分類なし（None）として戻る（NovelAI へ誤って入らない）。
#[test]
fn generic_json_com_is_returned_as_none() {
    let bytes = jpeg_com(r#"{"seed": 1, "steps": 20}"#);
    let out = verdict("NovelAI_img", "generic.jpg", &bytes);
    assert!(out.contains("戻し予定: generic.jpg（None）"), "{out}");
    assert!(out.contains("戻し（None） 1 + 戻し（誤配置） 0"), "{out}");
}

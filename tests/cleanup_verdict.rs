//! sd_meta_cleanup の verdict 回帰テスト。
//!
//! 共有分類器（src/classifier.rs）の判定が cleanup の verdict（残留／戻し）に
//! どう効くかを代表ケースで固定する。cleanup 本体のファイルは変更しない。

mod common;

use common::{
    itxt_chunk, jpeg_com, jpeg_with_exif_ifd, jpeg_with_exif_ifd0, png_bytes, text_chunk, TempDir,
    NOVELAI_SETTINGS_JSON,
};
use std::fs;
use std::path::Path;
use std::process::Command;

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

/// 1 ファイルを指定フォルダに置いて dry-run し、出力を返す。
fn verdict(folder_name: &str, file_name: &str, bytes: &[u8]) -> String {
    let dir = TempDir::with_tag("verdict");
    let folder = dir.path.join(folder_name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(file_name), bytes).unwrap();
    let output = run_dry(&folder);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    out
}

const A1111_COMFY_VERSION: &str =
    "a cat\nNegative prompt: blur\nSteps: 20, Sampler: euler, Version: ComfyUI";

/// JPEG COM の NovelAI JSON は NovelAI_img では正しい仕分けとして残る。
#[test]
fn novelai_com_in_novelai_img_is_kept() {
    let out = verdict("NovelAI_img", "com.jpg", &jpeg_com(NOVELAI_SETTINGS_JSON));
    assert!(out.contains("残留（正しい仕分け） 1"), "{out}");
    assert!(out.contains("戻し（None） 0 + 戻し（誤配置） 0"), "{out}");
    assert!(out.contains("フォルダ: 存続予定（残留のため削除しない）"), "{out}");
}

/// JPEG COM の NovelAI JSON は webui_img / comfyui_img では誤配置として戻る。
#[test]
fn novelai_com_in_other_folders_is_returned() {
    for folder in ["webui_img", "comfyui_img"] {
        let out = verdict(folder, "com.jpg", &jpeg_com(NOVELAI_SETTINGS_JSON));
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
    let bytes = jpeg_with_exif_ifd(0x9286, 7, &value);

    let kept = verdict("comfyui_img", "v.jpg", &bytes);
    assert!(kept.contains("残留（正しい仕分け） 1"), "{kept}");
    assert!(kept.contains("フォルダ: 存続予定（残留のため削除しない）"), "{kept}");

    let returned = verdict("webui_img", "v.jpg", &bytes);
    assert!(returned.contains("戻し予定: v.jpg（誤配置）"), "{returned}");
}

/// 非AIソフト名のみの Software は分類なし（None）として戻る。
#[test]
fn software_only_non_ai_is_returned_as_none() {
    let bytes = jpeg_with_exif_ifd0(0x0131, 2, b"Adobe Photoshop 25.0\0");
    let out = verdict("webui_img", "photo.jpg", &bytes);
    assert!(out.contains("戻し（None） 1"), "{out}");
    assert!(out.contains("戻し予定: photo.jpg（None）"), "{out}");
}

/// XMP のみの CreatorTool=Midjourney は WebUI なので webui_img で残る（標準担体の iTXt）。
#[test]
fn xmp_midjourney_is_kept_in_webui_img() {
    let packet = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:xmp='http://ns.adobe.com/xap/1.0/' xmp:CreatorTool='Midjourney'/></rdf:RDF></x:xmpmeta>";
    let bytes = png_bytes(&[itxt_chunk("XML:com.adobe.xmp", packet)]);
    let out = verdict("webui_img", "xmp.png", &bytes);
    assert!(out.contains("残留（正しい仕分け） 1"), "{out}");
    assert!(out.contains("フォルダ: 存続予定（残留のため削除しない）"), "{out}");
}

/// XMP のみの UserComment が Draw Things 形式なら WebUI なので webui_img で残る。
#[test]
fn xmp_draw_things_is_kept_in_webui_img() {
    let packet = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:e='http://ns.adobe.com/exif/1.0/'><e:UserComment>{\"c\":\"a cat\",\"uc\":\"blur\",\"steps\":20,\"sampler\":\"euler\",\"seed\":1,\"size\":\"512x512\"}</e:UserComment></rdf:Description></rdf:RDF></x:xmpmeta>";
    let bytes = png_bytes(&[itxt_chunk("XML:com.adobe.xmp", packet)]);
    let out = verdict("webui_img", "dt.png", &bytes);
    assert!(out.contains("残留（正しい仕分け） 1"), "{out}");
    assert!(out.contains("フォルダ: 存続予定（残留のため削除しない）"), "{out}");
}

/// PNG Comment の NovelAI 設定 JSON は NovelAI_img で残る（共有分類器の経路）。
#[test]
fn png_comment_novelai_json_is_kept_in_novelai_img() {
    let bytes = png_bytes(&[text_chunk("Comment", NOVELAI_SETTINGS_JSON)]);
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

/// JPEG COM の ComfyUI / SwarmUI JSON も共有分類器経由で verdict に伝播する。
#[test]
fn jpeg_comment_comfy_and_swarm_json_verdicts() {
    let comfy = jpeg_com(r#"{"nodes": [], "links": []}"#);
    let kept = verdict("comfyui_img", "comfy.jpg", &comfy);
    assert!(kept.contains("残留（正しい仕分け） 1"), "{kept}");
    let returned = verdict("webui_img", "comfy.jpg", &comfy);
    assert!(returned.contains("戻し予定: comfy.jpg（誤配置）"), "{returned}");

    let swarm = jpeg_com(r#"{"sui_image_params": {"prompt": "a cat"}, "sui_extra_data": {}}"#);
    let kept = verdict("SwarmUI_img", "swarm.jpg", &swarm);
    assert!(kept.contains("残留（正しい仕分け） 1"), "{kept}");
    let returned = verdict("comfyui_img", "swarm.jpg", &swarm);
    assert!(returned.contains("戻し予定: swarm.jpg（誤配置）"), "{returned}");
}

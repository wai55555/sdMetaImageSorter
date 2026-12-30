//! 実物由来の最小フィクスチャ。
//!
//! 実際のサンプルで確認したメタデータの形だけを残し、画像本体とプロンプト本文は
//! ダミーに置換した最小ファイルをテスト内で組み立てる（実ファイル自体は入れない）。
//! 各ビルダーのコメントに来歴（どの実例から最小化したか、置換した部分）を残すが、
//! 実例のローカルパスや作品名などの固有情報は書かない。

mod common;

use common::{
    itxt_chunk, jpeg_com, jpeg_with_exif_ifd, jpeg_with_exif_ifd0, png_bytes, text_chunk, ztxt_chunk,
    TempDir, NOVELAI_SETTINGS_JSON,
};
use std::fs;
use std::path::Path;
use std::process::Command;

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

// ---- フィクスチャ 1: JPEG COM の NovelAI 設定 JSON ----

/// 来歴: 実例は仕分け済みフォルダ内の JPEG（COM に NovelAI 設定 JSON、workflow / prompt は
/// 無し）。最小化のため、画像本体（SOS 以降）を省略し、`prompt` / `uc` の本文はダミーに置換、
/// 設定キーは実例と同じ構成（`sm` / `sm_dyn` / `noise_schedule` / `n_samples` /
/// `cfg_rescale` を含む）を残した。
fn jpeg_com_novelai_json() -> Vec<u8> {
    jpeg_com(NOVELAI_SETTINGS_JSON)
}

// ---- フィクスチャ 2: EXIF UserComment の A1111 互換 parameters（Version: ComfyUI） ----

/// 来歴: 実例は ComfyUI の保存系ノードが書く JPEG（EXIF `UserComment` に A1111 形式本文、
/// 設定行の末尾が `Version: ComfyUI`）。最小化のため、画像本体を省略し、本文のプロンプト
/// 部分はダミーに置換、設定行は `Version: ComfyUI` を含む形だけを残した。
/// UserComment は標準どおり Exif IFD（0x8769 経由）に置いている。
fn jpeg_exif_a1111_comfy_version() -> Vec<u8> {
    let mut value = b"ASCII\0\0\0".to_vec();
    value.extend_from_slice(
        b"a cat\nNegative prompt: blur\nSteps: 20, Sampler: euler, CFG scale: 8.0, Seed: 1, Version: ComfyUI",
    );
    jpeg_with_exif_ifd(0x9286, 7, &value)
}

// ---- フィクスチャ 3: Software のみ非AIソフト名 ----

/// 来歴: 実例は非AIツールで保存された画像の EXIF `Software`（Photoshop の Software 値）。
/// 最小化のため、画像本体を省略し、Software の値だけを残した。
fn jpeg_exif_software_photoshop() -> Vec<u8> {
    jpeg_with_exif_ifd0(0x0131, 2, b"Adobe Photoshop 25.0\0")
}

/// 来歴: 実例は Celsys Studio Tool で保存された PNG の tEXt `Software`。
/// 最小化のため、Software のチャンクだけを残した（値は実例と同じソフト名）。
fn png_text_software_celsys() -> Vec<u8> {
    png_bytes(&[text_chunk("Software", "Celsys Studio Tool")])
}

// ---- フィクスチャ 4: XMP のみ（標準担体の iTXt） ----

/// XMP パケットを入れる標準担体は iTXt（キーワード `XML:com.adobe.xmp`）。
fn xmp_packet_png(midjourney: bool) -> Vec<u8> {
    let packet = if midjourney {
        "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:xmp='http://ns.adobe.com/xap/1.0/' xmp:CreatorTool='Midjourney'/></rdf:RDF></x:xmpmeta>".to_string()
    } else {
        "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:e='http://ns.adobe.com/exif/1.0/'><e:UserComment>{\"c\":\"a cat\",\"uc\":\"blur\",\"steps\":20,\"sampler\":\"euler\",\"seed\":1,\"size\":\"512x512\"}</e:UserComment></rdf:Description></rdf:RDF></x:xmpmeta>".to_string()
    };
    png_bytes(&[itxt_chunk("XML:com.adobe.xmp", &packet)])
}

/// 来歴: 実例は XMP のみを持つ画像の CreatorTool（Midjourney）。
/// 最小化のため、XMP パケットの CreatorTool だけを残した（本文・caption は入れない）。
fn png_xmp_midjourney() -> Vec<u8> {
    xmp_packet_png(true)
}

/// 来歴: 実例は XMP のみを持つ画像の UserComment（Draw Things の生成パラメータ JSON）。
/// 最小化のため、`size` などの付随値は残しつつ caption 本文はダミーに置換した。
fn png_xmp_draw_things() -> Vec<u8> {
    xmp_packet_png(false)
}

// ---- フィクスチャ 5: PNG テキストチャンクの iTXt / zTXt（parameters） ----

/// 来歴: PNG のテキストチャンクは tEXt だけでなく iTXt / zTXt にも格納され得る。
/// 抽出経路（チャンク種別）を踏むため、同じ A1111 本文を iTXt / zTXt に入れた最小
/// PNG を用意する（プロンプトはダミー）。
const A1111_BODY: &str = "a cat\nNegative Prompt: none\nSteps: 20, Sampler: euler";
const A1111_COMFY_VERSION_BODY: &str =
    "a cat\nNegative Prompt: none\nSteps: 20, Sampler: euler, Version: ComfyUI";

#[test]
fn jpeg_com_novelai_json_fixture_is_novelai() {
    let dir = TempDir::with_tag("com");
    fs::write(dir.path.join("com_novelai.jpg"), jpeg_com_novelai_json()).unwrap();
    let output = run(&dir.path);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    assert!(out.contains("  -> NovelAI: 1"), "{out}");
    assert!(dir.path.join("NovelAI_img/com_novelai.jpg").is_file(), "{out}");
}

#[test]
fn jpeg_exif_a1111_comfy_version_fixture_is_comfyui() {
    let dir = TempDir::with_tag("ver");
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
    let dir = TempDir::with_tag("soft");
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
    let dir = TempDir::with_tag("xmp");
    fs::write(dir.path.join("xmp_midjourney.png"), png_xmp_midjourney()).unwrap();
    fs::write(dir.path.join("xmp_drawthings.png"), png_xmp_draw_things()).unwrap();
    let output = run(&dir.path);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    assert!(out.contains("  -> WebUI: 2"), "{out}");
    assert!(dir.path.join("webui_img/xmp_midjourney.png").is_file(), "{out}");
    assert!(dir.path.join("webui_img/xmp_drawthings.png").is_file(), "{out}");
}

/// iTXt・zTXt に入った parameters も抽出→分類される（A1111 は WebUI、Version: ComfyUI は ComfyUI）。
#[test]
fn itxt_and_ztxt_parameters_chunks_are_extracted_and_classified() {
    let dir = TempDir::with_tag("itxt");
    fs::write(
        dir.path.join("itxt_a1111.png"),
        png_bytes(&[itxt_chunk("parameters", A1111_BODY)]),
    )
    .unwrap();
    fs::write(
        dir.path.join("ztxt_a1111.png"),
        png_bytes(&[ztxt_chunk("parameters", A1111_BODY)]),
    )
    .unwrap();
    fs::write(
        dir.path.join("itxt_comfy.png"),
        png_bytes(&[itxt_chunk("parameters", A1111_COMFY_VERSION_BODY)]),
    )
    .unwrap();
    fs::write(
        dir.path.join("ztxt_comfy.png"),
        png_bytes(&[ztxt_chunk("parameters", A1111_COMFY_VERSION_BODY)]),
    )
    .unwrap();

    let output = run(&dir.path);
    let out = stdout(&output);
    let err = stderr(&output);
    assert!(output.status.success(), "{out}{err}");
    assert!(out.contains("Found 4 files."), "{out}");
    assert!(out.contains("  -> ComfyUI: 2"), "{out}");
    assert!(out.contains("  -> WebUI: 2"), "{out}");
    assert!(out.contains("  -> Errors: 0"), "{out}");
    for name in [
        "webui_img/itxt_a1111.png",
        "webui_img/ztxt_a1111.png",
        "comfyui_img/itxt_comfy.png",
        "comfyui_img/ztxt_comfy.png",
    ] {
        assert!(dir.path.join(name).is_file(), "missing {name}: {out}");
    }
}

/// 標準担体の iTXt に XMP パケットを入れても、tEXt 格納と同じ判定になる。
#[test]
fn itxt_xmp_packet_is_classified_like_text_chunk() {
    let dir = TempDir::with_tag("xmp-itxt");
    fs::write(dir.path.join("itxt_xmp.png"), png_xmp_midjourney()).unwrap();
    let output = run(&dir.path);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    assert!(out.contains("  -> WebUI: 1"), "{out}");
    assert!(dir.path.join("webui_img/itxt_xmp.png").is_file(), "{out}");
}

// ---- フィクスチャ 6: JPEG COM の JSON（ComfyUI / SwarmUI / 負例） ----

/// 合成フィクスチャ（実物サンプルなし）: COM に ComfyUI の UI 形式 workflow JSON を入れた JPEG。
fn jpeg_com_comfy_workflow_json() -> Vec<u8> {
    jpeg_com(r#"{"nodes": [], "links": []}"#)
}

/// 合成フィクスチャ（実物サンプルなし）: COM に ComfyUI の API 形式 prompt JSON を入れた JPEG。
fn jpeg_com_comfy_prompt_json() -> Vec<u8> {
    jpeg_com(r#"{"1": {"class_type": "KSampler", "inputs": {}}}"#)
}

/// 合成フィクスチャ（実物サンプルなし）: COM に SwarmUI の設定 JSON を入れた JPEG。
fn jpeg_com_swarmui_json() -> Vec<u8> {
    jpeg_com(r#"{"sui_image_params": {"prompt": "a cat"}, "sui_extra_data": {}}"#)
}

/// 合成フィクスチャ（負例）: COM の汎用 JSON（seed/steps のみ）と Draw Things 形式 JSON。
/// COM にはキーワードが無いため汎用 JSON は仕分けられず、Draw Things 形式は XMP 担体の
/// 素性を前提にした検証なので COM では判定しない。
fn jpeg_com_generic_json() -> Vec<u8> {
    jpeg_com(r#"{"seed": 1, "steps": 20}"#)
}

fn jpeg_com_draw_things_json() -> Vec<u8> {
    jpeg_com(r#"{"c":"a cat","uc":"blur","steps":20,"sampler":"euler","seed":1,"size":"512x512"}"#)
}

/// COM 内の ComfyUI / SwarmUI JSON は仕分けられ、COM の汎用 JSON と Draw Things 形式は残る。
#[test]
fn jpeg_comment_json_fixtures_are_classified_end_to_end() {
    let dir = TempDir::with_tag("com-json");
    fs::write(dir.path.join("com_workflow.jpg"), jpeg_com_comfy_workflow_json()).unwrap();
    fs::write(dir.path.join("com_prompt.jpg"), jpeg_com_comfy_prompt_json()).unwrap();
    fs::write(dir.path.join("com_swarm.jpg"), jpeg_com_swarmui_json()).unwrap();
    fs::write(dir.path.join("com_generic.jpg"), jpeg_com_generic_json()).unwrap();
    fs::write(
        dir.path.join("com_drawthings.jpg"),
        jpeg_com_draw_things_json(),
    )
    .unwrap();

    let output = run(&dir.path);
    let out = stdout(&output);
    let err = stderr(&output);
    assert!(output.status.success(), "{out}{err}");
    assert!(out.contains("Found 5 files."), "{out}");
    assert!(out.contains("  -> ComfyUI: 2"), "{out}");
    assert!(out.contains("  -> SwarmUI: 1"), "{out}");
    assert!(out.contains("  -> Skipped (no metadata): 2"), "{out}");
    assert!(out.contains("  -> Errors: 0"), "{out}");
    for name in [
        "comfyui_img/com_workflow.jpg",
        "comfyui_img/com_prompt.jpg",
        "SwarmUI_img/com_swarm.jpg",
    ] {
        assert!(dir.path.join(name).is_file(), "missing {name}: {out}");
    }
    for name in ["com_generic.jpg", "com_drawthings.jpg"] {
        assert!(
            dir.path.join(name).is_file(),
            "should stay in place: {name}: {out}"
        );
    }
}

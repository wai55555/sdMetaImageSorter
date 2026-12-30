//! 担体 × 生成元の行列テスト。
//!
//! 各セル（担体 × ペイロード）の期待判定を明示的に固定する。未対応のセルも
//! `None` を期待値として表に載せる（セル追加は表に 1 行足すだけで済む）。

use super::*;

pub(super) struct Carrier {
    /// 表のキー（担体の名前）。
    pub(super) key: &'static str,
    pub(super) source: Source,
    pub(super) keyword: Option<&'static str>,
    pub(super) detail: Option<&'static str>,
    /// AV 経路を有効化した sink を使うか。
    pub(super) av: bool,
}

pub(super) struct Payload {
    pub(super) key: &'static str,
    pub(super) body: &'static str,
}

/// 生成元・ペイロード（合成。プロンプト本文はダミー）。
pub(super) const PAYLOADS: &[Payload] = &[
    Payload { key: "novelai_json", body: r#"{"prompt": "a cat", "uc": "lowres", "steps": 28, "sampler": "k_euler", "seed": 1, "sm": true, "sm_dyn": true, "noise_schedule": "karras", "n_samples": 1, "cfg_rescale": 0}"# },
    Payload { key: "novelai_pack", body: r#"{"Comment": "{}", "Description": "a cat"}"# },
    Payload { key: "a1111", body: "a cat\nNegative prompt: blur\nSteps: 20, Sampler: euler" },
    Payload { key: "comfy_version", body: "a cat\nNegative prompt: blur\nSteps: 20, Sampler: euler, Version: ComfyUI" },
    Payload { key: "comfy_json", body: r#"{"nodes": [], "links": []}"# },
    Payload { key: "draw_things", body: r#"{"c": "a cat", "uc": "blur", "steps": 20, "sampler": "euler", "seed": 1}"# },
    Payload { key: "midjourney", body: "Midjourney" },
    Payload { key: "generic_json", body: r#"{"seed": 1, "steps": 20}"# },
    Payload { key: "non_ai_software", body: "Adobe Photoshop 25.0" },
    Payload { key: "plain_text", body: "a simple caption" },
    Payload { key: "swarm_json", body: r#"{"sui_image_params": {"prompt": "a cat"}, "sui_extra_data": {}}"# },
    Payload { key: "invokeai_json", body: r#"{"prompt": "a cat", "negative_prompt": "blur", "cfg_scale": 7.5, "scheduler": "euler"}"# },
];

/// 担体（source × keyword × detail × AV 有効化）。
pub(super) const CARRIERS: &[Carrier] = &[
    Carrier { key: "png_text/parameters", source: Source::PngText, keyword: Some("parameters"), detail: None, av: false },
    Carrier { key: "png_text/Comment", source: Source::PngText, keyword: Some("Comment"), detail: None, av: false },
    Carrier { key: "png_text/Software", source: Source::PngText, keyword: Some("Software"), detail: None, av: false },
    Carrier { key: "png_text/workflow", source: Source::PngText, keyword: Some("workflow"), detail: None, av: false },
    Carrier { key: "png_text/prompt", source: Source::PngText, keyword: Some("prompt"), detail: None, av: false },
    Carrier { key: "png_text/UserComment", source: Source::PngText, keyword: Some("UserComment"), detail: None, av: false },
    Carrier { key: "png_text/AIPromptInformation", source: Source::PngText, keyword: Some("AIPromptInformation"), detail: None, av: false },
    Carrier { key: "png_text/DigitalSourceType", source: Source::PngText, keyword: Some("DigitalSourceType"), detail: None, av: false },
    Carrier { key: "png_text/description", source: Source::PngText, keyword: Some("description"), detail: None, av: false },
    // iTXt / zTXt に格納された parameters は、分類器に届く時点で tEXt と同じ
    // Source::PngText・同じ keyword になる（分類器レベルでは png_text/parameters と同一入力）。
    // 抽出経路（チャンク種別 → レコード）は sorter バイナリ経由のフィクスチャテスト
    // （itxt_and_ztxt_parameters_chunks_are_extracted_and_classified）で固定する。
    Carrier { key: "png_itext/parameters", source: Source::PngText, keyword: Some("parameters"), detail: None, av: false },
    Carrier { key: "png_ztxt/parameters", source: Source::PngText, keyword: Some("parameters"), detail: None, av: false },
    Carrier { key: "png_exif/UserComment", source: Source::PngExif, keyword: Some("UserComment"), detail: None, av: false },
    Carrier { key: "png_exif/ImageDescription", source: Source::PngExif, keyword: Some("ImageDescription"), detail: None, av: false },
    Carrier { key: "png_exif/Make", source: Source::PngExif, keyword: Some("Make"), detail: None, av: false },
    Carrier { key: "png_exif/Software", source: Source::PngExif, keyword: Some("Software"), detail: None, av: false },
    Carrier { key: "png_xmp/CreatorTool", source: Source::PngXmp, keyword: Some("CreatorTool"), detail: None, av: false },
    Carrier { key: "png_xmp/UserComment", source: Source::PngXmp, keyword: Some("UserComment"), detail: None, av: false },
    Carrier { key: "png_stealth", source: Source::PngStealth, keyword: None, detail: None, av: false },
    Carrier { key: "png_trailing", source: Source::Trailing, keyword: None, detail: None, av: false },
    Carrier { key: "png_unproven", source: Source::PngUnproven, keyword: None, detail: None, av: false },
    Carrier { key: "jpeg_exif/UserComment", source: Source::JpegExif, keyword: Some("UserComment"), detail: None, av: false },
    Carrier { key: "jpeg_exif/ImageDescription", source: Source::JpegExif, keyword: Some("ImageDescription"), detail: None, av: false },
    Carrier { key: "jpeg_exif/Make", source: Source::JpegExif, keyword: Some("Make"), detail: None, av: false },
    Carrier { key: "jpeg_exif/Model", source: Source::JpegExif, keyword: Some("Model"), detail: None, av: false },
    Carrier { key: "jpeg_exif/Software", source: Source::JpegExif, keyword: Some("Software"), detail: None, av: false },
    Carrier { key: "jpeg_xmp/CreatorTool", source: Source::JpegXmp, keyword: Some("CreatorTool"), detail: None, av: false },
    // JPEG COM はキーワードを持たないため、本文だけで判定できる JSON 形式（NovelAI 設定 JSON・
    // ComfyUI 構造 JSON・SwarmUI 設定 JSON）だけを判定する。キーワード前提の形式
    // （InvokeAI / Dream / Easy Diffusion）と、XMP 担体の素性を前提とする Draw Things 形式の
    // JSON は COM では未対応（下の表では None、または既存の印判定のみ）として明示している。
    Carrier { key: "jpeg_com/no_marker", source: Source::JpegComment, keyword: None, detail: None, av: false },
    Carrier { key: "jpeg_com/both_markers", source: Source::JpegComment, keyword: None, detail: Some(JPEG_COM_A1111_BOTH_MARKERS), av: false },
    Carrier { key: "jpeg_com/one_marker", source: Source::JpegComment, keyword: None, detail: Some(JPEG_COM_A1111_ONE_MARKER), av: false },
    Carrier { key: "webp_exif/UserComment", source: Source::WebpExif, keyword: Some("UserComment"), detail: None, av: false },
    Carrier { key: "webp_xmp/CreatorTool", source: Source::WebpXmp, keyword: Some("CreatorTool"), detail: None, av: false },
    Carrier { key: "av_mp4meta/prompt", source: Source::Mp4Meta, keyword: Some("prompt"), detail: None, av: true },
    Carrier { key: "av_mp4meta/parameters", source: Source::Mp4Meta, keyword: Some("parameters"), detail: None, av: true },
    Carrier { key: "av_mp4xmp/UserComment", source: Source::Mp4Xmp, keyword: Some("UserComment"), detail: None, av: true },
    Carrier { key: "av_matroska/comment", source: Source::MatroskaTag, keyword: Some("comment"), detail: None, av: true },
    Carrier { key: "av_flac/parameters", source: Source::FlacComment, keyword: Some("parameters"), detail: None, av: true },
    Carrier { key: "av_flac/software", source: Source::FlacComment, keyword: Some("software"), detail: None, av: true },
    Carrier { key: "av_id3/parameters", source: Source::Id3, keyword: Some("parameters"), detail: None, av: true },
    Carrier { key: "av_riff/ICMT", source: Source::RiffInfo, keyword: Some("ICMT"), detail: None, av: true },
    Carrier { key: "av_gif/comment", source: Source::GifComment, keyword: Some("comment"), detail: None, av: true },
    Carrier { key: "av_gifxmp/CreatorTool", source: Source::GifXmp, keyword: Some("CreatorTool"), detail: None, av: true },
];

pub(super) fn classify_cell(carrier: &Carrier, payload: &Payload) -> TargetType {
    let record = RecordView {
        source: carrier.source,
        label: std::borrow::Cow::Borrowed("test"),
        body: std::borrow::Cow::Borrowed(payload.body),
        keyword: carrier.keyword.map(std::borrow::Cow::Borrowed),
        detail: carrier.detail.map(std::borrow::Cow::Borrowed),
    };
    let mut sink = if carrier.av {
        ClassifierSink::with_av()
    } else {
        ClassifierSink::default()
    };
    sink.on_record(&record);
    sink.decide().unwrap_or(TargetType::None)
}

/// 各担体の全セルの期待判定（表のキー = 担体名、セル = ペイロード名 → 期待判定）。
/// 未対応のセルも `TargetType::None` として明示する。
type ExpectedCells = &'static [(&'static str, TargetType)];

const EXPECTED: &[(&str, ExpectedCells)] = &[
    ("png_text/parameters", &[
        ("novelai_json", TargetType::WebUI),
        ("novelai_pack", TargetType::WebUI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::WebUI),
        ("draw_things", TargetType::WebUI),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::WebUI),
        ("non_ai_software", TargetType::WebUI),
        ("plain_text", TargetType::WebUI),
        ("swarm_json", TargetType::SwarmUI),
        ("invokeai_json", TargetType::WebUI),
    ]),
    ("png_text/Comment", &[
        ("novelai_json", TargetType::NovelAI),
        ("novelai_pack", TargetType::NovelAI),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::NovelAI),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::NovelAI),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("png_text/Software", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("png_text/workflow", &[
        ("novelai_json", TargetType::ComfyUI),
        ("novelai_pack", TargetType::ComfyUI),
        ("a1111", TargetType::ComfyUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::ComfyUI),
        ("draw_things", TargetType::ComfyUI),
        ("midjourney", TargetType::ComfyUI),
        ("generic_json", TargetType::ComfyUI),
        ("non_ai_software", TargetType::ComfyUI),
        ("plain_text", TargetType::ComfyUI),
        ("swarm_json", TargetType::ComfyUI),
        ("invokeai_json", TargetType::ComfyUI),
    ]),
    ("png_text/prompt", &[
        ("novelai_json", TargetType::ComfyUI),
        ("novelai_pack", TargetType::ComfyUI),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::ComfyUI),
        ("draw_things", TargetType::ComfyUI),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::ComfyUI),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::ComfyUI),
        ("invokeai_json", TargetType::ComfyUI),
    ]),
    ("png_text/UserComment", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::NovelAI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("png_text/AIPromptInformation", &[
        ("novelai_json", TargetType::WebUI),
        ("novelai_pack", TargetType::WebUI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::WebUI),
        ("draw_things", TargetType::WebUI),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::WebUI),
        ("non_ai_software", TargetType::WebUI),
        ("plain_text", TargetType::WebUI),
        ("swarm_json", TargetType::WebUI),
        ("invokeai_json", TargetType::WebUI),
    ]),
    ("png_text/DigitalSourceType", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("png_text/description", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("png_itext/parameters", &[
        ("novelai_json", TargetType::WebUI),
        ("novelai_pack", TargetType::WebUI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::WebUI),
        ("draw_things", TargetType::WebUI),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::WebUI),
        ("non_ai_software", TargetType::WebUI),
        ("plain_text", TargetType::WebUI),
        ("swarm_json", TargetType::SwarmUI),
        ("invokeai_json", TargetType::WebUI),
    ]),
    ("png_ztxt/parameters", &[
        ("novelai_json", TargetType::WebUI),
        ("novelai_pack", TargetType::WebUI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::WebUI),
        ("draw_things", TargetType::WebUI),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::WebUI),
        ("non_ai_software", TargetType::WebUI),
        ("plain_text", TargetType::WebUI),
        ("swarm_json", TargetType::SwarmUI),
        ("invokeai_json", TargetType::WebUI),
    ]),
    ("png_exif/UserComment", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::NovelAI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("png_exif/ImageDescription", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::ComfyUI),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("png_exif/Make", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::ComfyUI),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("png_exif/Software", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("png_xmp/CreatorTool", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("png_xmp/UserComment", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::NovelAI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::WebUI),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("png_stealth", &[
        ("novelai_json", TargetType::NovelAI),
        ("novelai_pack", TargetType::NovelAI),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::ComfyUI),
        ("draw_things", TargetType::NovelAI),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::NovelAI),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("png_trailing", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("png_unproven", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("jpeg_exif/UserComment", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::NovelAI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("jpeg_exif/ImageDescription", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::ComfyUI),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("jpeg_exif/Make", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::ComfyUI),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("jpeg_exif/Model", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::ComfyUI),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::SwarmUI),
        ("invokeai_json", TargetType::None),
    ]),
    ("jpeg_exif/Software", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("jpeg_xmp/CreatorTool", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("jpeg_com/no_marker", &[
        ("novelai_json", TargetType::NovelAI),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::ComfyUI),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::SwarmUI),
        ("invokeai_json", TargetType::None),
    ]),
    ("jpeg_com/both_markers", &[
        ("novelai_json", TargetType::NovelAI),
        ("novelai_pack", TargetType::WebUI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::ComfyUI),
        ("draw_things", TargetType::WebUI),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::WebUI),
        ("non_ai_software", TargetType::WebUI),
        ("plain_text", TargetType::WebUI),
        ("swarm_json", TargetType::SwarmUI),
        ("invokeai_json", TargetType::WebUI),
    ]),
    ("jpeg_com/one_marker", &[
        ("novelai_json", TargetType::NovelAI),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::ComfyUI),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::SwarmUI),
        ("invokeai_json", TargetType::None),
    ]),
    ("webp_exif/UserComment", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::NovelAI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("webp_xmp/CreatorTool", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("av_mp4meta/prompt", &[
        ("novelai_json", TargetType::ComfyUI),
        ("novelai_pack", TargetType::ComfyUI),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::ComfyUI),
        ("draw_things", TargetType::ComfyUI),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::ComfyUI),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::ComfyUI),
        ("invokeai_json", TargetType::ComfyUI),
    ]),
    ("av_mp4meta/parameters", &[
        ("novelai_json", TargetType::WebUI),
        ("novelai_pack", TargetType::WebUI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::WebUI),
        ("draw_things", TargetType::WebUI),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::WebUI),
        ("non_ai_software", TargetType::WebUI),
        ("plain_text", TargetType::WebUI),
        ("swarm_json", TargetType::SwarmUI),
        ("invokeai_json", TargetType::WebUI),
    ]),
    ("av_mp4xmp/UserComment", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::NovelAI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::WebUI),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("av_matroska/comment", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("av_flac/parameters", &[
        ("novelai_json", TargetType::WebUI),
        ("novelai_pack", TargetType::WebUI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::WebUI),
        ("draw_things", TargetType::WebUI),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::WebUI),
        ("non_ai_software", TargetType::WebUI),
        ("plain_text", TargetType::WebUI),
        ("swarm_json", TargetType::SwarmUI),
        ("invokeai_json", TargetType::WebUI),
    ]),
    ("av_flac/software", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("av_id3/parameters", &[
        ("novelai_json", TargetType::WebUI),
        ("novelai_pack", TargetType::WebUI),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::WebUI),
        ("draw_things", TargetType::WebUI),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::WebUI),
        ("non_ai_software", TargetType::WebUI),
        ("plain_text", TargetType::WebUI),
        ("swarm_json", TargetType::SwarmUI),
        ("invokeai_json", TargetType::WebUI),
    ]),
    ("av_riff/ICMT", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("av_gif/comment", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::WebUI),
        ("comfy_version", TargetType::ComfyUI),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::None),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
    ("av_gifxmp/CreatorTool", &[
        ("novelai_json", TargetType::None),
        ("novelai_pack", TargetType::None),
        ("a1111", TargetType::None),
        ("comfy_version", TargetType::None),
        ("comfy_json", TargetType::None),
        ("draw_things", TargetType::None),
        ("midjourney", TargetType::WebUI),
        ("generic_json", TargetType::None),
        ("non_ai_software", TargetType::None),
        ("plain_text", TargetType::None),
        ("swarm_json", TargetType::None),
        ("invokeai_json", TargetType::None),
    ]),
];

/// 行列の全セル（担体 × ペイロード）が期待判定と一致すること。
/// 表に無いセル・余分なセルがあれば失敗する（セル追加漏れを防ぐ）。
#[test]
fn carrier_payload_matrix_matches_expected() {
    let mut mismatches = Vec::new();
    for carrier in CARRIERS {
        let cells: ExpectedCells = EXPECTED
            .iter()
            .find(|(key, _)| *key == carrier.key)
            .map(|(_, cells)| *cells)
            .unwrap_or_else(|| panic!("expectation row is missing for carrier: {}", carrier.key));
        for payload in PAYLOADS {
            let expected = cells
                .iter()
                .find(|(key, _)| *key == payload.key)
                .map(|(_, expected)| *expected)
                .unwrap_or_else(|| panic!("expectation cell is missing: {} x {}", carrier.key, payload.key));
            let actual = classify_cell(carrier, payload);
            if actual != expected {
                mismatches.push(format!(
                    "{} x {}: expected {:?}, got {:?}",
                    carrier.key, payload.key, expected, actual
                ));
            }
        }
        assert_eq!(
            cells.len(),
            PAYLOADS.len(),
            "expectation row {} has extra or duplicate cells",
            carrier.key
        );
    }
    for (key, _) in EXPECTED {
        assert!(
            CARRIERS.iter().any(|carrier| carrier.key == *key),
            "expectation row for unknown carrier: {}",
            key
        );
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

/// 行列が担体・ペイロードの一覧を網羅していること（取りこぼし・重複の検出）。
#[test]
fn matrix_lists_are_complete_and_unique() {
    assert_eq!(CARRIERS.len(), 41);
    assert_eq!(PAYLOADS.len(), 12);
    // 担体キー・ペイロードキーの一意性。
    let mut carrier_keys: Vec<&str> = CARRIERS.iter().map(|carrier| carrier.key).collect();
    carrier_keys.sort_unstable();
    let carrier_unique = carrier_keys.len();
    carrier_keys.dedup();
    assert_eq!(carrier_unique, carrier_keys.len(), "duplicate carrier key");

    let mut payload_keys: Vec<&str> = PAYLOADS.iter().map(|payload| payload.key).collect();
    payload_keys.sort_unstable();
    let payload_unique = payload_keys.len();
    payload_keys.dedup();
    assert_eq!(payload_unique, payload_keys.len(), "duplicate payload key");

    // EXPECTED の行数とキーの一意性。
    assert_eq!(EXPECTED.len(), CARRIERS.len(), "EXPECTED must have one row per carrier");
    let mut expected_keys: Vec<&str> = EXPECTED.iter().map(|(key, _)| *key).collect();
    expected_keys.sort_unstable();
    let expected_unique = expected_keys.len();
    expected_keys.dedup();
    assert_eq!(expected_unique, expected_keys.len(), "duplicate EXPECTED row");

    // 各行のセルキーの一意性と、ペイロードの完全な網羅。
    for (carrier_key, cells) in EXPECTED {
        let mut cell_keys: Vec<&str> = cells.iter().map(|(key, _)| *key).collect();
        cell_keys.sort_unstable();
        let cell_unique = cell_keys.len();
        cell_keys.dedup();
        assert_eq!(cell_unique, cell_keys.len(), "duplicate cell in row {carrier_key}");
        for payload_key in &payload_keys {
            assert!(
                cells.iter().any(|(key, _)| key == payload_key),
                "missing cell: {carrier_key} x {payload_key}"
            );
        }
    }
    for carrier in CARRIERS {
        assert!(EXPECTED.iter().any(|(key, _)| *key == carrier.key));
    }
}



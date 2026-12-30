//! 判定経路（どの信号で判定したか）の固定。
//!
//! 判定結果だけでなく、発火した信号（強票／弱票の別・担体・キー）を assert する。
//! 競合テストは、競合する両方の信号が個別に発火していることを確認してから結果を固定する。

use super::matrix_tests::{Carrier, Payload, CARRIERS, PAYLOADS};
use super::*;
use std::borrow::Cow;

fn carrier(key: &str) -> &'static Carrier {
    CARRIERS
        .iter()
        .find(|carrier| carrier.key == key)
        .unwrap_or_else(|| panic!("unknown carrier: {key}"))
}

fn payload(key: &str) -> &'static Payload {
    PAYLOADS
        .iter()
        .find(|payload| payload.key == key)
        .unwrap_or_else(|| panic!("unknown payload: {key}"))
}

/// 1 レコードを流した sink。
pub(super) fn sink_of(carrier_key: &str, payload_key: &str) -> ClassifierSink {
    let carrier = carrier(carrier_key);
    let payload = payload(payload_key);
    let record = RecordView {
        source: carrier.source,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(payload.body),
        keyword: carrier.keyword.map(Cow::Borrowed),
        detail: carrier.detail.map(Cow::Borrowed),
    };
    let mut sink = if carrier.av {
        ClassifierSink::with_av()
    } else {
        ClassifierSink::default()
    };
    sink.on_record(&record);
    sink
}

/// 発火している信号の名前（デバッグ用の観測）。
pub(super) fn active_signals(sink: &ClassifierSink) -> Vec<&'static str> {
    let mut names = Vec::new();
    let strong: [(&'static str, bool); 7] = [
        ("sui", sink.sui),
        ("invokeai", sink.invokeai),
        ("easy_diffusion", sink.easy_diffusion),
        ("comfy_strong", sink.comfy_strong),
        ("novelai_strong", sink.novelai_strong),
        ("webui_strong", sink.webui_strong),
        ("webui_medium", sink.webui_medium),
    ];
    for (name, on) in strong {
        if on {
            names.push(name);
        }
    }
    let weak: [(&'static str, bool); 8] = [
        ("weak_webui_steps", sink.weak_webui_steps),
        ("weak_webui_negprompt", sink.weak_webui_negprompt),
        ("weak_webui_stealth_present", sink.weak_webui_stealth_present),
        ("weak_webui_trailing", sink.weak_webui_trailing),
        ("weak_webui_jpeg_com", sink.weak_webui_jpeg_com),
        ("weak_novelai_trailing", sink.weak_novelai_trailing),
        ("weak_novelai_stealth", sink.weak_novelai_stealth),
        ("weak_comfy_recorded", sink.weak_comfy_recorded),
    ];
    for (name, on) in weak {
        if on {
            names.push(name);
        }
    }
    for (name, set) in [
        ("av_weak_webui", &sink.av_weak_webui),
        ("av_weak_novelai", &sink.av_weak_novelai),
        ("av_weak_comfy", &sink.av_weak_comfy),
        ("av_weak_swarm", &sink.av_weak_swarm),
        ("av_weak_invoke", &sink.av_weak_invoke),
    ] {
        if !set.is_empty() {
            names.push(name);
        }
    }
    names
}

/// 担体 × ペイロードの代表セルで「どの信号が立つか」を固定する。
#[test]
fn representative_cells_flag_the_expected_signal() {
    let cases: &[(&str, &str, &[&str])] = &[
        ("png_text/Comment", "novelai_json", &["novelai_strong"]),
        ("png_text/Comment", "novelai_pack", &["novelai_strong"]),
        ("png_text/parameters", "a1111", &["webui_strong"]),
        ("png_text/parameters", "comfy_version", &["comfy_strong"]),
        ("png_text/workflow", "plain_text", &["comfy_strong"]),
        ("png_text/prompt", "comfy_json", &["comfy_strong"]),
        ("png_text/prompt", "plain_text", &[]),
        ("png_text/Software", "midjourney", &["webui_medium"]),
        ("png_text/UserComment", "a1111", &["webui_medium"]),
        ("png_text/UserComment", "novelai_pack", &["novelai_strong"]),
        ("png_text/UserComment", "comfy_version", &["comfy_strong"]),
        ("png_text/AIPromptInformation", "plain_text", &["webui_strong"]),
        ("png_exif/Make", "comfy_json", &["comfy_strong"]),
        ("png_exif/ImageDescription", "comfy_version", &["comfy_strong"]),
        ("png_xmp/CreatorTool", "midjourney", &["webui_medium"]),
        ("png_xmp/UserComment", "draw_things", &["webui_strong"]),
        ("png_stealth", "novelai_json", &["novelai_strong", "weak_webui_stealth_present"]),
        ("png_stealth", "plain_text", &["weak_webui_stealth_present"]),
        ("png_trailing", "a1111", &["weak_webui_trailing"]),
        ("png_unproven", "a1111", &["weak_webui_trailing"]),
        ("jpeg_exif/UserComment", "a1111", &["webui_medium"]),
        ("jpeg_exif/UserComment", "comfy_version", &["comfy_strong"]),
        ("jpeg_exif/Software", "midjourney", &["webui_medium"]),
        ("jpeg_com/no_marker", "novelai_json", &["novelai_strong"]),
        ("jpeg_com/no_marker", "novelai_pack", &[]),
        ("jpeg_com/no_marker", "a1111", &[]),
        ("jpeg_com/no_marker", "comfy_json", &["comfy_strong"]),
        ("jpeg_com/no_marker", "swarm_json", &["sui"]),
        ("jpeg_com/no_marker", "generic_json", &[]),
        ("jpeg_com/no_marker", "draw_things", &[]),
        ("jpeg_com/no_marker", "invokeai_json", &[]),
        ("jpeg_com/both_markers", "a1111", &["webui_medium"]),
        ("jpeg_com/both_markers", "comfy_version", &["comfy_strong"]),
        ("jpeg_com/both_markers", "plain_text", &["webui_medium"]),
        ("jpeg_com/both_markers", "comfy_json", &["comfy_strong"]),
        ("jpeg_com/both_markers", "swarm_json", &["sui"]),
        ("jpeg_com/both_markers", "generic_json", &["webui_medium"]),
        ("jpeg_com/both_markers", "draw_things", &["webui_medium"]),
        ("jpeg_com/both_markers", "invokeai_json", &["webui_medium"]),
        ("jpeg_com/one_marker", "a1111", &["weak_webui_jpeg_com"]),
        ("jpeg_com/one_marker", "comfy_json", &["comfy_strong"]),
        ("jpeg_com/one_marker", "swarm_json", &["sui"]),
        ("jpeg_com/one_marker", "generic_json", &["weak_webui_jpeg_com"]),
        ("jpeg_com/one_marker", "draw_things", &["weak_webui_jpeg_com"]),
        ("jpeg_com/one_marker", "invokeai_json", &["weak_webui_jpeg_com"]),
        ("av_mp4meta/prompt", "comfy_json", &["comfy_strong"]),
        ("av_mp4meta/parameters", "a1111", &["webui_strong"]),
        ("av_matroska/comment", "a1111", &["webui_medium"]),
        ("av_flac/software", "midjourney", &["webui_medium"]),
        // AV XMP の CreatorTool は他 AI 名でも webui_strong（画像 XMP の同アームは webui_medium）。
        // 判定結果（WebUI）は同じで、信号の強さだけが異なる（現行挙動として固定）。
        ("av_gifxmp/CreatorTool", "midjourney", &["webui_strong"]),
    ];
    for (carrier_key, payload_key, expected) in cases {
        let sink = sink_of(carrier_key, payload_key);
        assert_eq!(
            active_signals(&sink),
            *expected,
            "{carrier_key} x {payload_key}"
        );
    }
}

/// 代表セルでは発火しない弱票 4 種（negprompt / novelai_trailing / novelai_stealth /
/// comfy_recorded）の信号を個別に固定する。
#[test]
fn remaining_weak_signals_are_pinned() {
    let cases: &[(&str, Source, Option<&str>, &str, &[&str])] = &[
        // Negative prompt: のみ → 弱票（negprompt）。
        (
            "negprompt",
            Source::JpegExif,
            Some("UserComment"),
            "a cat\nNegative prompt: blur",
            &["weak_webui_negprompt"],
        ),
        // Trailing に novelai の語 → weak_novelai_trailing。
        (
            "trailing novelai",
            Source::Trailing,
            None,
            "novelai style",
            &["weak_novelai_trailing"],
        ),
        // Stealth に novelai の語（構造化 JSON でない）→ weak_novelai_stealth + 存在票。
        (
            "stealth novelai",
            Source::PngStealth,
            None,
            "novelai style, best quality",
            &["weak_webui_stealth_present", "weak_novelai_stealth"],
        ),
        // UserComment に "workflow"（引用符付き）→ weak_comfy_recorded（記録のみ）。
        (
            "comfy recorded",
            Source::JpegExif,
            Some("UserComment"),
            "the \"workflow\" is described here",
            &["weak_comfy_recorded"],
        ),
    ];
    for (name, source, keyword, body, expected) in cases {
        let record = RecordView {
            source: *source,
            label: Cow::Borrowed("test"),
            body: Cow::Borrowed(body),
            keyword: keyword.map(Cow::Borrowed),
            detail: None,
        };
        let mut sink = ClassifierSink::default();
        sink.on_record(&record);
        assert_eq!(active_signals(&sink), *expected, "{name}");
        assert_eq!(sink.decide(), None, "{name}");
    }
}

/// 未知の detail 値は COM で何の信号も立てない。
#[test]
fn unknown_comment_detail_flags_nothing() {
    let record = RecordView {
        source: Source::JpegComment,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(
            r#"{"prompt": "a cat", "uc": "lowres", "steps": 28, "sampler": "k_euler", "sm": true}"#,
        ),
        keyword: None,
        detail: Some(Cow::Borrowed("future-marker")),
    };
    let mut sink = ClassifierSink::default();
    sink.on_record(&record);
    assert!(active_signals(&sink).is_empty(), "{:?}", active_signals(&sink));
    assert_eq!(sink.decide(), None);
}

/// 競合: WebUI 強と NovelAI 強。両方が発火していることを確認してから NovelAI を固定する。
#[test]
fn conflict_webui_strong_and_novelai_strong() {
    let webui = sink_of("png_text/AIPromptInformation", "plain_text");
    assert_eq!(active_signals(&webui), vec!["webui_strong"]);
    let novelai = sink_of("jpeg_com/no_marker", "novelai_json");
    assert_eq!(active_signals(&novelai), vec!["novelai_strong"]);
    // 両レコードを流す。
    let mut sink = ClassifierSink::default();
    for (carrier_key, payload_key) in [
        ("png_text/AIPromptInformation", "plain_text"),
        ("jpeg_com/no_marker", "novelai_json"),
    ] {
        let carrier = carrier(carrier_key);
        let payload = payload(payload_key);
        sink.on_record(&RecordView {
            source: carrier.source,
            label: Cow::Borrowed("test"),
            body: Cow::Borrowed(payload.body),
            keyword: carrier.keyword.map(Cow::Borrowed),
            detail: carrier.detail.map(Cow::Borrowed),
        });
    }
    assert_eq!(
        active_signals(&sink),
        vec!["novelai_strong", "webui_strong"]
    );
    assert_eq!(sink.decide(), Some(TargetType::NovelAI));
}

/// 競合: ComfyUI 強と NovelAI 強。両方発火のうえ ComfyUI を固定する。
#[test]
fn conflict_comfy_strong_and_novelai_strong() {
    let comfy = sink_of("png_text/parameters", "comfy_version");
    assert_eq!(active_signals(&comfy), vec!["comfy_strong"]);
    let novelai = sink_of("jpeg_com/no_marker", "novelai_json");
    assert_eq!(active_signals(&novelai), vec!["novelai_strong"]);
    let mut sink = ClassifierSink::default();
    for (source, keyword, body) in [
        (Source::PngText, Some("parameters"), payload("comfy_version").body),
        (Source::JpegComment, None, payload("novelai_json").body),
    ] {
        sink.on_record(&RecordView {
            source,
            label: Cow::Borrowed("test"),
            body: Cow::Borrowed(body),
            keyword: keyword.map(Cow::Borrowed),
            detail: None,
        });
    }
    assert_eq!(
        active_signals(&sink),
        vec!["comfy_strong", "novelai_strong"]
    );
    assert_eq!(sink.decide(), Some(TargetType::ComfyUI));
}

/// 競合: SwarmUI 強（sui）と ComfyUI 強と NovelAI 強。3 つとも発火して SwarmUI を固定する。
#[test]
fn conflict_swarm_comfy_and_novelai_strong() {
    let swarm = sink_of("png_text/parameters", "a1111");
    assert!(active_signals(&swarm).contains(&"webui_strong"));
    let mut sink = ClassifierSink::default();
    sink.on_record(&RecordView {
        source: Source::PngText,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(r#"{"prompt": "a cat"}"#),
        keyword: Some(Cow::Borrowed("sui_image_params")),
        detail: None,
    });
    assert_eq!(active_signals(&sink), vec!["sui"]);
    sink.on_record(&RecordView {
        source: Source::PngText,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(payload("comfy_json").body),
        keyword: Some(Cow::Borrowed("workflow")),
        detail: None,
    });
    sink.on_record(&RecordView {
        source: Source::JpegComment,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(payload("novelai_json").body),
        keyword: None,
        detail: None,
    });
    assert_eq!(
        active_signals(&sink),
        vec!["sui", "comfy_strong", "novelai_strong"]
    );
    assert_eq!(sink.decide(), Some(TargetType::SwarmUI));
}

/// 競合: InvokeAI 強と ComfyUI 強 → InvokeAI。
#[test]
fn conflict_invokeai_strong_and_comfy_strong() {
    let invoke = sink_of("av_matroska/comment", "a1111");
    assert_eq!(active_signals(&invoke), vec!["webui_medium"]);
    let mut sink = ClassifierSink::default();
    sink.on_record(&RecordView {
        source: Source::PngText,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(r#"{"prompt": "a cat"}"#),
        keyword: Some(Cow::Borrowed("invokeai_metadata")),
        detail: None,
    });
    sink.on_record(&RecordView {
        source: Source::PngText,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(payload("comfy_json").body),
        keyword: Some(Cow::Borrowed("workflow")),
        detail: None,
    });
    assert_eq!(
        active_signals(&sink),
        vec!["invokeai", "comfy_strong"]
    );
    assert_eq!(sink.decide(), Some(TargetType::InvokeAI));
}

/// 競合: WebUI 中（両マーカー）と NovelAI 強 → NovelAI。
#[test]
fn conflict_webui_medium_and_novelai_strong() {
    let medium = sink_of("jpeg_com/both_markers", "a1111");
    assert_eq!(active_signals(&medium), vec!["webui_medium"]);
    let novelai = sink_of("jpeg_com/no_marker", "novelai_json");
    assert_eq!(active_signals(&novelai), vec!["novelai_strong"]);
    let mut sink = ClassifierSink::default();
    sink.on_record(&RecordView {
        source: Source::JpegComment,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(payload("a1111").body),
        keyword: None,
        detail: Some(Cow::Borrowed(JPEG_COM_A1111_BOTH_MARKERS)),
    });
    sink.on_record(&RecordView {
        source: Source::JpegComment,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(payload("novelai_json").body),
        keyword: None,
        detail: None,
    });
    assert_eq!(
        active_signals(&sink),
        vec!["novelai_strong", "webui_medium"]
    );
    assert_eq!(sink.decide(), Some(TargetType::NovelAI));
}

/// 弱票の複合: 片マーカー弱票と Steps 弱票はそれぞれ単独では確定せず、併存で WebUI になる。
#[test]
fn conflict_weak_votes_need_each_other() {
    let jpeg_com_weak = sink_of("jpeg_com/one_marker", "a1111");
    assert_eq!(active_signals(&jpeg_com_weak), vec!["weak_webui_jpeg_com"]);
    assert_eq!(jpeg_com_weak.decide(), None);
    let steps_weak = sink_of("jpeg_exif/UserComment", "a1111");
    // a1111 は両マーカーなので medium。Steps のみの本文は別途用意する。
    assert_eq!(active_signals(&steps_weak), vec!["webui_medium"]);
    let mut steps_only = ClassifierSink::default();
    steps_only.on_record(&RecordView {
        source: Source::JpegExif,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed("a cat\nSteps: 20"),
        keyword: Some(Cow::Borrowed("UserComment")),
        detail: None,
    });
    assert_eq!(active_signals(&steps_only), vec!["weak_webui_steps"]);
    assert_eq!(steps_only.decide(), None);
    // 併存で 2 票 → WebUI。
    let mut combined = ClassifierSink::default();
    combined.on_record(&RecordView {
        source: Source::JpegComment,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed("Steps: 20 photo comment"),
        keyword: None,
        detail: Some(Cow::Borrowed(JPEG_COM_A1111_ONE_MARKER)),
    });
    combined.on_record(&RecordView {
        source: Source::JpegExif,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed("a cat\nSteps: 20"),
        keyword: Some(Cow::Borrowed("UserComment")),
        detail: None,
    });
    assert_eq!(
        active_signals(&combined),
        vec!["weak_webui_steps", "weak_webui_jpeg_com"]
    );
    assert_eq!(combined.decide(), Some(TargetType::WebUI));
}

/// 競合: COM の SwarmUI JSON（sui）と NovelAI JSON（novelai_strong）。
/// 両方が個別に発火していることを確認してから、SwarmUI 優先を固定する。
#[test]
fn conflict_jpeg_comment_swarm_json_and_novelai_json() {
    let swarm = sink_of("jpeg_com/no_marker", "swarm_json");
    assert_eq!(active_signals(&swarm), vec!["sui"]);
    let novelai = sink_of("jpeg_com/no_marker", "novelai_json");
    assert_eq!(active_signals(&novelai), vec!["novelai_strong"]);
    let mut sink = ClassifierSink::default();
    for payload_key in ["swarm_json", "novelai_json"] {
        sink.on_record(&RecordView {
            source: Source::JpegComment,
            label: Cow::Borrowed("test"),
            body: Cow::Borrowed(payload(payload_key).body),
            keyword: None,
            detail: None,
        });
    }
    assert_eq!(active_signals(&sink), vec!["sui", "novelai_strong"]);
    assert_eq!(sink.decide(), Some(TargetType::SwarmUI));
}

/// 競合: COM の ComfyUI JSON（comfy_strong）と WebUI 強。
/// 両方が個別に発火していることを確認してから、ComfyUI を固定する。
#[test]
fn conflict_jpeg_comment_comfy_json_and_webui_strong() {
    let comfy = sink_of("jpeg_com/no_marker", "comfy_json");
    assert_eq!(active_signals(&comfy), vec!["comfy_strong"]);
    let webui = sink_of("png_text/AIPromptInformation", "plain_text");
    assert_eq!(active_signals(&webui), vec!["webui_strong"]);
    let mut sink = ClassifierSink::default();
    for (source, keyword, body) in [
        (Source::JpegComment, None, payload("comfy_json").body),
        (
            Source::PngText,
            Some("AIPromptInformation"),
            payload("plain_text").body,
        ),
    ] {
        sink.on_record(&RecordView {
            source,
            label: Cow::Borrowed("test"),
            body: Cow::Borrowed(body),
            keyword: keyword.map(Cow::Borrowed),
            detail: None,
        });
    }
    assert_eq!(active_signals(&sink), vec!["comfy_strong", "webui_strong"]);
    assert_eq!(sink.decide(), Some(TargetType::ComfyUI));
}

/// 単一本文のハイブリッド JSON は、該当する形式のシグナルをすべて立て、
/// 別レコードで各形式が立つ競合と同じ優先順位（SwarmUI > ComfyUI > NovelAI）で決まる。
#[test]
fn jpeg_comment_hybrid_json_raises_all_matching_signals() {
    let cases: [(&str, &[&str], TargetType); 3] = [
        (
            r#"{"sui_image_params":{"prompt":"cat"},"steps":28,"sm":true}"#,
            &["sui", "novelai_strong"],
            TargetType::SwarmUI,
        ),
        (
            r#"{"nodes":[],"links":[],"sui_image_params":{"prompt":"cat"}}"#,
            &["sui", "comfy_strong"],
            TargetType::SwarmUI,
        ),
        (
            r#"{"nodes":[],"links":[],"steps":28,"sm":true}"#,
            &["comfy_strong", "novelai_strong"],
            TargetType::ComfyUI,
        ),
    ];
    for (body, expected_signals, expected_target) in cases {
        let mut sink = ClassifierSink::default();
        sink.on_record(&RecordView {
            source: Source::JpegComment,
            label: Cow::Borrowed("test"),
            body: Cow::Borrowed(body),
            keyword: None,
            detail: None,
        });
        assert_eq!(active_signals(&sink), expected_signals, "{body}");
        assert_eq!(sink.decide(), Some(expected_target), "{body}");
    }
}

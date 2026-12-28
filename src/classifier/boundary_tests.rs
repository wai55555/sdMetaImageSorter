//! 負例・境界・複合・性質テスト。
//!
//! 分類の規則は変えず、現行挙動（未対応を含む）を固定する。

use super::matrix_tests::{CARRIERS, PAYLOADS};
use super::signal_tests::active_signals;
use super::*;
use std::borrow::Cow;

fn classify_refs(records: &[&RecordView<'_>], av: bool) -> ClassifierSink {
    let mut sink = if av {
        ClassifierSink::with_av()
    } else {
        ClassifierSink::default()
    };
    for record in records {
        sink.on_record(record);
    }
    sink
}

fn classify_records(records: &[RecordView<'_>], av: bool) -> ClassifierSink {
    let mut sink = if av {
        ClassifierSink::with_av()
    } else {
        ClassifierSink::default()
    };
    for record in records {
        sink.on_record(record);
    }
    sink
}

fn com_record<'a>(body: &'a str, detail: Option<&'a str>) -> RecordView<'a> {
    RecordView {
        source: Source::JpegComment,
        label: Cow::Borrowed("JPEG Comment"),
        body: Cow::Borrowed(body),
        keyword: None,
        detail: detail.map(Cow::Borrowed),
    }
}

fn png_text<'a>(keyword: &'a str, body: &'a str) -> RecordView<'a> {
    RecordView {
        source: Source::PngText,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(body),
        keyword: Some(Cow::Borrowed(keyword)),
        detail: None,
    }
}

fn exif<'a>(keyword: &'a str, body: &'a str) -> RecordView<'a> {
    RecordView {
        source: Source::JpegExif,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(body),
        keyword: Some(Cow::Borrowed(keyword)),
        detail: None,
    }
}

fn strong_signals(sink: &ClassifierSink) -> Vec<&'static str> {
    let all = active_signals(sink);
    let strong = [
        "sui",
        "invokeai",
        "easy_diffusion",
        "comfy_strong",
        "novelai_strong",
        "webui_strong",
    ];
    all.into_iter().filter(|name| strong.contains(name)).collect()
}

// ---- 負例 ----

/// 汎用 JSON・Draw Things 形式 JSON・固有キーなしの NovelAI 風 JSON は COM で強票にならない。
#[test]
fn generic_and_draw_things_json_are_not_strong_votes_in_jpeg_comments() {
    let bodies = [
        r#"{"seed": 1, "steps": 20}"#,
        r#"{"c": "a cat", "uc": "blur", "steps": 20, "sampler": "euler", "seed": 1}"#,
        r#"{"prompt": "a cat", "uc": "lowres", "steps": 28, "sampler": "k_euler", "seed": 1}"#,
        r#"{"Comment": "{}", "Description": "a cat", "seed": 1, "steps": 20}"#,
        r#"{"foo": "bar"}"#,
    ];
    for body in bodies {
        for detail in [None, Some(JPEG_COM_A1111_ONE_MARKER)] {
            let sink = classify_records(&[com_record(body, detail)], false);
            assert!(
                strong_signals(&sink).is_empty(),
                "{body} (detail={detail:?}): {:?}",
                active_signals(&sink)
            );
            assert_eq!(sink.decide(), None, "{body}");
        }
        // 両マーカー印は中シグナル（WebUI 中）のみで、強票にはならない。
        let sink = classify_records(&[com_record(body, Some(JPEG_COM_A1111_BOTH_MARKERS))], false);
        assert!(strong_signals(&sink).is_empty(), "{body}");
        assert_eq!(sink.decide(), Some(TargetType::WebUI), "{body}");
    }
}

/// 非AIソフト名のみの Software は票にならない（画像・AV とも）。
#[test]
fn non_ai_software_names_raise_no_signal() {
    let names = [
        "Adobe Photoshop 25.0",
        "Celsys Studio Tool",
        "Adobe ImageReady",
        "GIMP 2.10",
        "Paint Tool SAI",
    ];
    for name in names {
        let image = classify_records(&[exif("Software", name)], false);
        assert!(active_signals(&image).is_empty(), "image {name}: {:?}", active_signals(&image));
        let av = classify_records(
            &[RecordView {
                source: Source::FlacComment,
                label: Cow::Borrowed("test"),
                body: Cow::Borrowed(name),
                keyword: Some(Cow::Borrowed("software")),
                detail: None,
            }],
            true,
        );
        assert!(active_signals(&av).is_empty(), "av {name}: {:?}", active_signals(&av));
        let creator = classify_records(
            &[RecordView {
                source: Source::PngXmp,
                label: Cow::Borrowed("test"),
                body: Cow::Borrowed(name),
                keyword: Some(Cow::Borrowed("CreatorTool")),
                detail: None,
            }],
            false,
        );
        assert!(active_signals(&creator).is_empty(), "creator {name}: {:?}", active_signals(&creator));
    }
    // NovelAI 以外の AI ツール名は中シグナル（WebUI）。
    let midjourney = classify_records(&[exif("Software", "Midjourney")], false);
    assert_eq!(active_signals(&midjourney), vec!["webui_medium"]);
    let novelai = classify_records(&[exif("Software", "NovelAI")], false);
    assert_eq!(active_signals(&novelai), vec!["novelai_strong"]);
}

/// 存在だけの Software / XMP description は分類に使わない。
#[test]
fn existence_only_carriers_do_not_classify() {
    // Software の存在だけでは分類しない。
    for body in ["", "  "] {
        let sink = classify_records(&[exif("Software", body)], false);
        assert!(active_signals(&sink).is_empty(), "Software={body:?}");
    }
    // XMP description / title は分類に使わない。
    for keyword in ["description", "title"] {
        let sink = classify_records(
            &[RecordView {
                source: Source::PngXmp,
                label: Cow::Borrowed("test"),
                body: Cow::Borrowed("a caption"),
                keyword: Some(Cow::Borrowed(keyword)),
                detail: None,
            }],
            false,
        );
        assert!(active_signals(&sink).is_empty(), "{keyword}");
    }
    // XMP の存在だけ（C2PA 宣言など）でも分類しない。
    let sink = classify_records(
        &[RecordView {
            source: Source::C2pa,
            label: Cow::Borrowed("C2PA Manifest"),
            body: Cow::Borrowed(r#"{"claim_generator":"test"}"#),
            keyword: None,
            detail: None,
        }],
        false,
    );
    assert!(active_signals(&sink).is_empty());
}

// ---- 境界 ----

/// NovelAI 設定 JSON の COM 検証で、固有キーの個数と設定キーの個数の境界。
#[test]
fn novelai_key_count_boundaries_in_jpeg_comments() {
    // 設定キー 1（固有）→ 不成立。
    assert_eq!(classify_records(&[com_record(r#"{"sm": true}"#, None)], false).decide(), None);
    // 設定キー 1（汎用）→ 不成立。
    assert_eq!(classify_records(&[com_record(r#"{"seed": 1}"#, None)], false).decide(), None);
    // 設定キー 2（汎用のみ）→ 不成立。
    assert_eq!(
        classify_records(&[com_record(r#"{"seed": 1, "steps": 20}"#, None)], false).decide(),
        None
    );
    // 設定キー 2（固有のみ）→ 成立。
    assert_eq!(
        classify_records(&[com_record(r#"{"sm": true, "sm_dyn": true}"#, None)], false).decide(),
        Some(TargetType::NovelAI)
    );
    // 設定キー 2（汎用 1 + 固有 1）→ 成立。
    assert_eq!(
        classify_records(&[com_record(r#"{"seed": 1, "sm": true}"#, None)], false).decide(),
        Some(TargetType::NovelAI)
    );
    // 設定キー 3（汎用 2 + 固有 1）→ 成立。
    assert_eq!(
        classify_records(
            &[com_record(r#"{"seed": 1, "steps": 20, "n_samples": 1}"#, None)],
            false
        )
        .decide(),
        Some(TargetType::NovelAI)
    );
    // 固有キー 3（汎用 0）→ 成立。
    assert_eq!(
        classify_records(
            &[com_record(r#"{"noise_schedule": "karras", "cfg_rescale": 0, "n_samples": 1}"#, None)],
            false
        )
        .decide(),
        Some(TargetType::NovelAI)
    );
}

/// 値の型・内容は検証されない（キーの存在だけで判定する）ことを明示的に固定する。
#[test]
fn novelai_key_presence_does_not_validate_values() {
    // 値が型違い・空・null でもキーが存在すれば成立する。
    let bodies = [
        r#"{"sm": "yes", "sm_dyn": null}"#,
        r#"{"sm": "", "sm_dyn": 0}"#,
        r#"{"noise_schedule": null, "n_samples": false, "cfg_rescale": []}"#,
        r#"{"seed": "not a number", "sm": {"nested": true}}"#,
    ];
    for body in bodies {
        let sink = classify_records(&[com_record(body, None)], false);
        assert_eq!(sink.decide(), Some(TargetType::NovelAI), "{body}: {:?}", active_signals(&sink));
    }
    // 空の本文・空白のみは何も立たない。
    for body in ["", "   \n\t "] {
        let sink = classify_records(&[com_record(body, None)], false);
        assert!(active_signals(&sink).is_empty(), "{body:?}");
    }
    // 数値の境界値（0 / 負 / 巨大）でも判定は変わらない。
    for value in ["0", "-1", "4294967296", "1e308"] {
        let body = format!(r#"{{"steps": {value}, "sm": true}}"#);
        assert_eq!(
            classify_records(&[com_record(&body, None)], false).decide(),
            Some(TargetType::NovelAI),
            "{body}"
        );
    }
    // AV の parameters は空本文を強票にしない（AV 経路の非対称を固定）。
    let av_empty = classify_records(
        &[RecordView {
            source: Source::Mp4Meta,
            label: Cow::Borrowed("test"),
            body: Cow::Borrowed(""),
            keyword: Some(Cow::Borrowed("parameters")),
            detail: None,
        }],
        true,
    );
    assert!(active_signals(&av_empty).is_empty());
    // 画像の parameters は空本文でも webui_strong（現行挙動）。
    let image_empty = classify_records(&[png_text("parameters", "")], false);
    assert_eq!(active_signals(&image_empty), vec!["webui_strong"]);
}

/// 走査窓（64KiB）の境界: 設定行が窓内に収まれば検出し、窓外なら検出しない。
#[test]
fn version_window_boundaries() {
    let setting = "Steps: 20, Version: ComfyUI";
    // 先頭窓（UserComment）: 設定行 + 改行がちょうど 64KiB に収まる → 検出。
    let mut fits = "x".repeat(TEXT_SCAN_LIMIT - setting.len() - 2);
    fits.push('\n');
    fits.push_str(setting);
    fits.push('\n');
    assert_eq!(fits.len(), TEXT_SCAN_LIMIT);
    let sink = classify_records(&[exif("UserComment", &fits)], false);
    assert_eq!(sink.comfy_strong, true, "{:?}", active_signals(&sink));
    // 総長 +1（改行のみ 1 バイトずらす）と、設定行が窓内で未終端になるため検出しない。
    let mut cut = "x".repeat(TEXT_SCAN_LIMIT - setting.len());
    cut.push('\n');
    cut.push_str(setting);
    assert_eq!(cut.len(), TEXT_SCAN_LIMIT + 1);
    let sink = classify_records(&[exif("UserComment", &cut)], false);
    assert!(!sink.comfy_strong, "{:?}", active_signals(&sink));
    // 総長がちょうど +0（収まる）なら検出する（比較対象）。
    let mut fits2 = "x".repeat(TEXT_SCAN_LIMIT - setting.len() - 1);
    fits2.push('\n');
    fits2.push_str(setting);
    assert_eq!(fits2.len(), TEXT_SCAN_LIMIT);
    let sink = classify_records(&[exif("UserComment", &fits2)], false);
    assert!(sink.comfy_strong, "{:?}", active_signals(&sink));

    // 末尾窓（parameters）: 設定行の後に 64KiB を超える付加行があると取りこぼす。
    let mut tail_lost = setting.to_string();
    tail_lost.push_str(", Hashes: {}");
    tail_lost.push('\n');
    tail_lost.push_str(&"z".repeat(TEXT_SCAN_LIMIT));
    let sink = classify_records(&[png_text("parameters", &tail_lost)], false);
    assert!(!sink.comfy_strong, "expected WebUI (version outside tail window)");
    assert_eq!(sink.decide(), Some(TargetType::WebUI));
    // 末尾窓の境界: 設定行の先頭が窓の先頭に一致する長さ（ちょうど）なら検出する。
    let tail_line = format!("{}, Hashes: {{}}", setting);
    // 設定行（+ 末尾改行なし）がちょうど 64KiB になるよう 'x' を足す。
    let padded_len = TEXT_SCAN_LIMIT;
    let mut padded_setting = String::from("Steps: 20, Version: ComfyUI, Hashes: {}");
    padded_setting.push_str(&"x".repeat(padded_len - padded_setting.len()));
    let mut tail_exact = "p".repeat(11);
    tail_exact.push('\n');
    tail_exact.push_str(&padded_setting);
    assert_eq!(padded_setting.len(), TEXT_SCAN_LIMIT);
    let sink = classify_records(&[png_text("parameters", &tail_exact)], false);
    assert!(sink.comfy_strong, "exact tail boundary: {:?}", active_signals(&sink));
    // 1 バイト長くすると設定行の先頭が窓の外へ出て、部分行として捨てられ検出しない。
    let mut tail_plus_one = "p".repeat(11);
    tail_plus_one.push('\n');
    tail_plus_one.push_str(&padded_setting);
    tail_plus_one.push('x');
    let sink = classify_records(&[png_text("parameters", &tail_plus_one)], false);
    assert!(!sink.comfy_strong, "tail +1 boundary: {:?}", active_signals(&sink));
    // 1 バイト短くすると設定行は窓内に収まり検出する（部分行の改行は落とされる）。
    let mut tail_minus_one = "p".repeat(11);
    tail_minus_one.push('\n');
    tail_minus_one.push_str(&padded_setting[..padded_setting.len() - 1]);
    let sink = classify_records(&[png_text("parameters", &tail_minus_one)], false);
    assert!(sink.comfy_strong, "tail -1 boundary: {:?}", active_signals(&sink));
    let _ = tail_line;
}

/// 巨大な本文でも COM の NovelAI JSON は本文全体で判定する（窓の制限なし）。
#[test]
fn huge_comment_json_is_judged_on_the_whole_body() {
    let json = format!(
        r#"{{"prompt": "{}", "uc": "lowres", "steps": 28, "sm": true, "sm_dyn": true}}"#,
        "a".repeat(TEXT_SCAN_LIMIT * 2)
    );
    let sink = classify_records(&[com_record(&json, None)], false);
    assert_eq!(sink.decide(), Some(TargetType::NovelAI));
}

// ---- 複合 ----

/// 片マーカー弱票同士は同種 1 票に畳まれ、複合確定しない。
#[test]
fn two_one_marker_weak_votes_do_not_confirm() {
    let a = com_record("Steps: 20 photo comment", Some(JPEG_COM_A1111_ONE_MARKER));
    let b = com_record("another comment", Some(JPEG_COM_A1111_ONE_MARKER));
    let sink = classify_records(&[a, b], false);
    assert_eq!(active_signals(&sink), vec!["weak_webui_jpeg_com"]);
    assert_eq!(sink.decide(), None);
}

/// 弱票＋強票: 弱票と別方向の強票が併存すると強票が勝つ。
#[test]
fn weak_vote_and_strong_vote_compete() {
    let weak = com_record("Steps: 20 photo comment", Some(JPEG_COM_A1111_ONE_MARKER));
    let novelai = RecordView {
        source: Source::PngText,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(r#"{"sm": true, "sm_dyn": true}"#),
        keyword: Some(Cow::Borrowed("Comment")),
        detail: None,
    };
    let sink = classify_records(&[weak.clone(), novelai], false);
    assert_eq!(
        active_signals(&sink),
        vec!["novelai_strong", "weak_webui_jpeg_com"]
    );
    assert_eq!(sink.decide(), Some(TargetType::NovelAI));
    // 弱票 + WebUI 強 → WebUI。
    let strong_webui = png_text("AIPromptInformation", "a cat");
    let sink = classify_records(&[weak, strong_webui], false);
    assert_eq!(sink.decide(), Some(TargetType::WebUI));
}

/// 同一担体内に複数ペイロード（A1111 本文 ＋ NovelAI パックの文字列）がある場合は
/// 強いシグナルが勝つ（NovelAI 強 vs WebUI 中 → NovelAI）。
#[test]
fn single_record_with_two_payloads_prefers_the_stronger_signal() {
    let mixed = "{\"Comment\":\"{}\",\"Description\":\"a cat\"}\na cat\nNegative prompt: blur\nSteps: 20";
    let sink = classify_records(&[exif("UserComment", mixed)], false);
    assert_eq!(active_signals(&sink), vec!["novelai_strong", "webui_medium"]);
    assert_eq!(sink.decide(), Some(TargetType::NovelAI));
}

/// 制御文字・NUL パディングを含む本文の扱いを固定する。
#[test]
fn control_characters_in_bodies_are_handled() {
    // JSON の後ろに NUL や制御文字が付くと JSON として解釈されない（現行挙動）。
    for tail in ["\u{0}", "\u{1}\u{1f}"] {
        let body = format!("{{\"sm\": true, \"sm_dyn\": true}}{}", tail);
        let sink = classify_records(&[com_record(&body, None)], false);
        assert!(active_signals(&sink).is_empty(), "{body:?}: {:?}", active_signals(&sink));
    }
    // 設定行の値の後ろの NUL パディングは除去されて検出される。
    let setting_nul = "Steps: 20, Version: ComfyUI\0\0";
    let sink = classify_records(&[png_text("parameters", setting_nul)], false);
    assert_eq!(sink.decide(), Some(TargetType::ComfyUI));
    // CRLF 終端でも検出される。
    let setting_crlf = "Steps: 20, Version: ComfyUI\r\n";
    let sink = classify_records(&[png_text("parameters", setting_crlf)], false);
    assert_eq!(sink.decide(), Some(TargetType::ComfyUI));
}

// ---- 性質 ----

/// レコードの順序を入れ替えても判定と信号集合は変わらない（相異なる 4 件の全順列）。
#[test]
fn record_order_does_not_change_the_result() {
    let records = [
        png_text("UserComment", "a cat\nNegative prompt: blur\nSteps: 20"),
        png_text("AIPromptInformation", "a cat"),
        png_text("workflow", "{}"),
        png_text("parameters", "a cat\nSteps: 20"),
        png_text("Comment", "{\"sm\": true, \"sm_dyn\": true}"),
    ];
    // 相異なる 4 件（添字 0,1,2,4）を選ぶ。
    let chosen = [0usize, 1, 2, 4];
    let baseline_refs: Vec<&RecordView<'_>> = chosen.iter().map(|&i| &records[i]).collect();
    let baseline = classify_refs(&baseline_refs, false);
    // 判定が固定され、信号が複数立つ組み合わせであること（無意味な比較にしない）。
    assert_eq!(baseline.decide(), Some(TargetType::ComfyUI));
    assert!(active_signals(&baseline).len() >= 3, "{:?}", active_signals(&baseline));

    let mut permutations = 0usize;
    for a in 0..chosen.len() {
        for b in 0..chosen.len() {
            if b == a {
                continue;
            }
            for c in 0..chosen.len() {
                if c == a || c == b {
                    continue;
                }
                for d in 0..chosen.len() {
                    if d == a || d == b || d == c {
                        continue;
                    }
                    let order = [chosen[a], chosen[b], chosen[c], chosen[d]];
                    let refs: Vec<&RecordView<'_>> = order.iter().map(|&i| &records[i]).collect();
                    let sink = classify_refs(&refs, false);
                    let order_names: Vec<usize> = order.to_vec();
                    assert_eq!(
                        sink.decide(),
                        baseline.decide(),
                        "decision changed for order {order_names:?}"
                    );
                    assert_eq!(
                        active_signals(&sink),
                        active_signals(&baseline),
                        "signals changed for order {order_names:?}"
                    );
                    permutations += 1;
                }
            }
        }
    }
    assert_eq!(permutations, 24, "全順列を網羅していない");
}

/// レコードを足しても信号は減らない（単調性）。
#[test]
fn adding_records_never_removes_signals() {
    let records = [
        png_text("UserComment", "a cat\nNegative prompt: blur\nSteps: 20"),
        png_text("parameters", "a cat\nSteps: 20, Version: ComfyUI"),
        com_record("{\"sm\": true, \"sm_dyn\": true}", None),
    ];
    for mask in 0u8..(1 << records.len()) {
        let refs: Vec<&RecordView<'_>> = (0..records.len())
            .filter(|&index| mask & (1 << index) != 0)
            .map(|index| &records[index])
            .collect();
        let small = classify_refs(&refs, false);
        for next in 0..records.len() {
            let mut extended = refs.clone();
            extended.push(&records[next]);
            let large = classify_refs(&extended, false);
            for name in active_signals(&small) {
                assert!(
                    active_signals(&large).contains(&name),
                    "mask={mask:b} + record {next} lost signal {name}"
                );
            }
        }
    }
}

/// 素材一覧の全セルを対象に、汎用 JSON を渡しても COM では強票が出ないことを網羅確認する。
#[test]
fn generic_json_never_raises_strong_signals_in_com_cells() {
    let payload = PAYLOADS.iter().find(|p| p.key == "generic_json").unwrap();
    for carrier in CARRIERS.iter().filter(|c| c.source == Source::JpegComment) {
        let record = RecordView {
            source: carrier.source,
            label: Cow::Borrowed("test"),
            body: Cow::Borrowed(payload.body),
            keyword: carrier.keyword.map(Cow::Borrowed),
            detail: carrier.detail.map(Cow::Borrowed),
        };
        let sink = classify_records(&[record], false);
        assert!(
            strong_signals(&sink).is_empty(),
            "{}: {:?}",
            carrier.key,
            active_signals(&sink)
        );
    }
}

// ---- 残存 P3 の固定 ----

/// Stealth と AV comment のパック形単独、および COM のパック形＋設定 2 キーの固定。
#[test]
fn pack_form_cells_are_fixed() {
    let pack = r#"{"Comment": "{}", "Description": "a cat"}"#;
    // Stealth のパック形単独 → NovelAI（パック形は is_novelai_json で成立）。
    let stealth = RecordView {
        source: Source::PngStealth,
        label: Cow::Borrowed("Stealth PNG Info"),
        body: Cow::Borrowed(pack),
        keyword: None,
        detail: None,
    };
    let sink = classify_records(&[stealth], false);
    assert_eq!(
        active_signals(&sink),
        vec!["novelai_strong", "weak_webui_stealth_present"]
    );
    assert_eq!(sink.decide(), Some(TargetType::NovelAI));
    // AV comment のパック形単独 → シグナルなし（AV の comment 系は本文マーカーだけ）。
    let av_comment = RecordView {
        source: Source::MatroskaTag,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(pack),
        keyword: Some(Cow::Borrowed("comment")),
        detail: None,
    };
    let sink = classify_records(&[av_comment], true);
    assert!(active_signals(&sink).is_empty(), "{:?}", active_signals(&sink));
    // COM のパック形＋設定キー 2（固有キーなし）→ シグナルなし（固有キー必須）。
    let com_pack2 = r#"{"Comment": "{}", "Description": "a cat", "seed": 1, "steps": 20}"#;
    let sink = classify_records(&[com_record(com_pack2, None)], false);
    assert!(active_signals(&sink).is_empty(), "{:?}", active_signals(&sink));
    // PNG Comment のパック形は成立する。
    let png_comment = png_text("Comment", pack);
    let sink = classify_records(&[png_comment], false);
    assert_eq!(active_signals(&sink), vec!["novelai_strong"]);
}

/// 未証明の AV 弱票: 各レコード単独では確定せず、複合相手の単独 assert も固定する。
#[test]
fn unproven_weak_votes_are_each_alone_insufficient() {
    let params = RecordView {
        source: Source::Mp4Meta,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed(r#"{"sm_dyn": true}"#),
        keyword: Some(Cow::Borrowed("parameters")),
        detail: Some(Cow::Borrowed(AV_FALLBACK_UNPROVEN)),
    };
    let comment = RecordView {
        source: Source::MatroskaTag,
        label: Cow::Borrowed("test"),
        body: Cow::Borrowed("a cat\nSteps: 20"),
        keyword: Some(Cow::Borrowed("comment")),
        detail: Some(Cow::Borrowed(AV_FALLBACK_UNPROVEN)),
    };
    let a = classify_records(&[params.clone()], true);
    assert_eq!(active_signals(&a), vec!["av_weak_webui"]);
    assert_eq!(a.decide(), None);
    let b = classify_records(&[comment.clone()], true);
    assert_eq!(active_signals(&b), vec!["av_weak_webui"]);
    assert_eq!(b.decide(), None);
    // 同方向でも同じ種類（steps）だけでは確定しない。
    let c = classify_records(&[comment.clone(), comment], true);
    assert_eq!(c.decide(), None);
}

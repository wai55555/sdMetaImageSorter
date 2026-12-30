//! 分類段（sorter）のシグナル収集と決定手順。
//!
//! 3層分離の原則（監査 §0）に従い、ここでは `fast_meta` が渡すレコードの
//! 「キー＋値のパターン」だけで判定する。表示ラベルや生成元の推定は使わない。
//! 存在だけのシグナル（Software の有無、XMP の有無）は数えない（REQ-CLS-11／02）。

use std::collections::BTreeSet;

use fast_meta::{
    RecordSink, RecordView, Source, AV_FALLBACK_UNPROVEN, JPEG_COM_A1111_BOTH_MARKERS,
    JPEG_COM_A1111_ONE_MARKER,
};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TargetType {
    ComfyUI,
    WebUI,
    NovelAI,
    SwarmUI,
    InvokeAI,
    None,
}

/// REQ-CLS-10: Software 本文・XMP CreatorTool の照合に使う AI 生成ツール名。
/// 監査 §11-1 の列挙がそのまま初期値。非AIツール名（Adobe／Photoshop／Celsys／
/// ImageReady／GIMP 等）は **入れない**（表に入れないことでシグナル化しない）。
/// 表への追加は、実サンプルでそのツールが当該フィールドに自名を書くことを確認した場合に限る。
/// REQ-INV-01: 分類に使っていない担体の棚卸しは `doc/inventory-261127.md` に固定している
/// （EXIF Make／Artist／XPComment、IPTC Caption/Abstract、XMP title／description、
/// PNG Title／Source 等）。これらを将来分類に使う場合は、§2.2 の強さ定義に従って
/// 値検証を設計してから着手すること（存在だけ・汎用値だけで確定させない）。
pub const AI_TOOL_NAMES: &[&str] = &[
    "Midjourney",
    "NovelAI",
    "Stable Diffusion",
    "AUTOMATIC1111",
    "Forge",
    "InvokeAI",
    "SwarmUI",
    "Draw Things",
];

/// U-1（Phase 0 で確定）: NovelAI 設定 JSON のキー集合。
/// 2 つ以上をトップレベルに含むことを検証条件にする（REQ-CLS-01）。
const NOVELAI_SETTING_KEYS: &[&str] = &[
    "uc",
    "sampler",
    "scale",
    "seed",
    "steps",
    "strength",
    "noise",
    "noise_schedule",
    "sm",
    "sm_dyn",
    "n_samples",
    "cfg_rescale",
];

/// U-2（Phase 0 で確定）: Draw Things JSON の生成パラメータ系キー。
/// `c` に加えてこのうち 2 つ以上を持つことを検証条件にする（REQ-CLS-07）。
const DRAW_THINGS_KEYS: &[&str] = &["sampler", "steps", "seed", "scale", "model", "size"];

/// REQ-CLS-08 (b): UserComment／ImageDescription の部分一致走査範囲。
/// 範囲外の `Steps: ` 等は検出しない（仕様上の制限として T-36 で固定する）。
const TEXT_SCAN_LIMIT: usize = 64 * 1024;

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    needle.is_empty() || haystack.windows(needle.len()).any(|window| window == needle)
}

fn contains_ignore_ascii_case(haystack: &str, needle: &[u8]) -> bool {
    let haystack = haystack.as_bytes();
    needle.is_empty()
        || haystack
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

fn limited_bytes(text: &str, limit: usize) -> &[u8] {
    let bytes = text.as_bytes();
    &bytes[..bytes.len().min(limit)]
}

/// REQ-CLS-09 (b)／REQ-EXT-14: UTF-8 BOM を取り除いてから JSON として読む。
fn parse_json(body: &str) -> Option<Value> {
    let body = body.trim_start();
    let body = body.strip_prefix('\u{feff}').unwrap_or(body);
    serde_json::from_str(body).ok()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AiToolHit {
    NovelAi,
    OtherAi,
}

/// REQ-CLS-10: AI 生成ツール名の照合（ASCII 大文字小文字を区別しない部分一致）。
/// AI 名が複数ある場合は NovelAI を優先する（§8.3 手順5が手順6より上）。
fn match_ai_tool(body: &str) -> Option<AiToolHit> {
    let mut hit = None;
    for name in AI_TOOL_NAMES {
        if contains_ignore_ascii_case(body, name.as_bytes()) {
            if *name == "NovelAI" {
                return Some(AiToolHit::NovelAi);
            }
            hit = Some(AiToolHit::OtherAi);
        }
    }
    hit
}

/// REQ-CLS-01／U-1: 本文が NovelAI 設定 JSON として検証を通るか。
/// NovelAI の設定に固有のキー。JPEG COM は任意のツールが書く汎用欄なので、
/// 汎用キー（`seed` / `steps` 等）だけの一致では確定させない。
const NOVELAI_DISTINCTIVE_KEYS: &[&str] = &[
    "noise_schedule",
    "sm",
    "sm_dyn",
    "n_samples",
    "cfg_rescale",
];

/// 設定 JSON のトップレベルにある NovelAI 設定キーの数。
fn novelai_setting_key_count(map: &serde_json::Map<String, Value>) -> usize {
    NOVELAI_SETTING_KEYS
        .iter()
        .filter(|key| map.contains_key(**key))
        .count()
}

/// U-8: Stealth の NovelAI は Comment（JSON 文字列）＋ Description のパックでも成立する。
fn is_novelai_pack(map: &serde_json::Map<String, Value>) -> bool {
    map.get("Comment").is_some_and(Value::is_string) && map.contains_key("Description")
}

/// PNG `Comment` キーワードなど、担体自体が素性の裏付けになる場合の NovelAI 設定 JSON 判定。
fn is_novelai_json(body: &str) -> bool {
    let Some(Value::Object(map)) = parse_json(body) else {
        return false;
    };
    novelai_setting_key_count(&map) >= 2 || is_novelai_pack(&map)
}

/// JPEG COM の NovelAI 設定 JSON 判定。
///
/// COM は任意のツールが書く汎用欄で素性の裏付けが無いため、PNG `Comment` の
/// `is_novelai_json` に加えて NovelAI 固有キーを 1 つ以上要求し、パック形の免除も行わない
/// （汎用 2 キーだけの JSON や Draw Things 形式の JSON を NovelAI にしない）。
fn is_novelai_json_in_comment(body: &str) -> bool {
    let Some(Value::Object(map)) = parse_json(body) else {
        return false;
    };
    novelai_setting_key_count(&map) >= 2
        && NOVELAI_DISTINCTIVE_KEYS
            .iter()
            .any(|key| map.contains_key(*key))
}

/// JPEG COM の SwarmUI 設定 JSON 判定。
///
/// COM はキーワードを持たないため、本文が JSON オブジェクトで `sui_image_params` /
/// `sui_extra_data` をキーに持ち、その値がオブジェクトであることを要求する
/// （既存担体の `sui_image_params` キーワードや本文中の `"sui_image_params"` と同等以上）。
fn is_swarmui_json(body: &str) -> bool {
    let Some(Value::Object(map)) = parse_json(body) else {
        return false;
    };
    ["sui_image_params", "sui_extra_data"]
        .iter()
        .any(|key| map.get(*key).is_some_and(Value::is_object))
}

/// REQ-CLS-05／U-8: Stealth 本文が ComfyUI の構造（workflow JSON／API 形式 prompt）か。
fn is_comfy_structure_json(body: &str) -> bool {
    let Some(Value::Object(map)) = parse_json(body) else {
        return false;
    };
    let has_workflow_arrays = map.get("nodes").is_some_and(Value::is_array)
        && map.get("links").is_some_and(Value::is_array);
    if has_workflow_arrays {
        return true;
    }
    !map.is_empty()
        && map
            .values()
            .all(|value| value.get("class_type").is_some())
}

/// REQ-CLS-07／U-2: XMP UserComment が Draw Things の生成パラメータ JSON か。
fn is_draw_things_json(body: &str) -> bool {
    let Some(Value::Object(map)) = parse_json(body) else {
        return false;
    };
    if !map.get("c").is_some_and(Value::is_string) {
        return false;
    }
    DRAW_THINGS_KEYS
        .iter()
        .filter(|key| map.contains_key(**key))
        .count()
        >= 2
}

/// REQ-CLS-12／U-3: InvokeAI 旧式 Dream 構文（引用符付きプロンプト＋フラグ2つ以上）。
fn is_dream_syntax(body: &str) -> bool {
    let body = body.trim_start();
    let Some(rest) = body.strip_prefix('"') else {
        return false;
    };
    let Some(close) = rest.find('"') else {
        return false;
    };
    let args = &rest.as_bytes()[close + 1..];
    let mut flags = 0usize;
    let mut index = 0usize;
    while index < args.len() {
        if !args[index].is_ascii_whitespace() {
            index += 1;
            continue;
        }
        index += 1;
        if index >= args.len() || args[index] != b'-' {
            continue;
        }
        let name_start = index + 1;
        let mut cursor = name_start;
        while cursor < args.len() && args[cursor].is_ascii_alphabetic() {
            cursor += 1;
        }
        if cursor == name_start || cursor >= args.len() || !args[cursor].is_ascii_whitespace() {
            continue;
        }
        while cursor < args.len() && args[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let value_start = cursor;
        while cursor < args.len() && !args[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor > value_start {
            flags += 1;
            index = cursor;
        }
    }
    flags >= 2
}

fn is_xmp_source(source: Source) -> bool {
    matches!(
        source,
        Source::PngXmp | Source::JpegXmp | Source::WebpXmp | Source::TiffXmp
    )
}

/// §8.1 のシグナルだけを収集する。本文の全文コピーや小文字化コピーは作らない。
#[derive(Default)]
pub struct ClassifierSink {
    // ---- 強シグナル ----
    sui: bool,
    invokeai: bool,
    easy_diffusion: bool,
    comfy_strong: bool,
    novelai_strong: bool,
    webui_strong: bool,
    // ---- 中シグナル（WebUI） ----
    webui_medium: bool,
    // ---- 弱シグナル（方向別。種類ごとに 1 票） ----
    weak_webui_steps: bool,
    weak_webui_negprompt: bool,
    weak_webui_stealth_present: bool,
    weak_webui_trailing: bool,
    weak_webui_jpeg_com: bool,
    weak_novelai_trailing: bool,
    weak_novelai_stealth: bool,
    /// ComfyUI 方向の弱（`usercomment_workflow_substr`／`stealth_workflow_substr`）。
    /// 証明済みレコードだけの複合では確定させない（unproven 弱票が加わったときのみ効く）。
    weak_comfy_recorded: bool,
    // ---- AV（動画・音声）----
    /// AV レコードの分類経路。既定は無効（sd_meta_cleanup は `.avif` のときだけ有効化する）。
    av: bool,
    /// AV レコードの unproven 弱票（方向別の種類ID集合。順序に依存しない）。
    av_weak_webui: BTreeSet<&'static str>,
    av_weak_novelai: BTreeSet<&'static str>,
    av_weak_comfy: BTreeSet<&'static str>,
    av_weak_swarm: BTreeSet<&'static str>,
    av_weak_invoke: BTreeSet<&'static str>,
}

/// 弱票・強票の方向。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Dir {
    Comfy,
    WebUI,
    NovelAI,
    Swarm,
    Invoke,
}

impl ClassifierSink {
    /// REQ-CLS-03: UserComment／ImageDescription の A1111 本文判定（段階付け）。
    fn observe_text_block(&mut self, body: &str) {
        let window = limited_bytes(body, TEXT_SCAN_LIMIT);
        let negative = contains_bytes(window, b"Negative prompt:");
        let steps = contains_bytes(window, b"Steps: ");
        match (negative, steps) {
            (true, true) => self.webui_medium = true,
            (false, true) => self.weak_webui_steps = true,
            (true, false) => self.weak_webui_negprompt = true,
            (false, false) => {}
        }
    }

    /// JPEG COM の既知の印で、本文が JSON 形式（NovelAI 設定 JSON・ComfyUI 構造 JSON・
    /// SwarmUI 設定 JSON）なら対応する強シグナルをすべて立て、1 つでも立ったら true を返す。
    ///
    /// 単一本文が複数の形式を兼ねる場合も、別レコードで各形式が立つ場合と同じく
    /// `decide()` の優先順位（SwarmUI > ComfyUI > NovelAI）で決まるよう、排他にしない。
    /// COM は任意のツールが書く汎用欄なので、担体のキーワードに頼らず本文だけで
    /// 判定できる形式に限る。汎用 JSON は各形式の構造検証を通らない。
    fn observe_comment_json(&mut self, body: &str) -> bool {
        let mut hit = false;
        if is_novelai_json_in_comment(body) {
            self.novelai_strong = true;
            hit = true;
        }
        if is_comfy_prefixed_json(body) {
            self.comfy_strong = true;
            hit = true;
        }
        if is_swarmui_json(body) {
            self.sui = true;
            hit = true;
        }
        hit
    }

    fn observe_ai_tool(&mut self, body: &str) {
        match match_ai_tool(body) {
            // REQ-CLS-08 (a): 複製上限に依存させず、借用した本文へ直接照合する。
            Some(AiToolHit::NovelAi) => self.novelai_strong = true,
            Some(AiToolHit::OtherAi) => self.webui_medium = true,
            None => {}
        }
    }
}

impl RecordSink for ClassifierSink {
    fn on_record(&mut self, record: &RecordView<'_>) {
        // §4.1: AV レコードの分類経路は既定オフ。無効時は unproven 判定を含め全て無視する。
        if is_av_source(record.source) {
            if self.av {
                self.observe_av(record);
            }
            return;
        }
        let body = record.body.as_ref();

        // H-4: Trailing は trailing 系シグナル以外に効かせない。
        // REQ-EXT-03(b) / U-4: 接続証明の無い PNG の未証明レコード（Source::PngUnproven）も
        // Trailing と同じ隔離に置く（本文の素性が最も弱く、単独では確定させない）。
        if record.source == Source::Trailing || record.source == Source::PngUnproven {
            if contains_ignore_ascii_case(body, b"novelai") {
                self.weak_novelai_trailing = true;
            }
            // REQ-CLS-06: `Software` 部分一致は外し、構造のない本文はすべて弱 1 票に統一する。
            if [
                "parameters",
                "Stable Diffusion",
                "Steps: ",
                "Negative prompt:",
            ]
            .iter()
            .any(|needle| body.contains(needle))
            {
                self.weak_webui_trailing = true;
            }
            return;
        }

        if let Some(keyword) = record.keyword.as_deref() {
            match keyword {
                "sui_image_params" | "sui_extra_data" => self.sui = true,
                "invokeai_metadata" | "sd-metadata" => self.invokeai = true,
                "Dream" => {
                    // REQ-CLS-12: 値検証を通る Dream だけを強シグナルにする。
                    if is_dream_syntax(body) {
                        self.invokeai = true;
                    }
                }
                "use_stable_diffusion_model" => self.easy_diffusion = true,
                "workflow" | "generation_data" => self.comfy_strong = true,
                "parameters" => {
                    // REQ-VER-01: 設定行の `Version: ComfyUI` は生成元の自己申告。
                    // 検出時は ComfyUI 強とし、同一本文の WebUI 側シグナルは抑制する。
                    if declares_comfyui_version(body, VersionWindow::Tail) {
                        self.comfy_strong = true;
                    } else {
                        self.webui_strong = true;
                    }
                    if body.contains("\"sui_image_params\"") {
                        self.sui = true;
                    }
                }
                "Make" => {
                    // REQ-EXIF-01: `workflow:` / `prompt:`（または接頭辞なし JSON）。
                    if is_comfy_prefixed_json(body) {
                        self.comfy_strong = true;
                    }
                }
                "Model" => {
                    if is_comfy_prefixed_json(body) {
                        self.comfy_strong = true;
                    }
                    if body.contains("sui_image_params") {
                        self.sui = true;
                    }
                }
                "prompt" => {
                    // REQ-CLS-09: 同一レコードの本文だけで JSON 判定する。
                    if parse_json(body).is_some() {
                        self.comfy_strong = true;
                    }
                }
                "Comment" => {
                    // REQ-CLS-01: PNG Comment は値検証を通過したときだけ強シグナル。
                    if is_novelai_json(body) {
                        self.novelai_strong = true;
                    }
                }
                "Software" => self.observe_ai_tool(body),
                "CreatorTool" => self.observe_ai_tool(body),
                "AIPromptInformation" => {
                    if declares_comfyui_version(body, VersionWindow::Tail) {
                        self.comfy_strong = true;
                    } else if !body.trim().is_empty() {
                        self.webui_strong = true;
                    }
                }
                "DigitalSourceType" => {
                    // REQ-DST-01: 合成宣言（composite…）を拾わない完全一致判定。
                    if is_trained_algorithmic_media(body) {
                        self.webui_strong = true;
                    }
                }
                "UserComment" => {
                    // REQ-VER-03: `Version: ComfyUI` の自己申告は ComfyUI 強とし、
                    // 同一本文の WebUI 側シグナル（Draw Things・本文判定）は抑制する。
                    let declares_comfy = declares_comfyui_version(body, VersionWindow::Head);
                    if declares_comfy {
                        self.comfy_strong = true;
                    }
                    // REQ-CLS-02 (d): XMP UserComment の Draw Things 検証。
                    if is_xmp_source(record.source) && is_draw_things_json(body) && !declares_comfy {
                        self.webui_strong = true;
                    }
                    // H-7: NovelAI パック（Comment＋Description）は強シグナルのまま。
                    if contains_bytes(body.as_bytes(), b"\"Comment\":")
                        && contains_bytes(body.as_bytes(), b"\"Description\":")
                    {
                        self.novelai_strong = true;
                    }
                    // REQ-CLS-03: UserComment の "workflow" 部分一致は弱（ComfyUI 方向・記録のみ）。
                    if contains_bytes(limited_bytes(body, TEXT_SCAN_LIMIT), b"\"workflow\"") {
                        self.weak_comfy_recorded = true;
                    }
                    if !declares_comfy {
                        self.observe_text_block(body);
                    }
                }
                "ImageDescription" => {
                    // REQ-VER-03 / REQ-EXIF-01: Version 自己申告か ComfyUI の JSON なら ComfyUI 強。
                    if declares_comfyui_version(body, VersionWindow::Head)
                        || is_comfy_prefixed_json(body)
                    {
                        self.comfy_strong = true;
                    } else {
                        self.observe_text_block(body);
                    }
                }
                // REQ-CLS-02 (e)／REQ-INV-01: description・title は分類に使わない（無効）。
                _ => {}
            }
        }

        if record.source == Source::JpegComment {
            // REQ-CLS-04: 表示ラベル（label）ではなく、fast_meta が渡す構造化された印で判定する。
            // 既知の印は「両マーカー」「片マーカー」「印なし」の 3 つだけとし、未知の印は
            // 無効（何も立てない。将来 fast_meta が COM に別の印を追加しても素通りさせない）。
            // 既知の印の範囲では、印の有無によらず本文の JSON 形式（NovelAI 設定 JSON・
            // ComfyUI 構造 JSON・SwarmUI 設定 JSON）を先に評価する。A1111 形式本文は
            // JSON ではないため既存の印の判定と競合しない。
            // REQ-VER-05: 両マーカーの印がある場合に限り、本文の設定行で Version 欄を確認する。
            match record.detail.as_deref() {
                None => {
                    self.observe_comment_json(body);
                }
                Some(JPEG_COM_A1111_BOTH_MARKERS) => {
                    if !self.observe_comment_json(body) {
                        if declares_comfyui_version(body, VersionWindow::Whole) {
                            self.comfy_strong = true;
                        } else {
                            self.webui_medium = true;
                        }
                    }
                }
                Some(JPEG_COM_A1111_ONE_MARKER) => {
                    if !self.observe_comment_json(body) {
                        self.weak_webui_jpeg_com = true;
                    }
                }
                // 未知の印は無効シグナル（何も立てない）。
                Some(_) => {}
            }
        }

        if record.source == Source::PngStealth {
            // REQ-CLS-05: 存在そのものは WebUI 方向の弱シグナル（方向ごとに最大1票）。
            self.weak_webui_stealth_present = true;
            if is_novelai_json(body) {
                self.novelai_strong = true;
            } else if is_comfy_structure_json(body) {
                self.comfy_strong = true;
            } else {
                if contains_ignore_ascii_case(body, b"novelai") {
                    self.weak_novelai_stealth = true;
                }
                if contains_ignore_ascii_case(body, b"workflow") {
                    self.weak_comfy_recorded = true;
                }
            }
        }
    }
}

impl ClassifierSink {
    /// sorter 本体用: AV レコードの分類経路を有効化した sink。
    pub fn with_av() -> Self {
        Self {
            av: true,
            ..Self::default()
        }
    }

    fn weak_set(&mut self, dir: Dir) -> &mut BTreeSet<&'static str> {
        match dir {
            Dir::Comfy => &mut self.av_weak_comfy,
            Dir::WebUI => &mut self.av_weak_webui,
            Dir::NovelAI => &mut self.av_weak_novelai,
            Dir::Swarm => &mut self.av_weak_swarm,
            Dir::Invoke => &mut self.av_weak_invoke,
        }
    }

    fn weak_vote(&mut self, dir: Dir, kind: &'static str) {
        self.weak_set(dir).insert(kind);
    }

    fn strong_signal(&mut self, dir: Dir) {
        match dir {
            Dir::Comfy => self.comfy_strong = true,
            Dir::WebUI => self.webui_strong = true,
            Dir::NovelAI => self.novelai_strong = true,
            Dir::Swarm => self.sui = true,
            Dir::Invoke => self.invokeai = true,
        }
    }

    /// 強シグナル相当の判定を、unproven なら方向別の弱票へ落とす。
    fn raise(&mut self, unproven: bool, dir: Dir, kind: &'static str) {
        if unproven {
            self.weak_vote(dir, kind);
        } else {
            self.strong_signal(dir);
        }
    }

    /// AV レコードの分類（§4.2〜4.4）。AV 無効時は呼ばれない。
    fn observe_av(&mut self, record: &RecordView<'_>) {
        // バイナリ値（`bytes=` トークン）は強・弱いずれのシグナルにもしない。
        if detail_has_prefix_token(record.detail.as_deref(), "bytes=") {
            return;
        }
        let unproven = detail_has_token(record.detail.as_deref(), AV_FALLBACK_UNPROVEN);
        let body = record.body.as_ref();

        if is_av_xmp_source(record.source) {
            self.observe_av_xmp(record, unproven);
            return;
        }

        let Some(key) = av_normalized_key(record) else {
            return;
        };
        let empty = body.trim().is_empty();
        match key {
            // ---- 生成キー（強シグナル。空本文は強シグナルにしない）----
            "prompt" => {
                // AV の prompt は JSON オブジェクト必須（スカラーは強・弱とも不成立）。
                if !empty && is_json_object(body) {
                    self.raise(unproven, Dir::Comfy, "prompt");
                }
            }
            "workflow" => {
                if !empty {
                    self.raise(unproven, Dir::Comfy, "workflow");
                }
            }
            "generation_data" => {
                if !empty {
                    self.raise(unproven, Dir::Comfy, "generation_data");
                }
            }
            "comfy_workflow" => {
                if !empty {
                    self.raise(unproven, Dir::Comfy, "comfy_workflow");
                }
            }
            "parameters" => {
                if !empty {
                    let has_sui = body.contains("\"sui_image_params\"");
                    let declares_comfy = declares_comfyui_version(body, VersionWindow::Tail);
                    if unproven {
                        // unproven は弱票のみ。Version 自己申告は ComfyUI 方向の新しい種類とし、
                        // sui 含有時の SwarmUI 票は証明済み経路と同じく併存させる。
                        if declares_comfy {
                            self.weak_vote(Dir::Comfy, "version_comfyui");
                            if has_sui {
                                self.weak_vote(Dir::Swarm, "sui_image_params");
                            }
                        } else if has_sui {
                            self.weak_vote(Dir::Swarm, "sui_image_params");
                        } else {
                            self.weak_vote(Dir::WebUI, "parameters");
                        }
                    } else if declares_comfy {
                        self.comfy_strong = true;
                        if has_sui {
                            self.sui = true;
                        }
                    } else {
                        self.webui_strong = true;
                        if has_sui {
                            self.sui = true;
                        }
                    }
                }
            }
            "sui_image_params" => {
                if !empty {
                    self.raise(unproven, Dir::Swarm, "sui_image_params");
                }
            }
            "sui_extra_data" => {
                if !empty {
                    self.raise(unproven, Dir::Swarm, "sui_extra_data");
                }
            }
            "invokeai_metadata" | "sd-metadata" => {
                if !empty {
                    self.raise(unproven, Dir::Invoke, "invokeai_metadata");
                }
            }
            "invokeai_workflow" => {
                if !empty {
                    self.raise(unproven, Dir::Invoke, "invokeai_workflow");
                }
            }
            "invokeai_graph" => {
                if !empty {
                    self.raise(unproven, Dir::Invoke, "invokeai_graph");
                }
            }
            "dream" => {
                // 値検証（旧式 Dream 構文）を通る場合だけ。
                if is_dream_syntax(body) {
                    self.raise(unproven, Dir::Invoke, "dream");
                }
            }
            "use_stable_diffusion_model" => {
                if !empty {
                    // 画像側と同じ Easy Diffusion 段（WebUI 強より優先されない）。
                    if unproven {
                        self.weak_vote(Dir::WebUI, "use_stable_diffusion_model");
                    } else {
                        self.easy_diffusion = true;
                    }
                }
            }
            "aipromptinformation" => {
                if !empty {
                    self.raise(unproven, Dir::WebUI, "aipromptinformation");
                }
            }
            "digitalsourcetype" => {
                if is_trained_algorithmic_media(body) {
                    self.raise(unproven, Dir::WebUI, "digitalsourcetype");
                }
            }
            // ---- comment 系（本文判定のみ）----
            "comment" | "description" => self.observe_av_comment(body, unproven),
            // ---- software 系（AI ツール名照合のみ）----
            "software" => self.observe_av_software(body, unproven),
            // 分類に使わないキー（positiveprompt 等の生成キー・エンコーダ等）。
            _ => {}
        }
    }

    /// AV の comment 系は本文の Steps: / Negative prompt: だけで判定する（§4.2）。
    /// 設定行が `Version: ComfyUI` を自己申告している場合は ComfyUI 側に倒す（REQ-VER-06）。
    fn observe_av_comment(&mut self, body: &str, unproven: bool) {
        if declares_comfyui_version(body, VersionWindow::Head) {
            if unproven {
                self.weak_vote(Dir::Comfy, "version_comfyui");
            } else {
                self.comfy_strong = true;
            }
            return;
        }
        let window = limited_bytes(body, TEXT_SCAN_LIMIT);
        let negative = contains_bytes(window, b"Negative prompt:");
        let steps = contains_bytes(window, b"Steps: ");
        match (negative, steps) {
            (true, true) => {
                if unproven {
                    self.weak_vote(Dir::WebUI, "comment_both");
                } else {
                    self.webui_medium = true;
                }
            }
            (true, false) => self.weak_vote(Dir::WebUI, "negprompt"),
            (false, true) => self.weak_vote(Dir::WebUI, "steps"),
            (false, false) => {}
        }
    }

    /// 1 レコードから WebUI 方向へ 1 票だけ立てる本文判定（優先順: comment_both > steps > negprompt）。
    fn observe_av_comment_single(&mut self, body: &str) {
        let window = limited_bytes(body, TEXT_SCAN_LIMIT);
        let negative = contains_bytes(window, b"Negative prompt:");
        let steps = contains_bytes(window, b"Steps: ");
        let kind = match (negative, steps) {
            (true, true) => Some("comment_both"),
            (false, true) => Some("steps"),
            (true, false) => Some("negprompt"),
            (false, false) => None,
        };
        if let Some(kind) = kind {
            self.weak_vote(Dir::WebUI, kind);
        }
    }

    /// AV の software 系は AI ツール名に一致したときだけシグナルになる（§4.2）。
    fn observe_av_software(&mut self, body: &str, unproven: bool) {
        match match_ai_tool(body) {
            Some(AiToolHit::NovelAi) => {
                if unproven {
                    self.weak_vote(Dir::NovelAI, "tool_name");
                } else {
                    self.novelai_strong = true;
                }
            }
            Some(AiToolHit::OtherAi) => {
                if unproven {
                    self.weak_vote(Dir::WebUI, "tool_name");
                } else {
                    self.webui_medium = true;
                }
            }
            None => {}
        }
    }

    /// Mp4Xmp / GifXmp は既存 XMP アームと同じ判定を使う（§4.2）。
    fn observe_av_xmp(&mut self, record: &RecordView<'_>, unproven: bool) {
        let body = record.body.as_ref();
        let empty = body.trim().is_empty();
        let Some(keyword) = record.keyword.as_deref() else {
            return;
        };
        match keyword {
            "CreatorTool" => match match_ai_tool(body) {
                Some(AiToolHit::NovelAi) => self.raise(unproven, Dir::NovelAI, "tool_name"),
                Some(AiToolHit::OtherAi) => self.raise(unproven, Dir::WebUI, "tool_name"),
                None => {}
            },
            "AIPromptInformation" => {
                if !empty {
                    self.raise(unproven, Dir::WebUI, "aipromptinformation");
                }
            }
            "DigitalSourceType" => {
                if is_trained_algorithmic_media(body) {
                    self.raise(unproven, Dir::WebUI, "digitalsourcetype");
                }
            }
            "UserComment" => {
                // 画像 XMP と同じく各アームを独立に評価する（排他にしない）。
                // unproven では 1 レコードから同方向へ最大 1 票とし、
                // WebUI 方向は drawthings > comment_both > steps > negprompt の優先順で選ぶ。
                // REQ-VER-06: Version 自己申告は ComfyUI 側に倒し、同一本文の
                // WebUI 方向の票は立てない。
                let declares_comfy = declares_comfyui_version(body, VersionWindow::Head);
                if declares_comfy {
                    if unproven {
                        self.weak_vote(Dir::Comfy, "version_comfyui");
                    } else {
                        self.comfy_strong = true;
                    }
                }
                let drawthings = is_draw_things_json(body) && !declares_comfy;
                if drawthings {
                    if unproven {
                        self.weak_vote(Dir::WebUI, "drawthings");
                    } else {
                        self.webui_strong = true;
                    }
                }
                if contains_bytes(body.as_bytes(), b"\"Comment\":")
                    && contains_bytes(body.as_bytes(), b"\"Description\":")
                {
                    if unproven {
                        self.weak_vote(Dir::NovelAI, "novelai_pack");
                    } else {
                        self.novelai_strong = true;
                    }
                }
                if contains_bytes(limited_bytes(body, TEXT_SCAN_LIMIT), b"\"workflow\"") {
                    if unproven {
                        // 1 レコードから同方向へは最大 1 票（Version 自己申告を優先する）。
                        if !declares_comfy {
                            self.weak_vote(Dir::Comfy, "comfy_recorded");
                        }
                    } else {
                        self.weak_comfy_recorded = true;
                    }
                }
                if unproven {
                    // Draw Things が成立した場合は WebUI 方向の票を重ねない。
                    // Version 自己申告時も本文マーカーの票は立てない。
                    if !drawthings && !declares_comfy {
                        self.observe_av_comment_single(body);
                    }
                } else if !declares_comfy {
                    self.observe_av_comment(body, false);
                }
            }
            // REQ-EXIF-01 の接頭辞 JSON は画像担体に限るため、ここでは Version 自己申告と
            // 本文マーカーだけを見る（observe_av_comment 内で Version を先に判定する）。
            "ImageDescription" => self.observe_av_comment(body, unproven),
            "Comment" => {
                if is_novelai_json(body) {
                    if unproven {
                        self.weak_vote(Dir::NovelAI, "novelai_pack");
                    } else {
                        self.novelai_strong = true;
                    }
                }
            }
            "Model" => {
                if body.contains("sui_image_params") {
                    self.raise(unproven, Dir::Swarm, "sui_image_params");
                }
            }
            "Software" => self.observe_av_software(body, unproven),
            "prompt" => {
                if !empty && is_json_object(body) {
                    self.raise(unproven, Dir::Comfy, "prompt");
                }
            }
            "workflow" => {
                if !empty {
                    self.raise(unproven, Dir::Comfy, "workflow");
                }
            }
            "generation_data" => {
                if !empty {
                    self.raise(unproven, Dir::Comfy, "generation_data");
                }
            }
            "comfy_workflow" => {
                if !empty {
                    self.raise(unproven, Dir::Comfy, "comfy_workflow");
                }
            }
            "parameters" => {
                if !empty {
                    let has_sui = body.contains("\"sui_image_params\"");
                    let declares_comfy = declares_comfyui_version(body, VersionWindow::Tail);
                    if unproven {
                        if declares_comfy {
                            self.weak_vote(Dir::Comfy, "version_comfyui");
                        } else if has_sui {
                            self.weak_vote(Dir::Swarm, "sui_image_params");
                        } else {
                            self.weak_vote(Dir::WebUI, "parameters");
                        }
                    } else if declares_comfy {
                        self.comfy_strong = true;
                        if has_sui {
                            self.sui = true;
                        }
                    } else {
                        self.webui_strong = true;
                        if has_sui {
                            self.sui = true;
                        }
                    }
                }
            }
            "sui_image_params" => {
                if !empty {
                    self.raise(unproven, Dir::Swarm, "sui_image_params");
                }
            }
            "sui_extra_data" => {
                if !empty {
                    self.raise(unproven, Dir::Swarm, "sui_extra_data");
                }
            }
            "invokeai_metadata" | "sd-metadata" => {
                if !empty {
                    self.raise(unproven, Dir::Invoke, "invokeai_metadata");
                }
            }
            "invokeai_workflow" => {
                if !empty {
                    self.raise(unproven, Dir::Invoke, "invokeai_workflow");
                }
            }
            "invokeai_graph" => {
                if !empty {
                    self.raise(unproven, Dir::Invoke, "invokeai_graph");
                }
            }
            "Dream" => {
                if is_dream_syntax(body) {
                    self.raise(unproven, Dir::Invoke, "dream");
                }
            }
            "use_stable_diffusion_model" => {
                if !empty {
                    // 画像側と同じ Easy Diffusion 段（WebUI 強より優先されない）。
                    if unproven {
                        self.weak_vote(Dir::WebUI, "use_stable_diffusion_model");
                    } else {
                        self.easy_diffusion = true;
                    }
                }
            }
            // description / title は従来どおり分類に使わない。
            _ => {}
        }
    }

    /// 弱票の種類集合（画像由来の弱票と AV unproven 票を統合する）。
    fn webui_weak_kinds(&self) -> BTreeSet<&'static str> {
        let mut kinds: BTreeSet<&'static str> = BTreeSet::new();
        if self.weak_webui_steps {
            kinds.insert("steps");
        }
        if self.weak_webui_negprompt {
            kinds.insert("negprompt");
        }
        if self.weak_webui_stealth_present {
            kinds.insert("stealth_present");
        }
        if self.weak_webui_trailing {
            kinds.insert("trailing");
        }
        if self.weak_webui_jpeg_com {
            kinds.insert("jpeg_com");
        }
        kinds.extend(self.av_weak_webui.iter().copied());
        kinds
    }

    fn novelai_weak_kinds(&self) -> BTreeSet<&'static str> {
        let mut kinds: BTreeSet<&'static str> = BTreeSet::new();
        if self.weak_novelai_trailing {
            kinds.insert("novelai_trailing");
        }
        if self.weak_novelai_stealth {
            kinds.insert("novelai_stealth");
        }
        kinds.extend(self.av_weak_novelai.iter().copied());
        kinds
    }

    /// §8.3 の決定手順。上が優先。
    pub fn decide(&self) -> Option<TargetType> {
        // 1. SwarmUI（固有キー）
        if self.sui {
            return Some(TargetType::SwarmUI);
        }
        // 2. InvokeAI（Dream は値検証済みのみ）
        if self.invokeai {
            return Some(TargetType::InvokeAI);
        }
        // 3. Easy Diffusion → WebUI
        if self.easy_diffusion {
            return Some(TargetType::WebUI);
        }
        // 4. ComfyUI（強のみ）
        if self.comfy_strong {
            return Some(TargetType::ComfyUI);
        }
        // 5. NovelAI（強のみ。検証済み Comment はここへ移動した）
        if self.novelai_strong {
            return Some(TargetType::NovelAI);
        }
        // 6. WebUI（強・中）
        if self.webui_strong || self.webui_medium {
            return Some(TargetType::WebUI);
        }
        // W. 弱の複合（方向を混ぜず、方向ごとに異なる種類 2 つ以上で確定する）。
        // 方向の優先順位は強シグナルの決定手順に揃える（Swarm > Invoke > Comfy > NovelAI > WebUI）。
        if self.av_weak_swarm.len() >= 2 {
            return Some(TargetType::SwarmUI);
        }
        if self.av_weak_invoke.len() >= 2 {
            return Some(TargetType::InvokeAI);
        }
        // ComfyUI 方向は unproven 弱票を含む複合に限り確定させる（証明済みのみでは確定しない）。
        // 証明済みと unproven の同種（comfy_recorded）は 1 種類として数える。
        let mut comfy_kinds = self.av_weak_comfy.clone();
        if self.weak_comfy_recorded {
            comfy_kinds.insert("comfy_recorded");
        }
        if !self.av_weak_comfy.is_empty() && comfy_kinds.len() >= 2 {
            return Some(TargetType::ComfyUI);
        }
        if self.novelai_weak_kinds().len() >= 2 {
            return Some(TargetType::NovelAI);
        }
        if self.webui_weak_kinds().len() >= 2 {
            return Some(TargetType::WebUI);
        }
        None
    }
}

/// 走査範囲（本文のどこを Version 欄の検出に使うか）。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum VersionWindow {
    /// 先頭 64KiB（既存の本文判定窓に揃える）。
    Head,
    /// 末尾 64KiB（設定行が末尾側にある担体）。
    Tail,
    /// 本文全体（JPEG COM の両マーカー印がある場合のみ）。
    Whole,
}

/// REQ-VER-01: A1111 形式本文の設定行が `Version: ComfyUI` を自己申告しているか。
///
/// 走査範囲内で行頭が `Steps: ` の最後の行を設定行とし、その行で最後に現れる
/// `, Version: ` の値（前後の空白・`\r`・NUL を除去）が `ComfyUI` と完全一致する
/// 場合だけ検出とする。表記揺れ（空白なし・版数併記・小文字）は受けない。
fn declares_comfyui_version(body: &str, window: VersionWindow) -> bool {
    // (窓, 先頭が行頭か, 窓の終端で本文を切っているか)
    let (bytes, first_line_complete, cut_at_end) = match window {
        VersionWindow::Head => {
            let bytes = limited_bytes(body, TEXT_SCAN_LIMIT);
            (bytes, true, bytes.len() < body.len())
        }
        VersionWindow::Tail => tail_window(body, TEXT_SCAN_LIMIT),
        VersionWindow::Whole => (body.as_bytes(), true, false),
    };
    // 窓の先頭が行の途中のときだけ、その部分行を捨てる。
    let mut index = if first_line_complete {
        0
    } else {
        match bytes.iter().position(|&byte| byte == b'\n') {
            Some(newline) => newline + 1,
            None => return false,
        }
    };
    // 設定行と、それが窓の最終行かどうか（窓末尾で切れていないか）を記録する。
    let mut setting_line: Option<(&[u8], bool)> = None;
    while index < bytes.len() {
        let line_end = bytes[index..]
            .iter()
            .position(|&byte| byte == b'\n')
            .map(|offset| index + offset)
            .unwrap_or(bytes.len());
        let terminated = line_end < bytes.len();
        let line = strip_line_end(&bytes[index..line_end]);
        if line.starts_with(b"Steps: ") {
            setting_line = Some((line, !terminated));
        }
        index = line_end + 1;
    }
    let Some((line, unterminated_tail)) = setting_line else {
        return false;
    };
    // 窓の終端で本文を切っている場合、窓末尾の未終端行は値が途中で切れている可能性が
    // あるため判定しない（例: `Version: ComfyUI v0.3` が `Version: ComfyUI` の直後で切れる）。
    // 末尾窓の終端は本文の終端なので、未終端でも完全な行として扱う。
    if cut_at_end && unterminated_tail {
        return false;
    }
    // 設定行内で最後に現れる `, Version: ` を探す。
    const MARKER: &[u8] = b", Version: ";
    let mut value_start = None;
    let mut cursor = 0;
    while cursor + MARKER.len() <= line.len() {
        if &line[cursor..cursor + MARKER.len()] == MARKER {
            value_start = Some(cursor + MARKER.len());
        }
        cursor += 1;
    }
    let Some(start) = value_start else {
        return false;
    };
    let rest = &line[start..];
    let value_end = rest
        .iter()
        .position(|&byte| byte == b',')
        .unwrap_or(rest.len());
    let value = trim_value_bytes(&rest[..value_end]);
    value == b"ComfyUI"
}

/// 行末の `\r` を落とす。
fn strip_line_end(line: &[u8]) -> &[u8] {
    let mut end = line.len();
    while end > 0 && line[end - 1] == b'\r' {
        end -= 1;
    }
    &line[..end]
}

/// 値の前後の空白・`\r`・NUL を除去する。
fn trim_value_bytes(value: &[u8]) -> &[u8] {
    let is_blank = |byte: u8| byte == b' ' || byte == b'\t' || byte == b'\r' || byte == 0;
    let mut start = 0;
    while start < value.len() && is_blank(value[start]) {
        start += 1;
    }
    let mut end = value.len();
    while end > start && is_blank(value[end - 1]) {
        end -= 1;
    }
    &value[start..end]
}

/// 本文の末尾 `limit` バイト（文字境界を壊さない範囲で）。
/// 末尾窓。戻り値は (窓, 窓の先頭が行頭か, 窓の終端で本文を切っているか)。
fn tail_window(text: &str, limit: usize) -> (&[u8], bool, bool) {
    let bytes = text.as_bytes();
    if bytes.len() <= limit {
        return (bytes, true, false);
    }
    let mut start = bytes.len() - limit;
    while start < bytes.len() && (bytes[start] & 0xC0) == 0x80 {
        start += 1;
    }
    // 窓の直前が改行なら、窓の先頭は設定行の行頭に一致している。
    let at_line_start = start > 0 && bytes[start - 1] == b'\n';
    (&bytes[start..], at_line_start, false)
}

/// §REQ-DST-01: `trainedAlgorithmicMedia` の完全一致判定。
///
/// 値を trim し末尾スラッシュを除いたうえで `trainedAlgorithmicMedia` と完全一致するか、
/// `/trainedAlgorithmicMedia` で終わる場合だけ真（大小文字を区別しない）。
fn is_trained_algorithmic_media(body: &str) -> bool {
    const NAME: &[u8] = b"trainedAlgorithmicMedia";
    let trimmed = body.trim().trim_end_matches('/');
    let bytes = trimmed.as_bytes();
    if bytes.len() == NAME.len() {
        return bytes.eq_ignore_ascii_case(NAME);
    }
    // `/trainedAlgorithmicMedia` 終端（小文字化コピーを作らずに判定する）。
    bytes.len() > NAME.len()
        && bytes[bytes.len() - NAME.len() - 1] == b'/'
        && bytes[bytes.len() - NAME.len()..].eq_ignore_ascii_case(NAME)
}

/// REQ-EXIF-01: `workflow:` / `prompt:` 接頭辞（または接頭辞なし）の JSON が
/// ComfyUI 構造検証を通るか。
///
/// REQ-CLS-09 (b): `parse_json` と同じく、先頭の UTF-8 BOM を 1 個だけ無視する
/// （NovelAI / SwarmUI JSON は `parse_json` 経由で BOM 付きでも成立するため、
/// ComfyUI だけが BOM の位置で落ちないようにする）。
fn is_comfy_prefixed_json(body: &str) -> bool {
    let trimmed = body.trim_start();
    let trimmed = trimmed.strip_prefix('\u{feff}').unwrap_or(trimmed);
    let trimmed = trimmed.trim_start();
    let candidate = if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "workflow:") {
        rest.trim_start()
    } else if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, "prompt:") {
        rest.trim_start()
    } else if trimmed.starts_with('{') {
        trimmed
    } else {
        return false;
    };
    is_comfy_structure_json(candidate)
}

fn strip_prefix_ignore_ascii_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&text[prefix.len()..])
    } else {
        None
    }
}

/// AV（動画・音声）のレコードを出す Source。
fn is_av_source(source: Source) -> bool {
    matches!(
        source,
        Source::Mp4Meta
            | Source::Mp4Legacy
            | Source::Mp4Xmp
            | Source::MatroskaTag
            | Source::FlacComment
            | Source::OggComment
            | Source::Id3
            | Source::RiffInfo
            | Source::GifComment
            | Source::GifXmp
    )
}

fn is_av_xmp_source(source: Source) -> bool {
    matches!(source, Source::Mp4Xmp | Source::GifXmp)
}

/// `detail` の `;` 区切りトークンに完全一致で含まれるか。
fn detail_has_token(detail: Option<&str>, token: &str) -> bool {
    detail.is_some_and(|detail| detail.split(';').any(|part| part.trim() == token))
}

/// `detail` のトークンが指定の接頭辞で始まるか（バイナリ値の判別）。
fn detail_has_prefix_token(detail: Option<&str>, prefix: &str) -> bool {
    detail.is_some_and(|detail| detail.split(';').any(|part| part.trim().starts_with(prefix)))
}

/// 正規キー。AV 対応表（§4.2）に載るキーだけ `Some` を返す。
///
/// - Mp4Meta（mdta）は leaf 化（最後の `.` 以降）したうえで完全一致。
/// - Id3 / Mp4Meta は実在する大文字始まり表記の別名も受ける。
/// - FlacComment / OggComment / MatroskaTag は小文字化して照合する。
/// - RiffInfo は FourCC を大小不問、Mp4Legacy / Mp4Meta の `(c)xxx` は後ろ 3 文字を大小不問。
fn av_normalized_key(record: &RecordView<'_>) -> Option<&'static str> {
    let keyword = record.keyword.as_deref()?;
    match record.source {
        Source::GifComment => Some("comment"),
        Source::RiffInfo => riff_key(keyword),
        Source::Mp4Legacy | Source::Mp4Meta => {
            if let Some(rest) = keyword.strip_prefix('\u{a9}') {
                return copyright_key(rest);
            }
            let leaf = keyword.rsplit('.').next().unwrap_or(keyword);
            exact_key(leaf)
        }
        Source::FlacComment | Source::OggComment | Source::MatroskaTag => {
            lowercase_key(&keyword.to_lowercase())
        }
        Source::Id3 => id3_key(keyword),
        _ => None,
    }
}

/// 完全一致の対応表（Mdta / Id3 の正規表記）。
fn exact_key(keyword: &str) -> Option<&'static str> {
    Some(match keyword {
        "prompt" => "prompt",
        "workflow" => "workflow",
        "generation_data" => "generation_data",
        "comfy_workflow" => "comfy_workflow",
        "parameters" => "parameters",
        "sui_image_params" => "sui_image_params",
        "sui_extra_data" => "sui_extra_data",
        "invokeai_metadata" => "invokeai_metadata",
        "sd-metadata" => "sd-metadata",
        "invokeai_workflow" => "invokeai_workflow",
        "invokeai_graph" => "invokeai_graph",
        "Dream" | "dream" => "dream",
        "use_stable_diffusion_model" => "use_stable_diffusion_model",
        "aipromptinformation" => "aipromptinformation",
        "digitalsourcetype" => "digitalsourcetype",
        "Comment" | "comment" => "comment",
        "Description" | "description" => "description",
        "Software" | "software" => "software",
        _ => return None,
    })
}

/// 小文字化したキーの対応表（Vorbis / Matroska）。
fn lowercase_key(keyword: &str) -> Option<&'static str> {
    Some(match keyword {
        "prompt" => "prompt",
        "workflow" => "workflow",
        "generation_data" => "generation_data",
        "comfy_workflow" => "comfy_workflow",
        "parameters" => "parameters",
        "sui_image_params" => "sui_image_params",
        "sui_extra_data" => "sui_extra_data",
        "invokeai_metadata" => "invokeai_metadata",
        "sd-metadata" => "sd-metadata",
        "invokeai_workflow" => "invokeai_workflow",
        "invokeai_graph" => "invokeai_graph",
        "dream" => "dream",
        "use_stable_diffusion_model" => "use_stable_diffusion_model",
        "aipromptinformation" => "aipromptinformation",
        "digitalsourcetype" => "digitalsourcetype",
        "comment" => "comment",
        "description" => "description",
        "software" => "software",
        _ => return None,
    })
}

/// ID3 のフレーム（TXXX の description、COMM / COM / TSSE / TSS など）。
fn id3_key(keyword: &str) -> Option<&'static str> {
    if keyword.eq_ignore_ascii_case("COMM") || keyword.eq_ignore_ascii_case("COM") {
        return Some("comment");
    }
    // エンコーダ相当（TSSE / TSS）は分類に使わない。
    if keyword.eq_ignore_ascii_case("TSSE") || keyword.eq_ignore_ascii_case("TSS") {
        return None;
    }
    exact_key(keyword)
}

/// RIFF INFO の FourCC（ICMT=comment。ISFT はエンコーダ名なので分類に使わない）。
fn riff_key(keyword: &str) -> Option<&'static str> {
    if keyword.eq_ignore_ascii_case("ICMT") {
        Some("comment")
    } else {
        None
    }
}

/// `(c)cmt` / `(c)des` / `(c)swr` の後ろ 3 文字（© は呼び出し側で取り除く）。
fn copyright_key(tail: &str) -> Option<&'static str> {
    if tail.eq_ignore_ascii_case("cmt") {
        Some("comment")
    } else if tail.eq_ignore_ascii_case("des") {
        Some("description")
    } else if tail.eq_ignore_ascii_case("swr") {
        Some("software")
    } else {
        None
    }
}

/// 本文が JSON オブジェクトか（AV の prompt は JSON 必須）。
fn is_json_object(body: &str) -> bool {
    matches!(parse_json(body), Some(serde_json::Value::Object(_)))
}

#[cfg(test)]
mod matrix_tests;

#[cfg(test)]
mod signal_tests;

#[cfg(test)]
mod boundary_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    fn record(
        source: Source,
        label: &'static str,
        body: &'static str,
        keyword: Option<&'static str>,
    ) -> RecordView<'static> {
        RecordView {
            source,
            label: Cow::Borrowed(label),
            body: Cow::Borrowed(body),
            keyword: keyword.map(Cow::Borrowed),
            detail: None,
        }
    }

    fn record_with_detail(
        source: Source,
        label: &'static str,
        body: &'static str,
        keyword: Option<&'static str>,
        detail: &'static str,
    ) -> RecordView<'static> {
        RecordView {
            detail: Some(Cow::Borrowed(detail)),
            ..record(source, label, body, keyword)
        }
    }

    fn classify(records: &[RecordView<'_>]) -> TargetType {
        let mut sink = ClassifierSink::default();
        for record in records {
            sink.on_record(record);
        }
        sink.decide().unwrap_or(TargetType::None)
    }

    fn png<'a>(label: &'a str, body: &'a str, keyword: &'a str) -> RecordView<'a> {
        RecordView {
            source: Source::PngText,
            label: Cow::Borrowed(label),
            body: Cow::Borrowed(body),
            keyword: Some(Cow::Borrowed(keyword)),
            detail: None,
        }
    }

    /// §10.1／§10.2 のフィクスチャ（レコード単位）。期待値は仕様書の行き先。
    fn fixtures() -> Vec<(&'static str, Vec<RecordView<'static>>, TargetType)> {
        use Source::*;
        vec![
            // ---- 負例（§10.1） ----
            ("N-01", vec![
                record(JpegExif, "EXIF Software", "Adobe Photoshop 25.0 (Windows)", Some("Software")),
                record(JpegXmp, "XMP CreatorTool", "Adobe Photoshop 25.0 (Windows)", Some("CreatorTool")),
            ], TargetType::None),
            ("N-02", vec![png("Software", "Celsys Studio Tool", "Software")], TargetType::None),
            ("N-03", vec![
                png("Software", "Adobe ImageReady", "Software"),
                record(PngXmp, "XMP Description", "a caption", Some("description")),
                record(PngXmp, "XMP Title", "a title", Some("title")),
            ], TargetType::None),
            ("N-04", vec![], TargetType::None),
            ("N-05", vec![record(JpegXmp, "XMP Description", "a photo caption", Some("description"))], TargetType::None),
            ("N-06", vec![record(WebpXmp, "XMP CreatorTool", "Adobe Photoshop", Some("CreatorTool"))], TargetType::None),
            ("N-07", vec![png("Comment", "edited in MyPainter 2.0", "Comment")], TargetType::None),
            ("N-08", vec![record(JpegExif, "EXIF ImageDescription", "A staircase with Steps: 3", Some("ImageDescription"))], TargetType::None),
            ("N-09", vec![record(PngStealth, "Stealth PNG Info (Alpha) [stealth_pnginfo]", "a workflow diagram, watercolor", None)], TargetType::None),
            ("N-10", vec![record(Trailing, "Trailing Data (after IEND)", "{\"Software\":\"Celsys Studio Tool\"}", None)], TargetType::None),
            ("N-11", vec![record_with_detail(
                JpegComment,
                "Stable Diffusion (A1111)",
                "Steps: 20 photo comment",
                None,
                JPEG_COM_A1111_ONE_MARKER,
            )], TargetType::None),
            ("N-12", vec![png("Comment", "{\"width\":512,\"height\":512}", "Comment")], TargetType::None),
            ("N-13", vec![record(JpegExif, "EXIF UserComment", "the workflow is described here", Some("UserComment"))], TargetType::None),
            ("N-14", vec![record(JpegExif, "EXIF ImageDescription", "Negative prompt: none used", Some("ImageDescription"))], TargetType::None),
            // ---- 正例（§10.2） ----
            ("P-01", vec![png("Stable Diffusion (A1111)", "a cat\nSteps: 20", "parameters")], TargetType::WebUI),
            ("P-02", vec![record(JpegExif, "EXIF UserComment", "a cat\nNegative prompt: blur\nSteps: 20", Some("UserComment"))], TargetType::WebUI),
            ("P-03", vec![png("workflow", "{}", "workflow")], TargetType::ComfyUI),
            ("P-03b", vec![png("prompt", "{\"nodes\":[]}", "prompt")], TargetType::ComfyUI),
            ("P-03c", vec![png("prompt", "\u{feff}{\"nodes\":[]}", "prompt")], TargetType::ComfyUI),
            ("P-04", vec![
                png("NovelAI [Settings]", "{\"steps\":28,\"sampler\":\"k_euler_ancestral\",\"seed\":1}", "Comment"),
                png("Software", "NovelAI", "Software"),
            ], TargetType::NovelAI),
            ("P-04b", vec![png("Software", "NovelAI", "Software")], TargetType::NovelAI),
            ("P-05", vec![record(JpegExif, "EXIF UserComment", "{\"Comment\":\"{}\",\"Description\":\"a cat\"}", Some("UserComment"))], TargetType::NovelAI),
            ("P-06", vec![png("SwarmUI [Params]", "{\"prompt\":\"cat\"}", "sui_image_params")], TargetType::SwarmUI),
            ("P-07", vec![png("InvokeAI", "{\"prompt\":\"cat\"}", "invokeai_metadata")], TargetType::InvokeAI),
            ("P-07b", vec![png("Dream", "\"a cat\" -s 50 -S 12345 -C 7.5 -A k_lms", "Dream")], TargetType::InvokeAI),
            ("P-08", vec![png("Easy Diffusion", "sd_xl_base_1.0", "use_stable_diffusion_model")], TargetType::WebUI),
            ("P-09", vec![record(PngStealth, "Stealth PNG Info (Alpha) [stealth_pnginfo]", "{\"Description\":\"a cat\",\"Source\":\"NovelAI Diffusion 4E7A\",\"sampler\":\"k_euler_ancestral\",\"seed\":1,\"steps\":28,\"scale\":11}", None)], TargetType::NovelAI),
            ("P-10", vec![record(PngStealth, "Stealth PNG Info (RGB) [stealth_rgbcomp]", "{\"nodes\":[],\"links\":[]}", None)], TargetType::ComfyUI),
            ("P-11", vec![
                png("Software", "Midjourney", "Software"),
                record(PngXmp, "XMP Description", "a cat --ar 1:1", Some("description")),
            ], TargetType::WebUI),
            ("P-12", vec![record(PngXmp, "XMP UserComment", "{\"c\":\"a cat\",\"uc\":\"blur\",\"steps\":20,\"sampler\":\"euler\",\"seed\":1,\"size\":\"512x512\"}", Some("UserComment"))], TargetType::WebUI),
            ("P-13", vec![record(PngXmp, "XMP AIPromptInformation", "a cat", Some("AIPromptInformation"))], TargetType::WebUI),
            ("P-13b", vec![record(JpegXmp, "XMP DigitalSourceType", "http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia", Some("DigitalSourceType"))], TargetType::WebUI),
            ("P-14", vec![record_with_detail(
                JpegComment,
                "Stable Diffusion (A1111)",
                "a cat\nNegative prompt: blur\nSteps: 20",
                None,
                JPEG_COM_A1111_BOTH_MARKERS,
            )], TargetType::WebUI),
            ("P-15", vec![
                record(Trailing, "Trailing Data (after IEND)", "a cat\nNegative prompt: blur\nSteps: 20", None),
                record(JpegExif, "EXIF UserComment", "a cat\nSteps: 20", Some("UserComment")),
            ], TargetType::WebUI),
            ("P-15b", vec![record(Trailing, "Trailing Data (after IEND)", "a cat\nNegative prompt: blur\nSteps: 20", None)], TargetType::None),
            ("P-16", vec![
                png("Software", "Celsys Studio Tool", "Software"),
                record(PngStealth, "Stealth PNG Info (Alpha) [stealth_pnginfo]", "{\"Description\":\"a cat\",\"Source\":\"NovelAI Diffusion 4E7A\",\"sampler\":\"k_euler_ancestral\",\"seed\":1,\"steps\":28,\"scale\":11}", None),
            ], TargetType::NovelAI),
            ("P-17", vec![png("Dream", "a cat -s 50 -S 12345", "Dream")], TargetType::None),
            ("P-18", vec![record(JpegXmp, "XMP Description", "a cat --ar 1:1 --v 6", Some("description"))], TargetType::None),
            ("P-19", vec![record(PngXmp, "XMP CreatorTool", "Midjourney", Some("CreatorTool"))], TargetType::WebUI),
            ("P-20", vec![
                png("NovelAI [Settings]", "{\"steps\":28,\"sampler\":\"k_euler_ancestral\"}", "Comment"),
                png("workflow", "{}", "workflow"),
            ], TargetType::ComfyUI),
            ("P-21", vec![
                png("NovelAI [Settings]", "{\"steps\":28,\"sampler\":\"k_euler_ancestral\"}", "Comment"),
                png("SwarmUI [Params]", "{\"prompt\":\"cat\"}", "sui_image_params"),
            ], TargetType::SwarmUI),
            ("P-22", vec![
                record(JpegExif, "EXIF UserComment", "a cat\nNegative prompt: blur", Some("UserComment")),
                record(Trailing, "Trailing Data (after IEND)", "a cat\nNegative prompt: blur\nSteps: 20", None),
            ], TargetType::WebUI),
            ("P-23", vec![
                record(PngStealth, "Stealth PNG Info (Alpha) [stealth_pnginfo]", "novelai style, best quality", None),
                record(Trailing, "Trailing Data (after IEND)", "novelai\nSteps: 20", None),
            ], TargetType::NovelAI),
        ]
    }

    #[test]
    fn fixures_match_their_expected_destinations() {
        let mut failures = Vec::new();
        for (id, records, expected) in fixtures() {
            let actual = classify(&records);
            if actual != expected {
                failures.push(format!("{id}: expected {expected:?}, got {actual:?}"));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// T-06（REQ-CLS-04）: COM の分類は label 文字列に依存しない。
    /// 両マーカーの印がある場合は本文の Version 欄だけを追加で確認する。
    #[test]
    fn t06_com_classification_does_not_depend_on_the_label() {
        // label を任意の文字列に変えても、detail の印が同じなら行き先は変わらない。
        for label in [
            "Stable Diffusion (A1111)",
            "JPEG Comment",
            "任意のラベル",
            "",
        ] {
            let both = [RecordView {
                ..record_with_detail(
                    Source::JpegComment,
                    "Stable Diffusion (A1111)",
                    "a cat\nNegative prompt: blur\nSteps: 20",
                    None,
                    JPEG_COM_A1111_BOTH_MARKERS,
                )
            }];
            let mut both = both;
            both[0].label = Cow::Borrowed(label);
            assert_eq!(
                classify(&both),
                TargetType::WebUI,
                "label={label} with both markers must be WebUI"
            );

            let partial = [RecordView {
                ..record_with_detail(
                    Source::JpegComment,
                    "Stable Diffusion (A1111)",
                    "Steps: 20 photo comment",
                    None,
                    JPEG_COM_A1111_ONE_MARKER,
                )
            }];
            let mut partial = partial;
            partial[0].label = Cow::Borrowed(label);
            assert_eq!(
                classify(&partial),
                TargetType::None,
                "label={label} with one marker must stay unsorted"
            );
        }
        // 印が無い COM は label が A1111 でも確定しない。
        assert_eq!(
            classify(&[record(
                Source::JpegComment,
                "Stable Diffusion (A1111)",
                "a cat\nNegative prompt: blur\nSteps: 20",
                None
            )]),
            TargetType::None
        );
    }

    /// T-14（REQ-INV-01）: 棚卸し表の担体は分類に効かない（各担体のみなら None）。
    #[test]
    fn t14_inventoried_carriers_do_not_classify() {
        let cases: Vec<Vec<RecordView<'static>>> = vec![
            vec![record(Source::JpegExif, "EXIF Make", "Canon", Some("Make"))],
            vec![record(Source::JpegExif, "EXIF Artist", "someone", Some("Artist"))],
            vec![record(Source::JpegExif, "EXIF XPComment", "note", Some("XPComment"))],
            vec![record(
                Source::JpegIptc,
                "IPTC Caption",
                "a caption",
                Some("Caption/Abstract"),
            )],
            vec![record(Source::PngXmp, "XMP Title", "a title", Some("title"))],
            vec![png("Title", "a title", "Title")],
            vec![png("Source", "NovelAI Diffusion V5", "Source")],
            vec![record(
                Source::PngXmp,
                "XMP Description",
                "a cat --ar 1:1",
                Some("description"),
            )],
        ];
        for (index, records) in cases.iter().enumerate() {
            assert_eq!(classify(records), TargetType::None, "case {index}: {records:?}");
        }
    }

    /// T-15（REQ-INV-02）: C2PA 宣言だけを持つ画像は現行では分類されない（既知の制限）。
    /// `Source::C2pa` は enum の予約に留まり、sorter は何もシグナル化しない。
    #[test]
    fn t15_c2pa_only_records_do_not_classify() {
        assert_eq!(
            classify(&[record(
                Source::C2pa,
                "C2PA Manifest",
                r#"{"claim_generator":"test","assertions":["c2pa.actions"]}"#,
                None,
            )]),
            TargetType::None
        );
    }

    /// T-11（REQ-EXT-03(b) / U-4）: 接続証明の無い PNG の未証明レコードは
    /// Trailing と同じ隔離に置かれ、単独では確定しない。
    #[test]
    fn t11_unproven_png_records_are_only_weak_evidence() {
        // A1111 本文でも、未証明レコード単独では確定しない（trailing_weak 1 票のみ）。
        assert_eq!(
            classify(&[record(
                Source::PngUnproven,
                "Stable Diffusion (A1111)",
                "a cat\nNegative prompt: blur\nSteps: 20",
                Some("parameters"),
            )]),
            TargetType::None
        );
        // NovelAI の語でも単独では確定しない。
        assert_eq!(
            classify(&[record(
                Source::PngUnproven,
                "Comment",
                "novelai style",
                Some("Comment"),
            )]),
            TargetType::None
        );
        // 他の弱シグナルと併存すれば 2 種類の複合として効く（Trailing と同じ）。
        assert_eq!(
            classify(&[
                record(
                    Source::PngUnproven,
                    "Stable Diffusion (A1111)",
                    "a cat\nSteps: 20",
                    Some("parameters"),
                ),
                record(
                    Source::JpegExif,
                    "EXIF UserComment",
                    "a cat\nNegative prompt: blur",
                    Some("UserComment"),
                ),
            ]),
            TargetType::WebUI
        );
    }


    // ---- AV（動画・音声）レコードの分類 ----

    /// AV 経路を有効化した sink で分類する。
    fn classify_av(records: &[RecordView<'_>]) -> TargetType {
        let mut sink = ClassifierSink::with_av();
        for record in records {
            sink.on_record(record);
        }
        sink.decide().unwrap_or(TargetType::None)
    }

    const BOTH_MARKERS: &str = "a cat\nNegative prompt: blur\nSteps: 20";

    /// 動的に組み立てた本文を持つレコード。
    fn record_owned(
        source: Source,
        label: &'static str,
        body: String,
        keyword: Option<&'static str>,
    ) -> RecordView<'static> {
        RecordView {
            source,
            label: Cow::Borrowed(label),
            body: Cow::Owned(body),
            keyword: keyword.map(Cow::Borrowed),
            detail: None,
        }
    }

    fn av<'a>(source: Source, body: &'a str, keyword: &'a str) -> RecordView<'a> {
        RecordView {
            source,
            label: Cow::Borrowed("AV"),
            body: Cow::Borrowed(body),
            keyword: Some(Cow::Borrowed(keyword)),
            detail: None,
        }
    }

    fn av_detail<'a>(
        source: Source,
        body: &'a str,
        keyword: &'a str,
        detail: &'a str,
    ) -> RecordView<'a> {
        RecordView {
            detail: Some(Cow::Borrowed(detail)),
            ..av(source, body, keyword)
        }
    }

    #[test]
    fn av_strong_signals_classify() {
        // mdta の prompt（JSON）→ ComfyUI。
        assert_eq!(
            classify_av(&[av(Source::Mp4Meta, "{\"1\":{\"class_type\":\"KSampler\"}}", "prompt")]),
            TargetType::ComfyUI
        );
        // Matroska の workflow → ComfyUI。
        assert_eq!(
            classify_av(&[av(Source::MatroskaTag, "{}", "WORKFLOW")]),
            TargetType::ComfyUI
        );
        // FLAC の prompt（JSON）→ ComfyUI。
        assert_eq!(
            classify_av(&[av(Source::FlacComment, "{\"a\":1}", "prompt")]),
            TargetType::ComfyUI
        );
        // ID3 の parameters → WebUI。
        assert_eq!(
            classify_av(&[av(Source::Id3, "a cat\nSteps: 20", "parameters")]),
            TargetType::WebUI
        );
        // RIFF の ICMT（両マーカー）→ WebUI。
        assert_eq!(
            classify_av(&[av(
                Source::RiffInfo,
                "a cat\nNegative prompt: blur\nSteps: 20",
                "ICMT"
            )]),
            TargetType::WebUI
        );
        // GIF の comment（両マーカー）→ WebUI。
        assert_eq!(
            classify_av(&[av(
                Source::GifComment,
                "a cat\nNegative prompt: blur\nSteps: 20",
                "comment"
            )]),
            TargetType::WebUI
        );
        // SwarmUI / InvokeAI / Easy Diffusion。
        assert_eq!(
            classify_av(&[av(Source::FlacComment, "{\"prompt\":\"cat\"}", "sui_image_params")]),
            TargetType::SwarmUI
        );
        assert_eq!(
            classify_av(&[av(Source::MatroskaTag, "{\"prompt\":\"cat\"}", "invokeai_metadata")]),
            TargetType::InvokeAI
        );
        assert_eq!(
            classify_av(&[av(Source::FlacComment, "sd_xl", "use_stable_diffusion_model")]),
            TargetType::WebUI
        );
    }

    #[test]
    fn av_generation_keys_outside_the_table_do_not_classify() {
        for (source, keyword) in [
            (Source::FlacComment, "positiveprompt"),
            (Source::FlacComment, "negativeprompt"),
            (Source::FlacComment, "uc"),
            (Source::FlacComment, "generationparameters"),
            (Source::FlacComment, "ai_prompt"),
            (Source::MatroskaTag, "MODEL"),
            (Source::Id3, "TSSE"),
            (Source::RiffInfo, "ISFT"),
        ] {
            assert_eq!(
                classify_av(&[av(source, "a cat\nNegative prompt: blur\nSteps: 20", keyword)]),
                TargetType::None,
                "{source:?} {keyword}"
            );
        }
    }

    #[test]
    fn av_comment_needs_the_body_markers() {
        // マーカー無しは弱票にもならない。
        assert_eq!(
            classify_av(&[av(Source::FlacComment, "a cat", "comment")]),
            TargetType::None
        );
        // 片方だけは弱 1 票に留まる。
        assert_eq!(
            classify_av(&[av(Source::Id3, "Steps: 20", "COMM")]),
            TargetType::None
        );
        // 両マーカーは中シグナルで確定する。
        assert_eq!(
            classify_av(&[av(Source::Id3, "Negative prompt: blur\nSteps: 20", "COMM")]),
            TargetType::WebUI
        );
    }

    #[test]
    fn av_software_matches_ai_tool_names_only() {
        assert_eq!(
            classify_av(&[av(Source::Mp4Legacy, "NovelAI Diffusion", "\u{a9}swr")]),
            TargetType::NovelAI
        );
        assert_eq!(
            classify_av(&[av(Source::FlacComment, "AUTOMATIC1111", "software")]),
            TargetType::WebUI
        );
        assert_eq!(
            classify_av(&[av(Source::FlacComment, "Adobe Photoshop", "software")]),
            TargetType::None
        );
    }

    #[test]
    fn av_key_normalization() {
        // mdta は leaf 化して引く。
        assert_eq!(
            classify_av(&[av(
                Source::Mp4Meta,
                "{\"x\":{\"class_type\":\"KSampler\"}}",
                "com.apple.quicktime.prompt"
            )]),
            TargetType::ComfyUI
        );
        // Vorbis / Matroska は小文字化して引く。
        assert_eq!(
            classify_av(&[av(Source::OggComment, "{\"a\":1}", "PROMPT")]),
            TargetType::ComfyUI
        );
        // ID3 / mdta は完全一致（`Prompt` の資本化表記は既知の制限で分類しない）。
        assert_eq!(
            classify_av(&[av(Source::Id3, "{\"a\":1}", "Prompt")]),
            TargetType::None
        );
        // XMP 由来は既存アーム（CreatorTool の AI 名照合）で判定する。
        assert_eq!(
            classify_av(&[av(Source::Mp4Xmp, "NovelAI", "CreatorTool")]),
            TargetType::NovelAI
        );
        assert_eq!(
            classify_av(&[av(Source::GifXmp, "AUTOMATIC1111", "CreatorTool")]),
            TargetType::WebUI
        );
        // AV の小文字キーは XMP 由来では効かない（既存アームのみ）。
        assert_eq!(
            classify_av(&[av(Source::Mp4Xmp, "a cat\nSteps: 20", "comment")]),
            TargetType::None
        );
    }

    #[test]
    fn av_prompt_requires_a_json_object() {
        // スカラーは強・弱いずれのシグナルにもしない。
        assert_eq!(
            classify_av(&[av(Source::FlacComment, "a cat", "prompt")]),
            TargetType::None
        );
        // 空本文は強シグナルにしない。
        assert_eq!(
            classify_av(&[av(Source::FlacComment, "", "workflow")]),
            TargetType::None
        );
        // バイナリ値（bytes= トークン）は無視する。
        assert_eq!(
            classify_av(&[av_detail(
                Source::MatroskaTag,
                "{}",
                "workflow",
                "bytes=00"
            )]),
            TargetType::None
        );
    }

    #[test]
    fn av_records_are_ignored_by_the_default_sink() {
        // sd_meta_cleanup は AV 経路を有効化しない（現行挙動のまま）。
        let records = [
            av(Source::Mp4Meta, "{\"1\":{\"class_type\":\"KSampler\"}}", "prompt"),
            av(Source::MatroskaTag, "{}", "WORKFLOW"),
            av(Source::FlacComment, "a cat\nNegative prompt: blur\nSteps: 20", "comment"),
            av_detail(Source::Mp4Xmp, "{}", "prompt", AV_FALLBACK_UNPROVEN),
            av_detail(Source::Mp4Xmp, "\"workflow\"", "UserComment", AV_FALLBACK_UNPROVEN),
        ];
        let mut sink = ClassifierSink::default();
        for record in &records {
            sink.on_record(record);
        }
        assert_eq!(sink.decide(), None);

        // AV Source の全種を網羅する（証明済み・unproven の双方）。
        let av_sources = [
            Source::Mp4Meta,
            Source::Mp4Legacy,
            Source::Mp4Xmp,
            Source::MatroskaTag,
            Source::FlacComment,
            Source::OggComment,
            Source::Id3,
            Source::RiffInfo,
            Source::GifComment,
            Source::GifXmp,
        ];
        for source in av_sources {
            let mut sink = ClassifierSink::default();
            for record in [
                av(source, "{\"a\":1}", "prompt"),
                av(source, "{}", "workflow"),
                av(source, "a cat\nNegative prompt: blur\nSteps: 20", "comment"),
                av_detail(source, "{\"a\":1}", "prompt", AV_FALLBACK_UNPROVEN),
                av_detail(source, "{}", "workflow", AV_FALLBACK_UNPROVEN),
            ] {
                sink.on_record(&record);
            }
            assert_eq!(sink.decide(), None, "{source:?}");
        }
    }

    #[test]
    fn unproven_av_records_are_isolated_as_weak_votes() {
        // 単独では確定しない。
        assert_eq!(
            classify_av(&[av_detail(
                Source::Mp4Xmp,
                "{\"a\":1}",
                "prompt",
                AV_FALLBACK_UNPROVEN
            )]),
            TargetType::None
        );
        // 同方向の異なる種類が 2 つで確定する（ComfyUI 方向）。
        assert_eq!(
            classify_av(&[
                av_detail(Source::Mp4Xmp, "{\"a\":1}", "prompt", AV_FALLBACK_UNPROVEN),
                av_detail(Source::Mp4Meta, "{}", "workflow", AV_FALLBACK_UNPROVEN),
            ]),
            TargetType::ComfyUI
        );
        // WebUI 方向（steps + negprompt）。
        assert_eq!(
            classify_av(&[
                av_detail(Source::MatroskaTag, "Steps: 20", "comment", AV_FALLBACK_UNPROVEN),
                av_detail(
                    Source::MatroskaTag,
                    "Negative prompt: blur",
                    "comment",
                    AV_FALLBACK_UNPROVEN
                ),
            ]),
            TargetType::WebUI
        );
        // SwarmUI 方向は異なるキー 2 種で確定する。
        assert_eq!(
            classify_av(&[
                av_detail(Source::FlacComment, "x", "sui_image_params", AV_FALLBACK_UNPROVEN),
                av_detail(Source::FlacComment, "y", "sui_extra_data", AV_FALLBACK_UNPROVEN),
            ]),
            TargetType::SwarmUI
        );
        // 値検証に落ちたレコードは弱票にならない。
        assert_eq!(
            classify_av(&[
                av_detail(Source::FlacComment, "a cat", "prompt", AV_FALLBACK_UNPROVEN),
                av_detail(Source::FlacComment, "a cat", "workflow", AV_FALLBACK_UNPROVEN),
            ]),
            TargetType::None
        );
    }


    #[test]
    fn unproven_parameters_is_only_a_weak_vote() {
        // sui 非含有: WebUI 方向の弱票。単独では確定しない。
        assert_eq!(
            classify_av(&[av_detail(Source::Mp4Meta, "a cat\nSteps: 20", "parameters", AV_FALLBACK_UNPROVEN)]),
            TargetType::None
        );
        // WebUI 方向の別種と複合すれば確定する。
        assert_eq!(
            classify_av(&[
                av_detail(Source::Mp4Meta, "a cat\nSteps: 20", "parameters", AV_FALLBACK_UNPROVEN),
                av_detail(Source::Mp4Meta, "x", "aipromptinformation", AV_FALLBACK_UNPROVEN),
            ]),
            TargetType::WebUI
        );
        // sui 含有: SwarmUI 方向のみ。WebUI 方向には数えない。
        assert_eq!(
            classify_av(&[av_detail(
                Source::Mp4Meta,
                "{\"sui_image_params\":{}}",
                "parameters",
                AV_FALLBACK_UNPROVEN
            )]),
            TargetType::None
        );
        assert_eq!(
            classify_av(&[
                av_detail(
                    Source::Mp4Meta,
                    "{\"sui_image_params\":{}}",
                    "parameters",
                    AV_FALLBACK_UNPROVEN
                ),
                av_detail(Source::Mp4Meta, "y", "sui_extra_data", AV_FALLBACK_UNPROVEN),
            ]),
            TargetType::SwarmUI
        );
    }

    #[test]
    fn xmp_usercomment_evaluates_all_arms_independently() {
        let drawthings = "{\"c\":\"a cat\",\"steps\":20,\"sampler\":\"euler\",\"seed\":1,\"size\":\"512x512\"}";
        // Draw Things と Steps が同時でも、unproven は WebUI 方向 1 票に丸める（単独では確定しない）。
        assert_eq!(
            classify_av(&[av_detail(
                Source::Mp4Xmp,
                &format!("{}\nSteps: 20", drawthings),
                "UserComment",
                AV_FALLBACK_UNPROVEN
            )]),
            TargetType::None
        );
        // 排他分岐にしない: パック（NovelAI 方向）と本文マーカー（WebUI 方向）が同居し、
        // さらに WebUI 方向の別種が加われば 2 種類で確定する。
        assert_eq!(
            classify_av(&[
                av_detail(
                    Source::Mp4Xmp,
                    "{\"Comment\":\"{}\",\"Description\":\"a cat\"}\nSteps: 20",
                    "UserComment",
                    AV_FALLBACK_UNPROVEN
                ),
                av_detail(Source::Mp4Xmp, "z", "AIPromptInformation", AV_FALLBACK_UNPROVEN),
            ]),
            TargetType::WebUI
        );
    }

    #[test]
    fn proven_and_unproven_comfy_recorded_count_as_one_kind() {
        // 証明済みの workflow 部分一致（記録弱）と unproven の同種は 1 種類。
        assert_eq!(
            classify_av(&[
                av(Source::PngXmp, "\"workflow\" is here", "UserComment"),
                av_detail(Source::Mp4Xmp, "\"workflow\"", "UserComment", AV_FALLBACK_UNPROVEN),
            ]),
            TargetType::None
        );
        // unproven の workflow キーが加われば 2 種類で確定する。
        assert_eq!(
            classify_av(&[
                av(Source::PngXmp, "\"workflow\" is here", "UserComment"),
                av_detail(Source::Mp4Meta, "{}", "workflow", AV_FALLBACK_UNPROVEN),
            ]),
            TargetType::ComfyUI
        );
    }

    #[test]
    fn lowercase_av_keys_match_the_capitalised_aliases() {
        // Mdta の leaf 化後・Id3 の小文字も資本化別名と同じに扱う。
        assert_eq!(
            classify_av(&[av(Source::Mp4Meta, BOTH_MARKERS, "com.apple.quicktime.comment")]),
            TargetType::WebUI
        );
        assert_eq!(
            classify_av(&[av(Source::Id3, BOTH_MARKERS, "comment")]),
            TargetType::WebUI
        );
        assert_eq!(
            classify_av(&[av(Source::Id3, BOTH_MARKERS, "description")]),
            TargetType::WebUI
        );
        assert_eq!(
            classify_av(&[av(Source::Id3, "NovelAI", "software")]),
            TargetType::NovelAI
        );
    }

    #[test]
    fn lowercase_dream_is_classified_for_id3_and_mdta() {
        let dream = "\"a cat\" -s 50 -S 12345 -C 7.5 -A k_lms";
        // Id3 / mdta は小文字の正規形も受ける。
        assert_eq!(
            classify_av(&[av(Source::Id3, dream, "dream")]),
            TargetType::InvokeAI
        );
        assert_eq!(
            classify_av(&[av(Source::Mp4Meta, dream, "com.apple.quicktime.dream")]),
            TargetType::InvokeAI
        );
        // XMP 由来の小文字キーは既存アームのみ（分類しない）。
        assert_eq!(
            classify_av(&[av(Source::Mp4Xmp, dream, "dream")]),
            TargetType::None
        );
    }

    #[test]
    fn easy_diffusion_signal_precedes_novelai_like_the_image_arm() {
        // use_stable_diffusion_model は Easy Diffusion 段（NovelAI 強より優先される）。
        assert_eq!(
            classify_av(&[
                av(Source::FlacComment, "sd_xl", "use_stable_diffusion_model"),
                av(Source::FlacComment, "NovelAI", "software"),
            ]),
            TargetType::WebUI
        );
    }

    #[test]
    fn weak_complex_priority_and_order_independence() {
        let swarm = av_detail(Source::FlacComment, "x", "sui_image_params", AV_FALLBACK_UNPROVEN);
        let swarm2 = av_detail(Source::FlacComment, "y", "sui_extra_data", AV_FALLBACK_UNPROVEN);
        let invoke = av_detail(Source::MatroskaTag, "z", "invokeai_metadata", AV_FALLBACK_UNPROVEN);
        let invoke2 = av_detail(Source::MatroskaTag, "w", "invokeai_graph", AV_FALLBACK_UNPROVEN);
        // SwarmUI > InvokeAI。
        assert_eq!(
            classify_av(&[swarm.clone(), swarm2.clone(), invoke.clone(), invoke2.clone()]),
            TargetType::SwarmUI
        );
        // 逆順でも同じ（順序に依存しない）。
        assert_eq!(
            classify_av(&[invoke2, invoke, swarm2, swarm]),
            TargetType::SwarmUI
        );
        // InvokeAI 方向の 2 種でも確定する。
        assert_eq!(
            classify_av(&[
                av_detail(Source::MatroskaTag, "a", "invokeai_metadata", AV_FALLBACK_UNPROVEN),
                av_detail(Source::MatroskaTag, "b", "invokeai_graph", AV_FALLBACK_UNPROVEN),
            ]),
            TargetType::InvokeAI
        );
        // NovelAI 方向（パック + ツール名）。
        assert_eq!(
            classify_av(&[
                av_detail(
                    Source::Mp4Xmp,
                    "{\"Comment\":\"{}\",\"Description\":\"a cat\"}",
                    "UserComment",
                    AV_FALLBACK_UNPROVEN
                ),
                av_detail(Source::FlacComment, "NovelAI", "software", AV_FALLBACK_UNPROVEN),
            ]),
            TargetType::NovelAI
        );
    }


    // ---- A1111 形式本文の Version 欄・EXIF JSON・DigitalSourceType ----

    /// 実サンプル形の A1111 本文（設定行の末尾側に Version: ComfyUI）。
    const COMFY_A1111: &str = "a cat\nNegative prompt: blur\nSteps: 20, Sampler: euler, CFG scale: 8.0, Seed: 123, Size: 1x1, Model hash: abc, Model: x, VAE hash: def, VAE: y, TI hashes: \"\", Version: ComfyUI, Hashes: {\"model\": \"abc\"}";
    /// 本物の A1111（Version は版数）。
    const WEBUI_A1111: &str = "a cat\nNegative prompt: blur\nSteps: 20, Sampler: euler, CFG scale: 8.0, Seed: 123, Version: v1.10.1";

    #[test]
    fn version_comfyui_marks_the_carriers_as_comfyui() {
        // 1. EXIF UserComment（実サンプル形）。
        assert_eq!(
            classify(&[record(Source::JpegExif, "EXIF UserComment", COMFY_A1111, Some("UserComment"))]),
            TargetType::ComfyUI
        );
        // 2. PNG parameters。
        assert_eq!(
            classify(&[png("Stable Diffusion (A1111)", COMFY_A1111, "parameters")]),
            TargetType::ComfyUI
        );
        // 4. ImageDescription（両マーカー）。
        assert_eq!(
            classify(&[record(
                Source::JpegExif,
                "EXIF ImageDescription",
                COMFY_A1111,
                Some("ImageDescription")
            )]),
            TargetType::ComfyUI
        );
        // 5. AIPromptInformation。
        assert_eq!(
            classify(&[record(
                Source::PngXmp,
                "XMP AIPromptInformation",
                COMFY_A1111,
                Some("AIPromptInformation")
            )]),
            TargetType::ComfyUI
        );
        // 6. JPEG COM 両マーカー。
        assert_eq!(
            classify(&[record_with_detail(
                Source::JpegComment,
                "Stable Diffusion (A1111)",
                COMFY_A1111,
                None,
                JPEG_COM_A1111_BOTH_MARKERS
            )]),
            TargetType::ComfyUI
        );
        // 7. AV parameters と AV XMP UserComment。
        assert_eq!(
            classify_av(&[av(Source::Mp4Meta, COMFY_A1111, "parameters")]),
            TargetType::ComfyUI
        );
        assert_eq!(
            classify_av(&[av(Source::Mp4Xmp, COMFY_A1111, "UserComment")]),
            TargetType::ComfyUI
        );
        // 8. CRLF 終端・値の後の末尾空白。
        let crlf = format!(
            "{}\r\n",
            COMFY_A1111.replace(", Hashes: {\"model\": \"abc\"}", ", Hashes: {}, Version: ComfyUI  ")
        );
        let owned = [record_owned(Source::JpegExif, "EXIF UserComment", crlf, Some("UserComment"))];
        assert_eq!(classify(&owned), TargetType::ComfyUI);
    }

    #[test]
    fn version_field_negative_cases() {
        // 10. 引用行の後に実設定行（Version: v1.10.1）がある → WebUI。
        let quoted = "a cat\nNegative prompt: blur\nSteps: 20, Version: ComfyUI\nSteps: 20, Sampler: euler, Version: v1.10.1";
        assert_eq!(
            classify(&[record(Source::JpegExif, "EXIF UserComment", quoted, Some("UserComment"))]),
            TargetType::WebUI
        );
        // 参考: 本物の A1111（Version は版数）は WebUI のまま。
        assert_eq!(
            classify(&[record(
                Source::JpegExif,
                "EXIF UserComment",
                WEBUI_A1111,
                Some("UserComment")
            )]),
            TargetType::WebUI
        );
        // 11. Version 欄が無い → WebUI 中。
        assert_eq!(
            classify(&[record(
                Source::JpegExif,
                "EXIF UserComment",
                "a cat\nNegative prompt: blur\nSteps: 20, Sampler: euler",
                Some("UserComment")
            )]),
            TargetType::WebUI
        );
        // 12. 表記揺れは受けない（版数併記・空白なし・小文字）。
        for body in [
            "a cat\nNegative prompt: blur\nSteps: 20, Version: ComfyUI v0.3",
            "a cat\nNegative prompt: blur\nSteps: 20, Version:ComfyUI",
            "a cat\nNegative prompt: blur\nSteps: 20, Version: comfyui",
        ] {
            assert_eq!(
                classify(&[record(Source::JpegExif, "EXIF UserComment", body, Some("UserComment"))]),
                TargetType::WebUI,
                "{body}"
            );
        }
        // 13. JPEG COM 片マーカーは本文を読まない。
        assert_eq!(
            classify(&[record_with_detail(
                Source::JpegComment,
                "Stable Diffusion (A1111)",
                COMFY_A1111,
                None,
                JPEG_COM_A1111_ONE_MARKER
            )]),
            TargetType::None
        );
        // 14. Trailing / PngUnproven は弱票のまま。
        assert_eq!(
            classify(&[record(Source::Trailing, "Trailing Data (after IEND)", COMFY_A1111, None)]),
            TargetType::None
        );
        assert_eq!(
            classify(&[record(
                Source::PngUnproven,
                "Stable Diffusion (A1111)",
                COMFY_A1111,
                Some("parameters")
            )]),
            TargetType::None
        );
        // 15. PNG Comment は範囲外（未仕分けのまま）。
        assert_eq!(
            classify(&[png("Comment", COMFY_A1111, "Comment")]),
            TargetType::None
        );
    }

    #[test]
    fn unproven_av_version_is_a_weak_vote_only() {
        // 16. 単独では確定しない。
        assert_eq!(
            classify_av(&[av_detail(
                Source::Mp4Meta,
                COMFY_A1111,
                "parameters",
                AV_FALLBACK_UNPROVEN
            )]),
            TargetType::None
        );
        // 同一本文から WebUI 方向の票を立てない（WebUI 票が 1 種だけでは確定しない）。
        assert_eq!(
            classify_av(&[
                av_detail(Source::Mp4Meta, COMFY_A1111, "parameters", AV_FALLBACK_UNPROVEN),
                av_detail(Source::Mp4Xmp, "x", "AIPromptInformation", AV_FALLBACK_UNPROVEN),
            ]),
            TargetType::None
        );
        // ComfyUI 方向の別種と複合すれば確定する。
        assert_eq!(
            classify_av(&[
                av_detail(Source::Mp4Meta, COMFY_A1111, "parameters", AV_FALLBACK_UNPROVEN),
                av_detail(Source::Mp4Meta, "{}", "workflow", AV_FALLBACK_UNPROVEN),
            ]),
            TargetType::ComfyUI
        );
    }

    #[test]
    fn version_outside_the_window_is_not_detected() {
        // 17. 先頭 64KiB の外に設定行がある UserComment は未仕分けのまま。
        let mut body = String::from("a cat\n");
        body.push_str(&"z".repeat(TEXT_SCAN_LIMIT));
        body.push_str("\nNegative prompt: blur\nSteps: 20, Version: ComfyUI");
        let records = [RecordView {
            source: Source::JpegExif,
            label: Cow::Borrowed("EXIF UserComment"),
            body: Cow::Owned(body),
            keyword: Some(Cow::Borrowed("UserComment")),
            detail: None,
        }];
        assert_eq!(classify(&records), TargetType::None);
    }

    #[test]
    fn version_comfyui_wins_by_the_existing_priority() {
        // 18. NovelAI パックと同居 → ComfyUI。
        let pack = format!("{{\"Comment\":\"{{}}\",\"Description\":\"a cat\"}}\n{}", COMFY_A1111);
        let owned = [record_owned(Source::JpegExif, "EXIF UserComment", pack, Some("UserComment"))];
        assert_eq!(classify(&owned), TargetType::ComfyUI);
        // 19. sui_image_params 含有 → SwarmUI。
        let sui = format!("{}\n\"sui_image_params\"", COMFY_A1111);
        assert_eq!(
            classify(&[png("A1111", &sui, "parameters")]),
            TargetType::SwarmUI
        );
    }

    #[test]
    fn exif_json_carriers_mark_comfyui() {
        let workflow = "{\"nodes\":[],\"links\":[]}";
        let prompt = "{\"1\":{\"class_type\":\"KSampler\"}}";
        let lowercase = format!("workflow:{}", workflow);
        let prompt_prefix = format!("prompt: {}", prompt);
        let no_version = "a cat\nNegative prompt: blur\nSteps: 20, Sampler: euler";
        // 20. Model=prompt:{...} / Make=workflow:{...}、UserComment は Version 無し。
        let with_json = [
            record_owned(Source::JpegExif, "EXIF Model", prompt_prefix, Some("Model")),
            record_owned(Source::JpegExif, "EXIF Make", lowercase, Some("Make")),
            record(Source::JpegExif, "EXIF UserComment", no_version, Some("UserComment")),
        ];
        assert_eq!(classify(&with_json), TargetType::ComfyUI);
        // 大文字接頭辞＋空白形。
        assert_eq!(
            classify(&[record(
                Source::JpegExif,
                "EXIF Model",
                "Workflow: {\"nodes\":[],\"links\":[]}",
                Some("Model")
            )]),
            TargetType::ComfyUI
        );
        // 21. ULTools 形（接頭辞なし生 JSON）。
        assert_eq!(
            classify(&[
                record(Source::JpegExif, "EXIF Make", prompt, Some("Make")),
                record(Source::JpegExif, "EXIF ImageDescription", workflow, Some("ImageDescription")),
                record(Source::JpegExif, "EXIF UserComment", no_version, Some("UserComment")),
            ]),
            TargetType::ComfyUI
        );
    }

    #[test]
    fn exif_json_carrier_validates_the_structure() {
        let workflow_with_markers =
            "workflow:{\"nodes\":[],\"links\":[],\"note\":\"a cat\\nNegative prompt: blur\\nSteps: 20\"}";
        // 21b. 接頭辞＋構造検証を通る JSON は ComfyUI。
        assert_eq!(
            classify(&[record(
                Source::JpegExif,
                "EXIF ImageDescription",
                workflow_with_markers,
                Some("ImageDescription")
            )]),
            TargetType::ComfyUI
        );
        // 接頭辞のみで JSON でない → 現行挙動（ImageDescription は両マーカーで WebUI 中、
        // Model は sui 部分一致のみ）。
        assert_eq!(
            classify(&[record(
                Source::JpegExif,
                "EXIF ImageDescription",
                "workflow: not json\nNegative prompt: blur\nSteps: 20",
                Some("ImageDescription")
            )]),
            TargetType::WebUI
        );
        assert_eq!(
            classify(&[record(
                Source::JpegExif,
                "EXIF Model",
                "workflow: not json\nNegative prompt: blur\nSteps: 20",
                Some("Model")
            )]),
            TargetType::None
        );
        // 構造検証を通らない任意 JSON → 現行（未仕分け）。
        assert_eq!(
            classify(&[record(
                Source::JpegExif,
                "EXIF Model",
                "prompt:{\"caption\":\"a cat\"}",
                Some("Model")
            )]),
            TargetType::None
        );
        // 空オブジェクト workflow:{} → 現行（未仕分け）。
        assert_eq!(
            classify(&[record(Source::JpegExif, "EXIF Model", "workflow:{}", Some("Model"))]),
            TargetType::None
        );
    }

    #[test]
    fn digital_source_type_requires_an_exact_match() {
        // 22. 合成宣言は拾わない。
        for body in [
            "http://cv.iptc.org/newscodes/digitalsourcetype/compositeWithTrainedAlgorithmicMedia",
            "compositeWithTrainedAlgorithmicMedia",
        ] {
            assert_eq!(
                classify(&[record(
                    Source::JpegXmp,
                    "XMP DigitalSourceType",
                    body,
                    Some("DigitalSourceType")
                )]),
                TargetType::None,
                "{body}"
            );
            assert_eq!(
                classify_av(&[av(Source::Mp4Xmp, body, "DigitalSourceType")]),
                TargetType::None,
                "{body}"
            );
        }
        // 完全一致・末尾一致は WebUI（画像・AV 両経路）。
        assert_eq!(
            classify(&[record(
                Source::JpegXmp,
                "XMP DigitalSourceType",
                "http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia",
                Some("DigitalSourceType")
            )]),
            TargetType::WebUI
        );
        assert_eq!(
            classify_av(&[av(
                Source::Mp4Xmp,
                "http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia/",
                "DigitalSourceType"
            )]),
            TargetType::WebUI
        );
    }


    #[test]
    fn version_window_handles_alignment_and_truncation() {
        // 本文 1 行（改行なし）の先頭が設定行でも検出する（末尾窓を使う parameters）。
        assert_eq!(
            classify(&[png("A1111", "Steps: 20, Version: ComfyUI", "parameters")]),
            TargetType::ComfyUI
        );
        // 末尾窓の開始位置がちょうど設定行の行頭に一致する場合も検出する。
        let mut setting = String::from("Steps: 20, Version: ComfyUI, Pad: ");
        setting.push_str(&"x".repeat(TEXT_SCAN_LIMIT - setting.len()));
        assert_eq!(setting.len(), TEXT_SCAN_LIMIT);
        let exact = format!("{}\n{}", "p".repeat(11), setting);
        let owned = [record_owned(Source::PngText, "Stable Diffusion (A1111)", exact, Some("parameters"))];
        assert_eq!(classify(&owned), TargetType::ComfyUI);

        // 先頭窓の終端で値が切れる場合（`ComfyUI v0.3` の直後で切れる）は検出しない。
        let head_line = "Steps: 20, Version: ComfyUI";
        let mut body = "y".repeat(TEXT_SCAN_LIMIT - 1 - head_line.len());
        body.push('\n');
        body.push_str(head_line);
        body.push_str(" v0.3");
        assert_eq!(body.as_bytes()[TEXT_SCAN_LIMIT - 1], b'I');
        let owned = [record_owned(Source::JpegExif, "EXIF UserComment", body, Some("UserComment"))];
        assert_eq!(classify(&owned), TargetType::None);
    }

    #[test]
    fn version_value_terminated_by_nul_padding_is_detected() {
        let body = format!("{}\0\0\0", COMFY_A1111.replace(", Hashes: {\"model\": \"abc\"}", ", Hashes: {}, Version: ComfyUI"));
        let owned = [record_owned(Source::JpegExif, "EXIF UserComment", body, Some("UserComment"))];
        assert_eq!(classify(&owned), TargetType::ComfyUI);
    }

    #[test]
    fn exif_json_carriers_are_each_sufficient_alone() {
        let workflow = "{\"nodes\":[],\"links\":[]}";
        let prompt = "{\"1\":{\"class_type\":\"KSampler\"}}";
        for (keyword, body) in [
            ("Make", format!("workflow:{}", workflow)),
            ("Model", format!("prompt: {}", prompt)),
            ("ImageDescription", workflow.to_string()),
        ] {
            let owned = [record_owned(Source::JpegExif, "EXIF", body, Some(keyword))];
            assert_eq!(classify(&owned), TargetType::ComfyUI, "{keyword}");
        }
    }

    #[test]
    fn version_comfyui_beats_the_novelai_pack_only_when_present() {
        let pack = "{\"Comment\":\"{}\",\"Description\":\"a cat\"}";
        // Version 無しの対照: パックのみなら NovelAI。
        assert_eq!(
            classify(&[record(Source::JpegExif, "EXIF UserComment", pack, Some("UserComment"))]),
            TargetType::NovelAI
        );
        let with_version = format!("{}\nSteps: 20, Version: ComfyUI", pack);
        let owned = [record_owned(Source::JpegExif, "EXIF UserComment", with_version, Some("UserComment"))];
        assert_eq!(classify(&owned), TargetType::ComfyUI);
    }

    #[test]
    fn unproven_version_vote_is_not_merged_with_comfy_recorded() {
        // 1 レコードに Version と "workflow" 文字列が同居しても ComfyUI 方向は 1 票。
        let both = format!("{}\n\"workflow\"", COMFY_A1111);
        assert_eq!(
            classify_av(&[av_detail(Source::Mp4Xmp, &both, "UserComment", AV_FALLBACK_UNPROVEN)]),
            TargetType::None
        );
        // 別レコードなら kinds が異なるため 2 票で確定する（既存種に畳まれていない）。
        assert_eq!(
            classify_av(&[
                av_detail(Source::Mp4Meta, COMFY_A1111, "parameters", AV_FALLBACK_UNPROVEN),
                av_detail(Source::Mp4Xmp, "\"workflow\"", "UserComment", AV_FALLBACK_UNPROVEN),
            ]),
            TargetType::ComfyUI
        );
    }

    #[test]
    fn av_digital_source_type_requires_an_exact_match_on_the_non_xmp_path() {
        // Mp4Meta（非 XMP）でも合成宣言は拾わない。
        assert_eq!(
            classify_av(&[av(
                Source::Mp4Meta,
                "http://cv.iptc.org/newscodes/digitalsourcetype/compositeWithTrainedAlgorithmicMedia",
                "digitalsourcetype"
            )]),
            TargetType::None
        );
        // 完全一致・末尾一致は WebUI。
        assert_eq!(
            classify_av(&[av(
                Source::Mp4Meta,
                "http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia",
                "digitalsourcetype"
            )]),
            TargetType::WebUI
        );
    }

    /// T-41: AI 生成ツール名の表の内容を固定する。
    #[test]
    fn t41_ai_tool_table_has_no_non_ai_names() {
        assert_eq!(
            AI_TOOL_NAMES,
            &[
                "Midjourney",
                "NovelAI",
                "Stable Diffusion",
                "AUTOMATIC1111",
                "Forge",
                "InvokeAI",
                "SwarmUI",
                "Draw Things",
            ]
        );
        for non_ai in [
            "Adobe",
            "Photoshop",
            "Celsys",
            "ImageReady",
            "GIMP",
            "ComfyUI",
        ] {
            assert!(
                !AI_TOOL_NAMES.iter().any(|name| name.eq_ignore_ascii_case(non_ai)),
                "{non_ai} must not be in the table"
            );
        }
        // 表に無い名前はシグナルにならない（N-02 と同じ経路）。
        assert_eq!(
            classify(&[png("Software", "GIMP 2.10", "Software")]),
            TargetType::None
        );
    }

    /// T-07: Software 本文が複製上限（256 バイト）を超えても AI 名照合が働く。
    #[test]
    fn t07_software_match_ignores_the_256_byte_copy_limit() {
        let mut body = String::from("NovelAI ");
        body.push_str(&"x".repeat(300));
        let records = [RecordView {
            source: Source::PngText,
            label: Cow::Borrowed("Software"),
            body: Cow::Owned(body),
            keyword: Some(Cow::Borrowed("Software")),
            detail: None,
        }];
        assert_eq!(classify(&records), TargetType::NovelAI);

        let mut other = String::from("AUTOMATIC1111 ");
        other.push_str(&"y".repeat(300));
        let records = [RecordView {
            source: Source::PngText,
            label: Cow::Borrowed("Software"),
            body: Cow::Owned(other),
            keyword: Some(Cow::Borrowed("Software")),
            detail: None,
        }];
        assert_eq!(classify(&records), TargetType::WebUI);
    }

    /// T-08／REQ-CLS-09: prompt の JSON 判定を別レコードと合成しない。
    #[test]
    fn t08_prompt_json_is_judged_per_record() {
        assert_eq!(
            classify(&[
                png("prompt", "a plain prompt", "prompt"),
                png("prompt", "{\"nodes\":[]}", "prompt"),
            ]),
            TargetType::ComfyUI
        );
        // JSON でない prompt と、別種の JSON 本文だけでは ComfyUI にならない。
        assert_eq!(
            classify(&[
                png("prompt", "a plain prompt", "prompt"),
                record(
                    Source::JpegExif,
                    "EXIF ImageDescription",
                    "{\"nodes\":[]}",
                    Some("ImageDescription")
                ),
            ]),
            TargetType::None
        );
    }

    /// T-36／REQ-CLS-08 (b): 先頭 64KB の外の `Steps: ` 等では判定しない。
    #[test]
    fn t36_text_scan_is_limited_to_the_first_64_kib() {
        let mut body = String::from("a cat\n");
        body.push_str(&"z".repeat(TEXT_SCAN_LIMIT));
        body.push_str("\nNegative prompt: blur\nSteps: 20");
        let records = [RecordView {
            source: Source::JpegExif,
            label: Cow::Borrowed("EXIF UserComment"),
            body: Cow::Owned(body),
            keyword: Some(Cow::Borrowed("UserComment")),
            detail: None,
        }];
        assert_eq!(classify(&records), TargetType::None);

        let mut workflow = String::from("a cat\n");
        workflow.push_str(&"z".repeat(TEXT_SCAN_LIMIT));
        workflow.push_str("{\"workflow\":{}}");
        let records = [RecordView {
            source: Source::JpegExif,
            label: Cow::Borrowed("EXIF UserComment"),
            body: Cow::Owned(workflow),
            keyword: Some(Cow::Borrowed("UserComment")),
            detail: None,
        }];
        assert_eq!(classify(&records), TargetType::None);
    }

    /// REQ-CLS-10 の読み替え: AI 名と非AI名が併存しても AI 名側のシグナルは生きる。
    #[test]
    fn ai_tool_signal_survives_alongside_non_ai_names() {
        assert_eq!(
            classify(&[png(
                "Software",
                "Adobe Photoshop 25.0, Midjourney v6",
                "Software"
            )]),
            TargetType::WebUI
        );
        assert_eq!(
            classify(&[png("Software", "photoshop, novelai", "Software")]),
            TargetType::NovelAI
        );
    }

}

#[cfg(test)]
mod jpeg_com_json_tests {
    use super::*;
    use std::borrow::Cow;

    /// 実サンプル形の NovelAI 設定 JSON（固有キーを含む）。
    const NOVELAI_COM: &str = r#"{"prompt": "1girl, solo", "uc": "lowres", "steps": 28, "sampler": "k_euler_ancestral", "seed": 1, "sm": true, "sm_dyn": true, "noise_schedule": "karras", "n_samples": 1, "cfg_rescale": 0}"#;

    fn jpeg_com_with_detail<'a>(body: &'a str, detail: Option<&'a str>) -> RecordView<'a> {
        RecordView {
            source: Source::JpegComment,
            label: Cow::Borrowed("JPEG Comment"),
            body: Cow::Borrowed(body),
            keyword: None,
            detail: detail.map(Cow::Borrowed),
        }
    }

    fn jpeg_com(body: &str) -> RecordView<'_> {
        jpeg_com_with_detail(body, None)
    }

    fn classify_records(records: &[RecordView<'_>]) -> TargetType {
        let mut sink = ClassifierSink::default();
        for record in records {
            sink.on_record(record);
        }
        sink.decide().unwrap_or(TargetType::None)
    }

    /// NovelAI 設定 JSON（固有キー付き）の JPEG COM は NovelAI と判定する。
    #[test]
    fn novelai_json_in_jpeg_comment_is_novelai() {
        assert_eq!(classify_records(&[jpeg_com(NOVELAI_COM)]), TargetType::NovelAI);
    }

    /// COM はパック形（Comment＋Description）でも固有キーが無ければ NovelAI にしない。
    /// PNG の Comment キーワード経路ではパック形は従来どおり成立する。
    #[test]
    fn pack_json_in_jpeg_comment_needs_distinctive_keys() {
        let pack = "{\"Comment\": \"{}\", \"Description\": \"1girl\"}";
        assert_eq!(classify_records(&[jpeg_com(pack)]), TargetType::None);
        // 固有キーが無いので、COM では汎用 2 キー扱いにもならない。
        let pack_with_distinct = "{\"Comment\": \"{}\", \"Description\": \"1girl\", \"sm_dyn\": true}";
        assert_eq!(
            classify_records(&[jpeg_com(pack_with_distinct)]),
            TargetType::None
        );
        // PNG Comment 経路（担体が素性の裏付け）ではパック形は従来どおり NovelAI。
        let png_comment = RecordView {
            source: Source::PngText,
            label: Cow::Borrowed("Comment"),
            body: Cow::Borrowed(pack),
            keyword: Some(Cow::Borrowed("Comment")),
            detail: None,
        };
        assert_eq!(classify_records(&[png_comment]), TargetType::NovelAI);
    }

    /// 汎用キーだけの JSON や Draw Things 形式の JSON は NovelAI にしない。
    #[test]
    fn generic_or_draw_things_json_in_jpeg_comment_is_not_novelai() {
        // 汎用 2 キーだけ。
        assert_eq!(
            classify_records(&[jpeg_com("{\"seed\":1,\"steps\":20}")]),
            TargetType::None
        );
        // 汎用 3 キー（固有キーなし）。
        assert_eq!(
            classify_records(&[jpeg_com("{\"steps\":28,\"sampler\":\"k_euler_ancestral\",\"seed\":1}")]),
            TargetType::None
        );
        // Draw Things 形式（c/uc/steps/sampler/seed）。固有キーなし。
        let draw_things = "{\"c\":\"a cat\",\"uc\":\"blur\",\"steps\":20,\"sampler\":\"euler\",\"seed\":1}";
        assert_eq!(classify_records(&[jpeg_com(draw_things)]), TargetType::None);
        // XMP の Draw Things 検証（WebUI 強）と同居しても NovelAI に反転しない。
        let xmp = RecordView {
            source: Source::PngXmp,
            label: Cow::Borrowed("XMP UserComment"),
            body: Cow::Borrowed(
                "{\"c\":\"a cat\",\"uc\":\"blur\",\"steps\":20,\"sampler\":\"euler\",\"seed\":1,\"size\":\"512x512\"}",
            ),
            keyword: Some(Cow::Borrowed("UserComment")),
            detail: None,
        };
        assert_eq!(classify_records(&[xmp, jpeg_com(draw_things)]), TargetType::WebUI);
    }

    /// 汎用 2 キー + 固有キー 1 つで成立し、固有キーが 1 つだけ（設定キー合計 1）では
    /// 成立しないなど、固有キー要求の境界を固定する。
    #[test]
    fn novelai_json_distinctive_key_boundaries() {
        // 設定キー合計 2（汎用 1 + 固有 1）→ 成立。
        assert_eq!(
            classify_records(&[jpeg_com("{\"seed\":1,\"sm\":true}")]),
            TargetType::NovelAI
        );
        // 設定キー合計 2（固有 2）→ 成立。
        assert_eq!(
            classify_records(&[jpeg_com("{\"sm\":true,\"sm_dyn\":true}")]),
            TargetType::NovelAI
        );
        // 固有キー 1 つだけ（設定キー合計 1）→ 不成立。
        assert_eq!(
            classify_records(&[jpeg_com("{\"sm_dyn\":true}")]),
            TargetType::None
        );
        // 固有キー + 設定キーでないキー 1 つ（合計 1）→ 不成立。
        assert_eq!(
            classify_records(&[jpeg_com("{\"prompt\":\"a cat\",\"sm\":true}")]),
            TargetType::None
        );
        // 汎用キー 4 つでも固有キーが無ければ不成立。
        assert_eq!(
            classify_records(&[jpeg_com(
                "{\"seed\":1,\"steps\":20,\"sampler\":\"euler\",\"scale\":7,\"uc\":\"blur\"}"
            )]),
            TargetType::None
        );
        // 固有キーの各キーが 1 つでも効く（汎用 1 キーとの組み合わせ）。
        for key in ["noise_schedule", "sm", "sm_dyn", "n_samples", "cfg_rescale"] {
            let body = format!("{{\"seed\":1,\"{key}\":1}}");
            assert_eq!(
                classify_records(&[jpeg_com(&body)]),
                TargetType::NovelAI,
                "{key}"
            );
        }
    }

    /// COM 内の ComfyUI 構造 JSON（workflow JSON と API 形式 prompt JSON）は ComfyUI と判定する。
    /// 接頭辞（workflow: / prompt:）付きも EXIF 担体と同じ受理形。印の有無によらず JSON が優先する。
    #[test]
    fn comfy_json_in_jpeg_comment_is_comfyui() {
        let bodies = [
            // UI 形式の workflow JSON。
            r#"{"nodes": [], "links": []}"#,
            // API 形式の prompt JSON（全値が class_type を持つ）。
            r#"{"1": {"class_type": "KSampler", "inputs": {}}, "2": {"class_type": "VAEDecode"}}"#,
            // 接頭辞付き。
            r#"workflow:{"nodes": [], "links": []}"#,
            r#"prompt: {"1": {"class_type": "KSampler"}}"#,
        ];
        for body in bodies {
            assert_eq!(
                classify_records(&[jpeg_com(body)]),
                TargetType::ComfyUI,
                "{body}"
            );
            assert_eq!(
                classify_records(&[jpeg_com_with_detail(body, Some(JPEG_COM_A1111_ONE_MARKER))]),
                TargetType::ComfyUI,
                "{body}"
            );
            assert_eq!(
                classify_records(&[jpeg_com_with_detail(body, Some(JPEG_COM_A1111_BOTH_MARKERS))]),
                TargetType::ComfyUI,
                "{body}"
            );
        }
    }

    /// BOM 固定: ComfyUI の JSON は先頭の UTF-8 BOM が付いていても成立する
    /// （NovelAI / SwarmUI は parse_json が BOM を除去するため、BOM の位置で成否が
    /// 変わらないようにする）。両マーカー印が付く本文でも JSON が優先する。
    #[test]
    fn comfy_json_with_bom_in_jpeg_comment_is_comfyui() {
        let bodies = [
            // 先頭に BOM。
            "\u{feff}{\"nodes\": [], \"links\": []}",
            "\u{feff}workflow:{\"nodes\": [], \"links\": []}",
            "\u{feff}prompt:{\"1\": {\"class_type\": \"KSampler\"}}",
            // 接頭辞の後に BOM。
            "workflow:\u{feff}{\"nodes\": [], \"links\": []}",
            "prompt:\u{feff}{\"1\": {\"class_type\": \"KSampler\"}}",
            // 空白の後に BOM。
            "  \u{feff}{\"nodes\": [], \"links\": []}",
        ];
        for body in bodies {
            assert_eq!(
                classify_records(&[jpeg_com(body)]),
                TargetType::ComfyUI,
                "{body:?}"
            );
            assert_eq!(
                classify_records(&[jpeg_com_with_detail(body, Some(JPEG_COM_A1111_ONE_MARKER))]),
                TargetType::ComfyUI,
                "{body:?}"
            );
        }
        // 両マーカー印が付く BOM 付き ComfyUI JSON（prompt 内に Steps: と Negative prompt: を含む）。
        // JSON が不成立だと webui_medium で WebUI に誤判定されるケース。
        let hybrid = "\u{feff}{\"nodes\": [], \"links\": [1], \"prompt\": \"Steps: 20, Negative prompt: blur, a cat\"}";
        assert_eq!(
            classify_records(&[jpeg_com_with_detail(
                hybrid,
                Some(JPEG_COM_A1111_BOTH_MARKERS)
            )]),
            TargetType::ComfyUI
        );
        // 接頭辞 + BOM 付きの本文に両マーカー印でも ComfyUI。
        let prefixed = "\u{feff}workflow:{\"nodes\": [], \"links\": [], \"prompt\": \"Steps: 20, Negative prompt: blur\"}";
        assert_eq!(
            classify_records(&[jpeg_com_with_detail(
                prefixed,
                Some(JPEG_COM_A1111_BOTH_MARKERS)
            )]),
            TargetType::ComfyUI
        );
    }

    /// BOM 固定は COM だけでなく、同じ `is_comfy_prefixed_json` を使う EXIF 担体
    /// （Make / Model / ImageDescription）にも効く。
    #[test]
    fn comfy_json_with_bom_in_exif_carriers_is_comfyui() {
        let bodies = [
            "\u{feff}{\"nodes\": [], \"links\": []}",
            "\u{feff}workflow:{\"nodes\": [], \"links\": []}",
            "workflow:\u{feff}{\"nodes\": [], \"links\": []}",
        ];
        for keyword in ["Make", "Model", "ImageDescription"] {
            for body in bodies {
                let record = RecordView {
                    source: Source::JpegExif,
                    label: Cow::Borrowed("test"),
                    body: Cow::Borrowed(body),
                    keyword: Some(Cow::Borrowed(keyword)),
                    detail: None,
                };
                assert_eq!(
                    classify_records(&[record]),
                    TargetType::ComfyUI,
                    "{keyword} {body:?}"
                );
            }
        }
    }

    /// COM 内の SwarmUI 設定 JSON（`sui_image_params` / `sui_extra_data` をキーに持つ）は
    /// SwarmUI と判定する。JSON 本文に A1111 のマーカー文字列が入っても JSON が優先する。
    #[test]
    fn swarmui_json_in_jpeg_comment_is_swarmui() {
        let bodies = [
            r#"{"sui_image_params": {"prompt": "a cat"}, "sui_extra_data": {}}"#,
            r#"{"sui_image_params": {"prompt": "a cat"}}"#,
            r#"{"sui_extra_data": {"model": "sd_xl"}}"#,
            r#"{"sui_image_params": {"prompt": "Steps: 20, Negative prompt: blur, a cat"}, "sui_extra_data": {}}"#,
        ];
        for body in bodies {
            assert_eq!(
                classify_records(&[jpeg_com(body)]),
                TargetType::SwarmUI,
                "{body}"
            );
            assert_eq!(
                classify_records(&[jpeg_com_with_detail(body, Some(JPEG_COM_A1111_ONE_MARKER))]),
                TargetType::SwarmUI,
                "{body}"
            );
            assert_eq!(
                classify_records(&[jpeg_com_with_detail(body, Some(JPEG_COM_A1111_BOTH_MARKERS))]),
                TargetType::SwarmUI,
                "{body}"
            );
        }
    }

    /// 汎用 JSON・他形式 JSON・構造検証を通らない JSON は COM で新しい強シグナルを立てない。
    /// 汎用 JSON や Draw Things 形式は従来どおり（印なし／片マーカーは未仕分け、両マーカーのみ
    /// 既存の webui_medium）。
    #[test]
    fn non_matching_json_in_jpeg_comment_raises_no_new_signal() {
        let bodies = [
            // 汎用 2 キー・汎用 4 キー。
            r#"{"seed": 1, "steps": 20}"#,
            r#"{"steps":28,"sampler":"k_euler_ancestral","seed":1,"scale":7}"#,
            r#"{"foo": "bar"}"#,
            r#"{}"#,
            r#""a cat""#,
            r#"[1, 2, 3]"#,
            // Draw Things 形式（XMP 担体の素性を前提にした検証なので COM では判定しない）。
            r#"{"c":"a cat","uc":"blur","steps":20,"sampler":"euler","seed":1,"size":"512x512"}"#,
            // prompt キーがあるだけの JSON は ComfyUI の構造検証を通らない。
            r#"{"prompt": "a cat"}"#,
            // workflow は nodes と links の両方が配列である必要がある。
            r#"{"nodes": []}"#,
            r#"{"nodes": "x", "links": "y"}"#,
            // API 形式は全値が class_type を持つ必要がある。
            r#"{"1": {"class_type": "KSampler"}, "2": {"inputs": {}}}"#,
            // SwarmUI のキーでも値がオブジェクトでない場合は判定しない。
            r#"{"sui_image_params": "a cat"}"#,
            r#"{"sui_image_params": null}"#,
            r#"{"sui_extra_data": []}"#,
        ];
        for body in bodies {
            assert_eq!(
                classify_records(&[jpeg_com(body)]),
                TargetType::None,
                "{body}"
            );
            assert_eq!(
                classify_records(&[jpeg_com_with_detail(body, Some(JPEG_COM_A1111_ONE_MARKER))]),
                TargetType::None,
                "{body}"
            );
        }
        // 両マーカーの印がある場合は既存の印判定（webui_medium）のまま。
        for body in [
            r#"{"seed": 1, "steps": 20}"#,
            r#"{"c":"a cat","uc":"blur","steps":20,"sampler":"euler","seed":1,"size":"512x512"}"#,
        ] {
            assert_eq!(
                classify_records(&[jpeg_com_with_detail(body, Some(JPEG_COM_A1111_BOTH_MARKERS))]),
                TargetType::WebUI,
                "{body}"
            );
        }
    }

    /// 片マーカー印の弱票（weak_webui_jpeg_com）は、別レコードの WebUI 弱票と複合して
    /// 初めて WebUI に確定する（単独では未仕分け）。
    #[test]
    fn one_marker_comment_weak_vote_combines_with_another_webui_vote() {
        let one_marker = jpeg_com_with_detail("Steps: 20 photo comment", Some(JPEG_COM_A1111_ONE_MARKER));
        assert_eq!(classify_records(&[one_marker.clone()]), TargetType::None);
        // 別レコードの WebUI 弱票（Steps のみ）と複合して 2 票になる。
        let steps_weak = RecordView {
            source: Source::PngXmp,
            label: Cow::Borrowed("XMP UserComment"),
            body: Cow::Borrowed("a cat\nSteps: 20"),
            keyword: Some(Cow::Borrowed("UserComment")),
            detail: None,
        };
        assert_eq!(
            classify_records(&[one_marker, steps_weak]),
            TargetType::WebUI
        );
    }

    /// prompt 内のマーカー文字列で A1111 の印が付いても、NovelAI JSON なら NovelAI と判定する。
    #[test]
    fn novelai_json_with_marker_text_in_prompt_is_still_novelai() {
        let body = r#"{"prompt": "Steps: 20, Negative prompt: blur, a cat", "uc": "lowres", "steps": 28, "sampler": "k_euler_ancestral", "sm_dyn": true}"#;
        // 片マーカーの印。
        assert_eq!(
            classify_records(&[jpeg_com_with_detail(body, Some(JPEG_COM_A1111_ONE_MARKER))]),
            TargetType::NovelAI
        );
        // 両マーカーの印でも NovelAI。
        assert_eq!(
            classify_records(&[jpeg_com_with_detail(body, Some(JPEG_COM_A1111_BOTH_MARKERS))]),
            TargetType::NovelAI
        );
    }

    /// NovelAI でない JSON や通常テキストの COM はシグナルを立てない。
    #[test]
    fn non_novelai_json_and_plain_text_in_jpeg_comment_are_unknown() {
        assert_eq!(
            classify_records(&[jpeg_com("{\"foo\": \"bar\"}")]),
            TargetType::None
        );
        assert_eq!(
            classify_records(&[jpeg_com("{\"steps\": 20}")]),
            TargetType::None
        );
        assert_eq!(
            classify_records(&[jpeg_com("made with some image editor")]),
            TargetType::None
        );
    }

    /// 未知の印が付いた COM は無効シグナル（NovelAI JSON でも評価しない）。
    #[test]
    fn unknown_jpeg_comment_detail_raises_no_signal() {
        assert_eq!(
            classify_records(&[jpeg_com_with_detail(NOVELAI_COM, Some("future-marker"))]),
            TargetType::None
        );
    }

    /// WebUI 側のシグナルと併存しても NovelAI が勝つ（PNG Comment 経路と同じ一貫性）。
    #[test]
    fn novelai_json_comment_wins_over_webui_signals() {
        let webui_strong = RecordView {
            source: Source::PngXmp,
            label: Cow::Borrowed("XMP AIPromptInformation"),
            body: Cow::Borrowed("a cat"),
            keyword: Some(Cow::Borrowed("AIPromptInformation")),
            detail: None,
        };
        assert_eq!(classify_records(&[webui_strong.clone()]), TargetType::WebUI);
        assert_eq!(
            classify_records(&[webui_strong, jpeg_com(NOVELAI_COM)]),
            TargetType::NovelAI
        );
        // webui_medium は別レコードの A1111 本文（両マーカー印）で作る。
        let webui_medium = jpeg_com_with_detail(
            "a cat\nNegative prompt: blur\nSteps: 20",
            Some(JPEG_COM_A1111_BOTH_MARKERS),
        );
        assert_eq!(classify_records(&[webui_medium.clone()]), TargetType::WebUI);
        assert_eq!(
            classify_records(&[
                webui_medium,
                jpeg_com_with_detail(NOVELAI_COM, Some(JPEG_COM_A1111_BOTH_MARKERS)),
            ]),
            TargetType::NovelAI
        );
    }

    /// A1111 形式の COM は従来どおりの判定（マーカーの印で決まる）。
    #[test]
    fn a1111_marked_jpeg_comment_keeps_the_existing_behavior() {
        // 両マーカー → WebUI。
        assert_eq!(
            classify_records(&[jpeg_com_with_detail(
                "a cat\nNegative prompt: blur\nSteps: 20",
                Some(JPEG_COM_A1111_BOTH_MARKERS)
            )]),
            TargetType::WebUI
        );
        // 片マーカー → 弱票のみで未仕分け。
        assert_eq!(
            classify_records(&[jpeg_com_with_detail(
                "Steps: 20 photo comment",
                Some(JPEG_COM_A1111_ONE_MARKER)
            )]),
            TargetType::None
        );
        // 印が無い COM は本文が A1111 形式でも A1111 経路では評価しない。
        assert_eq!(
            classify_records(&[jpeg_com("a cat\nNegative prompt: blur\nSteps: 20")]),
            TargetType::None
        );
    }
}

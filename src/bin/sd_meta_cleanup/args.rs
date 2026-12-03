//! sd_meta_cleanup の引数処理とフォルダ名→分類の対応表（FR-MAP-01〜04・06）。
//!
//! 対応表は「既定名・旧名」に「カスタム名」を **追加** する（FR-MAP-02）。
//! sorter 本体はカスタム名で既定名を置き換えるが、本ツールは置き換えない
//! （既定名時代とカスタム名時代のフォルダが手元に混在し得るため）。

use clap::{ArgAction, Parser};

use sd_meta_tools::classifier::TargetType;

pub const DEFAULT_COMFY_DIR_NAME: &str = "comfyui_img";
pub const DEFAULT_WEBUI_DIR_NAME: &str = "webui_img";
/// A-04: 旧名として実在が確認されているのは `webui_image` のみ。
pub const LEGACY_WEBUI_DIR_NAME: &str = "webui_image";
pub const DEFAULT_NOVELAI_DIR_NAME: &str = "NovelAI_img";
pub const DEFAULT_SWARM_DIR_NAME: &str = "SwarmUI_img";
pub const DEFAULT_INVOKE_DIR_NAME: &str = "InvokeAI_img";

/// §4 の分類。`TargetType::None` は分類ではないためここには無い。
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Category {
    ComfyUI,
    WebUI,
    NovelAI,
    SwarmUI,
    InvokeAI,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::ComfyUI => "ComfyUI",
            Category::WebUI => "WebUI",
            Category::NovelAI => "NovelAI",
            Category::SwarmUI => "SwarmUI",
            Category::InvokeAI => "InvokeAI",
        }
    }

    /// `decide()` の戻り値から分類への変換（`None` は分類ではない）。
    pub fn from_target(target: TargetType) -> Option<Category> {
        match target {
            TargetType::ComfyUI => Some(Category::ComfyUI),
            TargetType::WebUI => Some(Category::WebUI),
            TargetType::NovelAI => Some(Category::NovelAI),
            TargetType::SwarmUI => Some(Category::SwarmUI),
            TargetType::InvokeAI => Some(Category::InvokeAI),
            TargetType::None => None,
        }
    }
}

#[derive(Parser, Debug)]
#[command(
    name = "sd_meta_cleanup",
    version,
    about = "誤検知フォルダ整理ツール: sorter と同じ分類で誤検知だけを親フォルダへ戻します",
    long_about = "仕分け済みフォルダ（_img / _image 等）を引数か D&D で受け取り、sorter と同じ分類で\n\
                  各ファイルを再判定し、誤検知（分類なし）と誤配置（フォルダと分類の不一致）だけを\n\
                  親フォルダへ戻します。空になった仕分けフォルダは削除します。\n\
                  \n\
                  フォルダ名オプション（-c/-w/-n/-s/-i）は、既定名・旧名への対応を置き換えず\n\
                  追加の対応名として扱います（既定名とカスタム名のフォルダが混在していても\n\
                  両方が同じ分類に対応します）。"
)]
pub struct Args {
    /// 仕分け済みフォルダ（複数可。D&D で渡される）
    #[arg(required = true, value_name = "FOLDER")]
    pub inputs: Vec<String>,

    /// ComfyUI 用フォルダ名（既定名に追加の対応名として扱う）
    #[arg(short = 'c', long = "comfy-dir-name", value_name = "NAME", action = ArgAction::Append)]
    pub comfy_dir_name: Vec<String>,

    /// WebUI 用フォルダ名（既定名・旧名に追加の対応名として扱う）
    #[arg(short = 'w', long = "webui-dir-name", value_name = "NAME", action = ArgAction::Append)]
    pub webui_dir_name: Vec<String>,

    /// NovelAI 用フォルダ名（既定名に追加の対応名として扱う）
    #[arg(
        short = 'n',
        long = "novelai-dir",
        alias = "novelai-dir-name",
        value_name = "NAME",
        action = ArgAction::Append
    )]
    pub novelai_dir_name: Vec<String>,

    /// SwarmUI 用フォルダ名（既定名に追加の対応名として扱う）
    #[arg(short = 's', long = "swarm-dir-name", value_name = "NAME", action = ArgAction::Append)]
    pub swarm_dir_name: Vec<String>,

    /// InvokeAI 用フォルダ名（既定名に追加の対応名として扱う）
    #[arg(short = 'i', long = "invoke-dir-name", value_name = "NAME", action = ArgAction::Append)]
    pub invoke_dir_name: Vec<String>,

    /// 判定と報告のみ。移動・削除をしない
    #[arg(long = "dry-run")]
    pub dry_run: bool,

    /// 空になってもフォルダを削除しない
    #[arg(long = "keep-empty-folders")]
    pub keep_empty_folders: bool,
}

/// 対応名 1 件。`origin` は由来（既定名／旧名／カスタム名）で、衝突表示に使う。
#[derive(Clone, Debug)]
pub struct NameEntry {
    pub name: String,
    pub lower: String,
    pub category: Category,
    pub origin: &'static str,
}

/// フォルダ名 → 分類の対応表（FR-MAP-01〜03）。
#[derive(Clone, Debug)]
pub struct Mapping {
    entries: Vec<NameEntry>,
}

impl Mapping {
    /// §4 の表（既定名と旧名）。実在確認済みの名前だけを入れる。
    pub fn defaults() -> Self {
        let mut mapping = Mapping {
            entries: Vec::new(),
        };
        mapping.push(DEFAULT_COMFY_DIR_NAME, Category::ComfyUI, "既定名");
        mapping.push(DEFAULT_WEBUI_DIR_NAME, Category::WebUI, "既定名");
        mapping.push(LEGACY_WEBUI_DIR_NAME, Category::WebUI, "旧名");
        mapping.push(DEFAULT_NOVELAI_DIR_NAME, Category::NovelAI, "既定名");
        mapping.push(DEFAULT_SWARM_DIR_NAME, Category::SwarmUI, "既定名");
        mapping.push(DEFAULT_INVOKE_DIR_NAME, Category::InvokeAI, "既定名");
        mapping
    }

    /// 既定の対応（§4）＋カスタム名を組み立て、衝突を検証する。
    pub fn build(args: &Args) -> Result<Self, String> {
        let mut mapping = Mapping::defaults();
        for (option, category, values) in [
            ("-c/--comfy-dir-name", Category::ComfyUI, &args.comfy_dir_name),
            ("-w/--webui-dir-name", Category::WebUI, &args.webui_dir_name),
            (
                "-n/--novelai-dir",
                Category::NovelAI,
                &args.novelai_dir_name,
            ),
            ("-s/--swarm-dir-name", Category::SwarmUI, &args.swarm_dir_name),
            (
                "-i/--invoke-dir-name",
                Category::InvokeAI,
                &args.invoke_dir_name,
            ),
        ] {
            // FR-MAP-06: 単一指定オプションの重複は後勝ちにせず起動時エラー。
            if values.len() > 1 {
                return Err(format!(
                    "オプション {} が {} 回指定されました。同じオプションは 1 回だけ指定してください（後勝ちで対応名が変わるのを防ぐため）",
                    option,
                    values.len()
                ));
            }
            if let Some(value) = values.first() {
                validate_folder_name(value).map_err(|reason| {
                    format!("オプション {} の値 `{}` はフォルダ名として使えません: {}", option, value, reason)
                })?;
                mapping.push(value, category, "カスタム名");
            }
        }

        mapping.validate_no_conflict()?;
        Ok(mapping)
    }

    fn push(&mut self, name: &str, category: Category, origin: &'static str) {
        self.entries.push(NameEntry {
            name: name.to_string(),
            lower: name.to_lowercase(),
            category,
            origin,
        });
    }

    /// FR-MAP-03: 1 つの名前が 2 つ以上の分類に対応する場合は起動時エラー。
    /// 同じ名前が同じ分類に重複して対応する場合は衝突としない。
    fn validate_no_conflict(&self) -> Result<(), String> {
        let mut conflicts: Vec<String> = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            let categories: Vec<Category> = self
                .entries
                .iter()
                .skip(index + 1)
                .filter(|other| other.lower == entry.lower)
                .map(|other| other.category)
                .filter(|category| *category != entry.category)
                .collect();
            if categories.is_empty() {
                continue;
            }
            let mut involved = vec![entry.category];
            for category in categories {
                if !involved.contains(&category) {
                    involved.push(category);
                }
            }
            involved.sort();
            let labels: Vec<&str> = involved.iter().map(|category| category.label()).collect();
            let line = format!(
                "`{}` が {} に対応しています（{} 由来）",
                entry.name,
                labels.join(" と "),
                entry.origin
            );
            if !conflicts.contains(&line) {
                conflicts.push(line);
            }
        }
        if conflicts.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "対応名が衝突しています（大小文字を区別しない照合）。処理を開始しません:\n  - {}",
                conflicts.join("\n  - ")
            ))
        }
    }

    /// FR-MAP-01: 大小文字を区別しない完全一致で分類を引く。
    pub fn category_for(&self, folder_name: &str) -> Option<Category> {
        let lower = folder_name.to_lowercase();
        self.entries
            .iter()
            .find(|entry| entry.lower == lower)
            .map(|entry| entry.category)
    }

    /// 指定名が対応表にあるか（対応付けの有無の表示に使う）。
    pub fn origin_for(&self, folder_name: &str) -> Option<&'static str> {
        let lower = folder_name.to_lowercase();
        self.entries
            .iter()
            .find(|entry| entry.lower == lower)
            .map(|entry| entry.origin)
    }
}

/// Windows の予約名（上付き数字形は対象外とする。ASCII の 1〜9 のみ）。
const RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// FR-MAP-04: フォルダ名として指定された値の検証。
pub fn validate_folder_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("空文字は指定できません".to_string());
    }
    if name == "." || name == ".." {
        return Err("`.` と `..` はフォルダ名として使えません".to_string());
    }
    if name.contains('\\') || name.contains('/') {
        return Err("パス区切り（`\\` / `/`）を含められません".to_string());
    }
    for character in name.chars() {
        if matches!(character, ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            return Err(format!(
                "Windows で使用できない文字 `{}` を含んでいます",
                character
            ));
        }
        if (character as u32) < 0x20 {
            return Err(format!(
                "制御文字（U+{:04X}）を含んでいます",
                character as u32
            ));
        }
    }
    if name.ends_with(' ') || name.ends_with('.') {
        return Err(
            "末尾が空白またはピリオドです（Windows が取り除くため実フォルダ名と一致しません）"
                .to_string(),
        );
    }
    // 最初の `.` より前の基名が予約名と一致する場合も予約名として扱う。
    let base = name.split('.').next().unwrap_or(name);
    if let Some(reserved) = RESERVED_NAMES
        .iter()
        .find(|reserved| reserved.eq_ignore_ascii_case(base))
    {
        return Err(format!("Windows の予約名 `{}` です", reserved));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_args() -> Args {
        Args {
            inputs: vec![r"C:\work\webui_img".to_string()],
            comfy_dir_name: Vec::new(),
            webui_dir_name: Vec::new(),
            novelai_dir_name: Vec::new(),
            swarm_dir_name: Vec::new(),
            invoke_dir_name: Vec::new(),
            dry_run: true,
            keep_empty_folders: false,
        }
    }

    /// FR-MAP-01: 既定名・旧名・大小文字を区別しない完全一致。
    #[test]
    fn default_names_map_case_insensitively() {
        let mapping = Mapping::build(&base_args()).unwrap();
        assert_eq!(
            mapping.category_for("comfyui_img"),
            Some(Category::ComfyUI)
        );
        assert_eq!(mapping.category_for("WEBUI_IMG"), Some(Category::WebUI));
        assert_eq!(
            mapping.category_for("webui_image"),
            Some(Category::WebUI)
        );
        assert_eq!(
            mapping.category_for("novelai_img"),
            Some(Category::NovelAI)
        );
        assert_eq!(mapping.category_for("swarmui_img"), Some(Category::SwarmUI));
        assert_eq!(
            mapping.category_for("invokeai_img"),
            Some(Category::InvokeAI)
        );
        // 部分一致・前方一致では対応付けない。
        assert_eq!(mapping.category_for("webui_img_old"), None);
        assert_eq!(mapping.category_for("my_webui_img"), None);
        // §4 の表に無い `_image` 系（実在未確認）は対応付けない。
        assert_eq!(mapping.category_for("comfyui_image"), None);
    }

    /// FR-MAP-02: カスタム名は追加であり、既定名・旧名を無効化しない。
    #[test]
    fn custom_names_are_added_not_replaced() {
        let mut args = base_args();
        args.webui_dir_name = vec!["MyWebUI".to_string()];
        let mapping = Mapping::build(&args).unwrap();
        assert_eq!(mapping.category_for("MyWebUI"), Some(Category::WebUI));
        assert_eq!(mapping.category_for("mywebui"), Some(Category::WebUI));
        assert_eq!(mapping.category_for("webui_img"), Some(Category::WebUI));
        assert_eq!(mapping.category_for("webui_image"), Some(Category::WebUI));
    }

    /// FR-MAP-03: 名前が 2 つの分類に対応したら起動時エラー。
    #[test]
    fn name_conflicts_are_rejected() {
        let mut args = base_args();
        args.comfy_dir_name = vec!["webui_img".to_string()];
        let error = Mapping::build(&args).unwrap_err();
        assert!(error.contains("webui_img"), "{error}");
        assert!(error.contains("ComfyUI"), "{error}");
        assert!(error.contains("WebUI"), "{error}");
    }

    /// FR-MAP-03: 同じ名前が同じ分類に重複するのは衝突ではない。
    #[test]
    fn duplicate_name_for_the_same_category_is_not_a_conflict() {
        let mut args = base_args();
        args.webui_dir_name = vec!["webui_img".to_string()];
        let mapping = Mapping::build(&args).unwrap();
        assert_eq!(mapping.category_for("webui_img"), Some(Category::WebUI));
    }

    /// FR-MAP-06: 単一指定オプションの重複は起動時エラー。
    #[test]
    fn repeated_single_value_options_are_rejected() {
        let mut args = base_args();
        args.novelai_dir_name = vec!["a".to_string(), "b".to_string()];
        let error = Mapping::build(&args).unwrap_err();
        assert!(error.contains("--novelai-dir"), "{error}");
    }

    /// FR-MAP-04: フォルダ名として成立しない値。
    #[test]
    fn invalid_folder_names_are_rejected() {
        for name in [
            "",
            ".",
            "..",
            "a\\b",
            "a/b",
            "a:b",
            "a*b",
            "a?b",
            "a\"b",
            "a<b",
            "a>b",
            "a|b",
            "a\u{1}b",
            "trailing ",
            "trailing.",
            "CON",
            "con",
            "Con.txt",
            "PRN",
            "AUX",
            "NUL",
            "COM1",
            "lpt9.log",
        ] {
            assert!(
                validate_folder_name(name).is_err(),
                "`{name}` must be rejected"
            );
        }
        for name in ["comfyui_img", "My WebUI", "画像_2024", "CONSOLE", "COM10", "_CON"] {
            assert!(
                validate_folder_name(name).is_ok(),
                "`{name}` must be accepted: {:?}",
                validate_folder_name(name)
            );
        }
        // 上付き数字形の予約名（COM¹）は対象外。
        assert!(validate_folder_name("COM\u{00b9}").is_ok());
    }
}

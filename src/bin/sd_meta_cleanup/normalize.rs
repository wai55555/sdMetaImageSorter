//! 入力の正規化と対象資格の判定（FR-TGT-01/03/04/06、§7.2）。
//!
//! 正規化は **リンクを解決しない字句的な処理** とする。`canonicalize` は使わない
//! （ジャンクションを実体へ解決してしまい、リンク検出と重複除去の意味論が変わる）。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::args::{Category, Mapping};
use crate::fsx::metadata_is_reparse;

/// プラットフォームの区切り。仕様は Windows（`\`）を前提とする。
const SEP: char = std::path::MAIN_SEPARATOR;

/// 対象フォルダ 1 件。
#[derive(Clone, Debug)]
pub struct Target {
    /// 正規化後のパス。以降の全処理はこのパスで行う。
    pub path: PathBuf,
    /// 正規化後パスのコンポーネント数（相 2・相 3 の深さ降順に使う）。
    pub depth: usize,
    /// フォルダ名（末尾コンポーネント）。
    pub name: String,
    /// §4/§5.2 で対応付いた分類。`None` は「末尾 `_img` / `_image` のみ該当」。
    pub category: Option<Category>,
    /// 対応名の由来（既定名／旧名／カスタム名）。`category` が `None` のときは `None`。
    pub origin: Option<&'static str>,
}

/// 正規化の結果。
#[derive(Default, Debug)]
pub struct NormalizedInputs {
    pub targets: Vec<Target>,
    pub warnings: Vec<String>,
    pub duplicates: usize,
}

/// 大小文字を区別しない比較に使うキー（§7.2: Unicode 小文字化に統一）。
pub fn path_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// 各入力を正規化し、対象フォルダと警告に振り分ける。
pub fn normalize_inputs(inputs: &[String], mapping: &Mapping) -> NormalizedInputs {
    let mut result = NormalizedInputs::default();
    let mut seen: BTreeMap<String, ()> = BTreeMap::new();

    for input in inputs {
        // 解決・正規化より先に、渡されたパス自体に対してリンク判定を行う（FR-TGT-06）。
        match fs::symlink_metadata(Path::new(input)) {
            Err(error) => {
                result.warnings.push(format!(
                    "入力が存在しないかアクセスできません: {} ({})",
                    input, error
                ));
                continue;
            }
            Ok(metadata) => {
                if metadata_is_reparse(&metadata) {
                    result.warnings.push(format!(
                        "リンク／ジャンクションのため処理しません: {}",
                        input
                    ));
                    continue;
                }
                if !metadata.is_dir() {
                    result
                        .warnings
                        .push(format!("ファイルが指定されました（フォルダではありません）: {}", input));
                    continue;
                }
            }
        }

        let path = match normalize_lexical(input) {
            Ok(path) => path,
            Err(reason) => {
                result.warnings.push(format!("{}: {}", input, reason));
                continue;
            }
        };

        // 字句的な畳み込みで指す先が変わる入力への対策として、正規化後にも再判定する。
        match fs::symlink_metadata(&path) {
            Err(error) => {
                result.warnings.push(format!(
                    "正規化後のパスが存在しないかアクセスできません: {} ({})",
                    path.display(),
                    error
                ));
                continue;
            }
            Ok(metadata) => {
                if metadata_is_reparse(&metadata) {
                    result.warnings.push(format!(
                        "リンク／ジャンクションのため処理しません: {}",
                        path.display()
                    ));
                    continue;
                }
                if !metadata.is_dir() {
                    result.warnings.push(format!(
                        "ファイルが指定されました（フォルダではありません）: {}",
                        path.display()
                    ));
                    continue;
                }
            }
        }

        let key = path_key(&path);
        if seen.contains_key(&key) {
            // 重複入力は無言で除去し、件数だけ報告する（§9）。
            result.duplicates += 1;
            continue;
        }
        seen.insert(key, ());

        // NFR-ROB-03: ドライブルート等はフォルダ名を持たないため対象資格を満たさない。
        let Some(name) = path.file_name().map(|name| name.to_string_lossy().into_owned()) else {
            result.warnings.push(format!(
                "フォルダ名を持たないため対象外です: {}",
                path.display()
            ));
            continue;
        };

        let (category, origin) = match mapping.category_for(&name) {
            Some(category) => (Some(category), mapping.origin_for(&name)),
            None => (None, None),
        };
        // FR-TGT-01: 対応付けできない場合は末尾 `_img` / `_image` のみ対象になる。
        let suffix_match = {
            let lower = name.to_lowercase();
            lower.ends_with("_img") || lower.ends_with("_image")
        };
        if category.is_none() && !suffix_match {
            result.warnings.push(format!(
                "対象フォルダの資格がないため処理しません（`_img` / `_image` で終わらず、対応名でもありません）: {}",
                path.display()
            ));
            continue;
        }

        let depth = path.components().count();
        result.targets.push(Target {
            path,
            depth,
            name,
            category,
            origin,
        });
    }

    result
}

/// 字句的正規化（§7.2）。リンクを解決しない。
pub fn normalize_lexical(raw: &str) -> Result<PathBuf, String> {
    if raw.trim().is_empty() {
        return Err("空のパスは指定できません".to_string());
    }
    let unified = unify_separators(raw);
    let unextended = strip_extended_prefix(&unified);
    reject_relative_forms(&unextended)?;
    let given = Path::new(&unextended);
    let absolute = if given.is_absolute() {
        given.to_path_buf()
    } else {
        let current = std::env::current_dir()
            .map_err(|error| format!("カレントディレクトリを取得できません: {}", error))?;
        current.join(given)
    };
    Ok(fold_components(&absolute))
}

/// 区切りを `SEP` に統一する（`/` と `\` の混在・重複を許容する）。
fn unify_separators(raw: &str) -> String {
    raw.chars()
        .map(|character| {
            if character == '/' || character == '\\' {
                SEP
            } else {
                character
            }
        })
        .collect()
}

/// `\\?\C:\...` は `C:\...` へ、`\\?\UNC\server\share\...` は `\\server\share\...` へ。
/// 通常の UNC `\\server\share\...` は先頭の `\\` を圧縮せず保持する。
fn strip_extended_prefix(text: &str) -> String {
    let double = format!("{SEP}{SEP}");
    let extended = format!("{SEP}{SEP}?{SEP}");
    let is_prefix = text
        .get(..extended.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(&extended));
    if !is_prefix {
        return text.to_string();
    }
    let rest = &text[extended.len()..];
    let unc = format!("UNC{SEP}");
    let is_unc = rest
        .get(..unc.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(&unc));
    if is_unc {
        format!("{}{}", double, &rest[unc.len()..])
    } else {
        rest.to_string()
    }
}

/// ドライブ相対（`C:foo`）とルート相対（`\foo`）は解決せず警告として拒否する。
fn reject_relative_forms(text: &str) -> Result<(), String> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return Err("空のパスは指定できません".to_string());
    }
    if SEP == '\\' {
        if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
            let followed_by_separator = bytes.len() > 2 && bytes[2] == b'\\';
            if !followed_by_separator {
                return Err(
                    "ドライブ相対パス（例: `C:foo`）は解決できないため指定できません".to_string(),
                );
            }
        }
        if bytes[0] == b'\\' && !(bytes.len() >= 2 && bytes[1] == b'\\') {
            return Err("ルート相対パス（例: `\\foo`）は指定できません".to_string());
        }
    }
    Ok(())
}

/// `.` / `..` 成分を字句的に畳む。`..` はルートより上へは行かない。
fn fold_components(path: &Path) -> PathBuf {
    let mut folded = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => folded.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                // ルート上では `pop` が false を返すため、`..` は捨てられる。
                folded.pop();
            }
            Component::Normal(part) => folded.push(part),
        }
    }
    folded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_cur_dir_and_parent_dir_lexically() {
        let cwd = std::env::current_dir().unwrap();
        let base = cwd.to_string_lossy().into_owned();
        // cwd のルート（ドライブ／UNC の共有名まで）。`..` はここより上へは行かない。
        let mut root = PathBuf::new();
        for component in cwd.components() {
            match component {
                Component::Prefix(_) | Component::RootDir => root.push(component.as_os_str()),
                _ => break,
            }
        }
        let root = root.to_string_lossy().into_owned();
        for (raw, expected) in [
            (format!("{base}{SEP}a{SEP}.{SEP}b"), format!("{base}{SEP}a{SEP}b")),
            (format!("{base}{SEP}a{SEP}..{SEP}b"), format!("{base}{SEP}b")),
            (format!("{base}{SEP}a{SEP}..{SEP}..{SEP}.."), root),
            (format!("{base}{SEP}a{SEP}b{SEP}"), format!("{base}{SEP}a{SEP}b")),
        ] {
            assert_eq!(
                normalize_lexical(&raw).unwrap(),
                PathBuf::from(expected),
                "raw={raw}"
            );
        }
    }

    #[test]
    fn mixed_and_repeated_separators_are_unified() {
        let cwd = std::env::current_dir().unwrap();
        let base = cwd.to_string_lossy().into_owned();
        let mixed = base.replace(SEP, "/");
        assert_eq!(
            normalize_lexical(&format!("{}//a///b", mixed)).unwrap(),
            PathBuf::from(format!("{base}{SEP}a{SEP}b"))
        );
    }

    #[test]
    fn rejects_drive_relative_and_root_relative_forms() {
        if SEP != '\\' {
            return; // Windows 固有の入力形式。
        }
        assert!(normalize_lexical("C:foo").is_err());
        assert!(normalize_lexical(r"\foo").is_err());
        assert!(normalize_lexical("C:").is_err());
        // 通常の絶対パスは通る。
        assert!(normalize_lexical(r"C:\work\webui_img").is_ok());
        // UNC は通る。
        assert!(normalize_lexical(r"\\server\share\webui_img").is_ok());
    }

    #[test]
    fn extended_prefixes_are_expanded() {
        if SEP != '\\' {
            return;
        }
        assert_eq!(
            strip_extended_prefix(r"\\?\C:\work\webui_img"),
            r"C:\work\webui_img"
        );
        assert_eq!(
            strip_extended_prefix(r"\\?\UNC\server\share\webui_img"),
            r"\\server\share\webui_img"
        );
        // 通常の UNC は先頭の `\\` を圧縮しない。
        assert_eq!(
            strip_extended_prefix(r"\\server\share\webui_img"),
            r"\\server\share\webui_img"
        );
    }

    fn temp_dir(tag: &str) -> PathBuf {
        // 単体テストでは CARGO_TARGET_TMPDIR が未定義のため OS の一時ディレクトリを使う。
        let path = std::env::temp_dir().join(format!(
            "sd-cleanup-normalize-{}-{}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn eligibility_requires_a_mapped_name_or_img_suffix() {
        let root = temp_dir("eligible");
        for name in ["webui_img", "photo_img", "Some_image", "photos"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        let inputs: Vec<String> = ["webui_img", "photo_img", "Some_image", "photos"]
            .iter()
            .map(|name| root.join(name).to_string_lossy().into_owned())
            .collect();
        let result = normalize_inputs(&inputs, &Mapping::defaults());
        let names: Vec<&str> = result.targets.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["webui_img", "photo_img", "Some_image"]);
        assert_eq!(result.warnings.len(), 1);
        assert!(result.warnings[0].contains("photos"), "{:?}", result.warnings);
        assert_eq!(result.targets[0].category, Some(Category::WebUI));
        assert_eq!(result.targets[0].origin, Some("既定名"));
        assert_eq!(result.targets[1].category, None);
        assert_eq!(result.targets[2].category, None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn deduplicates_by_normalized_case_insensitive_path() {
        let root = temp_dir("dedupe");
        fs::create_dir_all(root.join("webui_img")).unwrap();
        let folder = root.join("webui_img");
        let uppercase = folder.to_string_lossy().to_uppercase();
        // 大小文字を区別しないファイルシステムでのみ大文字表記が同じフォルダを指す。
        // 区別するファイルシステムでは存在しないパス（警告）になるため、期待値を分ける。
        let case_insensitive = Path::new(&uppercase).is_dir();
        let inputs = vec![
            folder.to_string_lossy().into_owned(),
            uppercase,
            format!("{}{}", folder.to_string_lossy(), SEP),
        ];
        let result = normalize_inputs(&inputs, &Mapping::defaults());
        assert_eq!(result.targets.len(), 1, "{:?}", result.warnings);
        assert_eq!(result.duplicates, if case_insensitive { 2 } else { 1 });
        assert_eq!(
            result.warnings.len(),
            if case_insensitive { 0 } else { 1 },
            "{:?}",
            result.warnings
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_paths_and_files_are_warnings() {
        let root = temp_dir("warnings");
        let file = root.join("note.png");
        fs::write(&file, b"x").unwrap();
        let inputs = vec![
            root.join("missing").to_string_lossy().into_owned(),
            file.to_string_lossy().into_owned(),
        ];
        let result = normalize_inputs(&inputs, &Mapping::defaults());
        assert!(result.targets.is_empty());
        assert_eq!(result.warnings.len(), 2);
        assert!(result.warnings[0].contains("存在しない"), "{:?}", result.warnings);
        assert!(result.warnings[1].contains("ファイル"), "{:?}", result.warnings);
        fs::remove_dir_all(root).unwrap();
    }
}

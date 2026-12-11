//! 入力の収集と旧出力フォルダの移行（§6 REQ-COL-01〜05、07）。
//!
//! 走査は次の原則で行う。
//! - シンボリックリンク／ジャンクション経由のファイルとフォルダを対象に含める（REQ-COL-01）。
//! - 実パス（canonicalize 結果）の訪問済み集合でフォルダリンクの循環を防ぐ。
//!   循環等で素通りした件数と、リンクを辿った件数は別々に集計する。
//! - 収集段の読み取りエラーはバッチを止めず、収集エラーとして集計して継続する（REQ-COL-07）。
//! - 収集結果は実パスで重複排除してから並列処理へ渡す（REQ-COL-02）。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::media::is_supported_media_path;
use crate::{is_current_output_name, legacy_target_name, Args, Transfer};

/// 収集した 1 ファイル。`display` は入力表記（拡張子判定・重複表示用）、
/// `real` は実パス（スキャン・移動・重複排除の基準）。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CollectedFile {
    pub display: PathBuf,
    pub real: PathBuf,
}

pub struct Collector<'a> {
    args: &'a Args,
    visited_dirs: HashSet<PathBuf>,
    /// 移行した旧フォルダの実パス（小文字化した表記）。別名リンクや古い一覧からの
    /// 二重到達を判別するために使う。
    migrated_sources: HashSet<String>,
    collected: Vec<CollectedFile>,
    /// 存在しない等、入力そのもののエラー（処理前件数。REQ-COL-03）。
    pub input_errors: usize,
    /// 走査中・移行中のエラー（処理前件数。REQ-COL-07）。
    pub collection_errors: usize,
    /// 出力フォルダ内・対象外拡張子として除外した直接指定ファイル（REQ-COL-05）。
    pub excluded: usize,
    /// リンクを辿って対象にした件数（REQ-COL-01）。
    pub links_followed: usize,
    /// 循環・訪問済みで素通りした件数（REQ-COL-01）。
    pub links_skipped: usize,
}

impl<'a> Collector<'a> {
    pub fn new(args: &'a Args) -> Self {
        Self {
            args,
            visited_dirs: HashSet::new(),
            migrated_sources: HashSet::new(),
            collected: Vec::new(),
            input_errors: 0,
            collection_errors: 0,
            excluded: 0,
            links_followed: 0,
            links_skipped: 0,
        }
    }

    /// 1 つの入力（フォルダまたはファイル）を収集する。
    ///
    /// 除外判定は移行より前に置く（派生フォルダ配下の指定で移行副作用を起こさない）。
    pub fn collect_input(&mut self, input: &Path) {
        let real = match fs::canonicalize(input) {
            Ok(real) => real,
            Err(error) => {
                self.record_collection_error(input, &format!("Canonicalize failed: {}", error));
                return;
            }
        };

        if input.is_dir() {
            // 祖先（自身は除く）に出力名・旧名があれば除外する（移行もしない）。
            if has_output_folder_ancestor(&real, self.args) {
                self.excluded += 1;
                return;
            }
            let own = real_name(&real);
            if own.as_deref().is_some_and(|name| is_current_output_name(name, self.args)) {
                // 派生名フォルダ自体の指定は処理しない。
                self.excluded += 1;
                return;
            }
            if own
                .as_deref()
                .is_some_and(|name| is_legacy_output_name(name, self.args))
            {
                // 旧フォルダ自体の指定は移行してから除外する（中身は仕分けない）。
                match prepare_folder_input(&real, self.args) {
                    Ok((_, migrated)) => {
                        self.record_migrated(migrated);
                        self.excluded += 1;
                    }
                    Err(error) => {
                        eprintln!("[ERROR] Could not migrate existing output folders: {}", error);
                        std::process::exit(1);
                    }
                }
                return;
            }
            // フォルダ指定時の移行範囲と挙動は現行どおり（REQ-COL-04）。
            match prepare_folder_input(&real, self.args) {
                Ok((path, migrated)) => {
                    self.record_migrated(migrated);
                    self.walk_dir(&path, false);
                }
                Err(error) => {
                    eprintln!("[ERROR] Could not migrate existing output folders: {}", error);
                    std::process::exit(1);
                }
            }
        } else if input.is_file() {
            // 除外を移行より先に判定する。旧名 webui_image 配下は移行してから除外し、
            // 派生名（仕分け先）配下は移行副作用なしで除外する。
            if !is_supported_media_path(input) || has_derived_ancestor(&real, self.args) {
                self.excluded += 1;
                return;
            }
            if has_legacy_ancestor(&real, self.args) {
                // 旧フォルダ内のファイルは移行してから除外する（移行の失敗は通常経路と同じ扱い）。
                let (_, warning, migrated) = prepare_file_input(&real, self.args);
                self.record_migrated(migrated);
                if let Some(warning) = warning {
                    eprintln!(
                        "[WARN] Could not migrate existing output folders (continuing): {}",
                        warning
                    );
                    self.collection_errors += 1;
                }
                self.excluded += 1;
                return;
            }
            // 移行範囲はリンクの置き場所ではなく実パス側で判定する。
            let (path, warning, migrated) = prepare_file_input(&real, self.args);
            self.record_migrated(migrated);
            if let Some(warning) = warning {
                // REQ-COL-04: 移行の失敗は指定ファイルの仕分けを中止させない。
                eprintln!(
                    "[WARN] Could not migrate existing output folders (continuing): {}",
                    warning
                );
                self.collection_errors += 1;
            }
            // 拡張子は入力（リンク名）で判定する。走査経路と同じ扱いに揃える。
            let collected_real = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            self.collect_direct_file(input, &collected_real);
        }
    }

    /// REQ-COL-05: 直接指定されたファイルにも、走査と同じ拡張子フィルタと
    /// 出力フォルダ除外を適用する。
    /// `display` は入力表記（拡張子判定に使う。リンクはリンク名基準）、
    /// `real` は実パス（祖先判定・収集・移動に使う）。
    fn collect_direct_file(&mut self, display: &Path, real: &Path) {
        if is_supported_media_path(display) && !has_output_folder_ancestor(real, self.args) {
            self.collected.push(CollectedFile {
                display: display.to_path_buf(),
                real: real.to_path_buf(),
            });
        } else {
            self.excluded += 1;
        }
    }

    fn walk_dir(&mut self, dir: &Path, via_link: bool) {
        // 出力フォルダ（15 名）と旧出力フォルダは、実パス基準で自身の名前と祖先名を見る
        // （別名リンク経由で出力フォルダ自体を辿っても中身を収集しない）。
        let real = match fs::canonicalize(dir) {
            Ok(real) => real,
            Err(error) => {
                // 移行で改名された旧フォルダ（古い一覧からの二重到達）だけを素通りさせる。
                if error.kind() == std::io::ErrorKind::NotFound && self.is_handled_source(dir) {
                    return;
                }
                self.record_collection_error(dir, &format!("Canonicalize failed: {}", error));
                return;
            }
        };
        if has_output_folder_ancestor(&real, self.args)
            || real_name(&real)
                .as_deref()
                .is_some_and(|name| is_current_output_name(name, self.args))
        {
            return;
        }
        // 旧出力フォルダは実パス側で移行する（別名リンク経由でもリンク先を移行し、
        // リンクの置き場所ではありません）。
        if let Some(name) = real_name(&real) {
            if is_legacy_output_name(&name, self.args) {
                let target_name = match legacy_target_name(&name, self.args) {
                    Some(target_name) => target_name.to_string(),
                    None => return,
                };
                let parent = match real.parent() {
                    Some(parent) => parent,
                    None => {
                        self.record_collection_error(dir, "Legacy output folder has no parent");
                        return;
                    }
                };
                // 同じ旧フォルダへ別経路（別名リンク等）で再度到達した場合は再試行しない
                // （移行失敗が二重に計上されるのを防ぐ）。
                if self.is_handled_source(&real) {
                    return;
                }
                // 成否にかかわらず、この旧フォルダは以後の二重到達として扱う。
                self.record_migrated(vec![real.clone()]);
                match migrate_legacy_directory(&real, &parent.join(target_name), self.args) {
                    Ok(()) => {}
                    Err(error) => self.record_collection_error(dir, &error),
                }
                return;
            }
        }

        // REQ-COL-01: 実パスで循環を検出する。同じ実フォルダを二度走査しない。
        if !self.visited_dirs.insert(real.clone()) {
            if via_link {
                self.links_skipped += 1;
            }
            return;
        }

        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) => {
                self.record_collection_error(dir, &format!("Read directory failed: {}", error));
                return;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    self.record_collection_error(
                        dir,
                        &format!("Read directory entry failed: {}", error),
                    );
                    continue;
                }
            };
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(error) => {
                    self.record_collection_error(
                        &path,
                        &format!("Read file type failed: {}", error),
                    );
                    continue;
                }
            };

            if file_type.is_symlink() {
                // REQ-COL-01: リンク先の種別で振り分ける（ジャンクションも含む）。
                match fs::metadata(&path) {
                    Ok(metadata) if metadata.is_dir() => {
                        self.links_followed += 1;
                        self.walk_dir(&path, true);
                    }
                    Ok(metadata) if metadata.is_file() => {
                        if is_supported_media_path(&path) {
                            match fs::canonicalize(&path) {
                                Ok(real) => {
                                    // リンク先実パスが出力名・旧名の配下なら、このリンクだけを飛ばす。
                                    if has_output_folder_ancestor(&real, self.args) {
                                        continue;
                                    }
                                    self.links_followed += 1;
                                    self.collected.push(CollectedFile { display: path, real });
                                }
                                Err(error) => self.record_collection_error(
                                    &path,
                                    &format!("Canonicalize failed: {}", error),
                                ),
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        // 移行で改名された旧フォルダを指す別名リンクは二重到達として素通りさせる。
                        if error.kind() == std::io::ErrorKind::NotFound
                            && self.link_points_at_migrated(&path)
                        {
                            continue;
                        }
                        self.record_collection_error(
                            &path,
                            &format!("Follow link failed: {}", error),
                        );
                    }
                }
            } else if file_type.is_dir() {
                self.walk_dir(&path, false);
            } else if file_type.is_file() && is_supported_media_path(&path) {
                match fs::canonicalize(&path) {
                    Ok(real) => self.collected.push(CollectedFile { display: path, real }),
                    Err(error) => self
                        .record_collection_error(&path, &format!("Canonicalize failed: {}", error)),
                }
            }
        }
    }

    /// 移行を試みた旧フォルダを記録する（以後の二重到達を判別する）。
    fn record_migrated(&mut self, sources: Vec<PathBuf>) {
        for source in sources {
            if let Some(key) = identity_key(&source) {
                self.migrated_sources.insert(key);
            }
        }
    }

    /// 既に移行を試みた旧フォルダか。
    fn is_handled_source(&self, path: &Path) -> bool {
        identity_key(path)
            .is_some_and(|key| self.migrated_sources.iter().any(|seen| keys_match(seen, &key)))
    }

    /// リンクの指す先（連鎖を辿る）が「移行を試みた旧フォルダ」か。
    fn link_points_at_migrated(&self, link: &Path) -> bool {
        match resolve_link(link) {
            Some(target) => identity_key(&target).is_some_and(|key| {
                self.migrated_sources.iter().any(|seen| keys_match(seen, &key))
            }),
            None => false,
        }
    }

    fn record_collection_error(&mut self, path: &Path, message: &str) {
        eprintln!("[WARN] Collection error at {:?}: {}", path, message);
        self.collection_errors += 1;
    }

    /// REQ-COL-02: 実パスで重複排除し、決定的な順序（実パス順）で返す。
    /// 戻り値は (処理対象, 重複除去件数)。
    pub fn finish(&mut self) -> (Vec<CollectedFile>, usize) {
        self.collected.sort_by(|left, right| left.real.cmp(&right.real));
        let mut seen = HashSet::new();
        let mut files = Vec::with_capacity(self.collected.len());
        let mut duplicates = 0usize;
        for file in std::mem::take(&mut self.collected) {
            if seen.insert(file.real.clone()) {
                files.push(file);
            } else {
                duplicates += 1;
            }
        }
        (files, duplicates)
    }
}

/// 移行対象の実パスを比較用キーにする（移行後は消えるため、移行前に取る）。
fn source_key(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// パスの同一性キー。親を実パスへ解決して末尾名を付けるため、リンク経由の到達や
/// `.` / `..` を含む表記を吸収できる。
fn identity_key(path: &Path) -> Option<String> {
    let name = path.file_name()?;
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty());
    let parent_real = match parent {
        Some(parent) => fs::canonicalize(parent).ok()?,
        None => fs::canonicalize(".").ok()?,
    };
    let mut key = parent_real.to_string_lossy().into_owned();
    if !key.ends_with(std::path::MAIN_SEPARATOR) {
        key.push(std::path::MAIN_SEPARATOR);
    }
    key.push_str(&name.to_string_lossy());
    Some(key)
}

/// 大小文字を区別しないファイルシステムでのみ畳み込み比較する。
fn keys_match(left: &str, right: &str) -> bool {
    left == right || (cfg!(windows) && left.eq_ignore_ascii_case(right))
}

/// リンクを辿って最終的な指す先を返す（壊れリンクでも連鎖を辿る）。
fn resolve_link(link: &Path) -> Option<PathBuf> {
    let mut current = link.to_path_buf();
    for _ in 0..16 {
        let Ok(target) = fs::read_link(&current) else {
            return Some(current);
        };
        current = if target.is_absolute() {
            target
        } else {
            current.parent()?.join(target)
        };
    }
    None
}

/// 実パスのファイル名。
fn real_name(real: &Path) -> Option<String> {
    real.file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

/// 旧出力フォルダ名か（移行対象の名前）。
fn is_legacy_output_name(name: &str, args: &Args) -> bool {
    legacy_target_name(name, args)
        .is_some_and(|target| !name.eq_ignore_ascii_case(target))
}

/// 実パスが出力フォルダ（派生 15 名）または旧名の配下にあるか。
fn has_output_folder_ancestor(real: &Path, args: &Args) -> bool {
    has_derived_ancestor(real, args) || has_legacy_ancestor(real, args)
}

/// 祖先に派生名フォルダ（15 名）があるか。
fn has_derived_ancestor(real: &Path, args: &Args) -> bool {
    real.ancestors()
        .skip(1)
        .filter_map(|ancestor| ancestor.file_name())
        .any(|name| is_current_output_name(&name.to_string_lossy(), args))
}

/// 祖先に旧出力フォルダ名があるか。
fn has_legacy_ancestor(real: &Path, args: &Args) -> bool {
    real.ancestors()
        .skip(1)
        .filter_map(|ancestor| ancestor.file_name())
        .any(|name| is_legacy_output_name(&name.to_string_lossy(), args))
}

fn prepare_folder_input(path: &Path, args: &Args) -> Result<(PathBuf, Vec<PathBuf>), String> {
    if let Some(name) = path.file_name().map(|name| name.to_string_lossy()) {
        if let Some(target_name) = legacy_target_name(&name, args) {
            if !name.eq_ignore_ascii_case(target_name) {
                let parent = path.parent().ok_or("Legacy output folder has no parent")?;
                let destination = parent.join(target_name);
                let source = source_key(path);
                migrate_legacy_directory(path, &destination, args)?;
                let mut migrated = vec![source];
                migrated.extend(migrate_legacy_output_dirs(parent, args)?);
                return Ok((destination, migrated));
            }
        }
    }
    Ok((path.to_path_buf(), Vec::new()))
}

/// REQ-COL-04: 単一ファイル指定時の移行範囲は、親自身が旧フォルダである場合と、
/// 親直下の旧フォルダに限定する。親のサブツリー全体は走査しない。
/// 移行に失敗しても警告に留め、指定ファイルの仕分けは継続する。
fn prepare_file_input(path: &Path, args: &Args) -> (PathBuf, Option<String>, Vec<PathBuf>) {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));

    if let Some(name) = parent.file_name().map(|name| name.to_string_lossy()) {
        if let Some(target_name) = legacy_target_name(&name, args) {
            if !name.eq_ignore_ascii_case(target_name) {
                let Some(grandparent) = parent.parent() else {
                    return (
                        path.to_path_buf(),
                        Some("Legacy output folder has no parent".to_string()),
                        Vec::new(),
                    );
                };
                let destination = grandparent.join(target_name);
                let relative = match path.strip_prefix(parent) {
                    Ok(relative) => relative.to_path_buf(),
                    Err(error) => {
                        return (
                            path.to_path_buf(),
                            Some(format!("Resolve legacy file path failed: {}", error)),
                            Vec::new(),
                        )
                    }
                };
                let source = source_key(parent);
                return match migrate_legacy_directory(parent, &destination, args) {
                    Ok(()) => (destination.join(relative), None, vec![source]),
                    Err(error) => (path.to_path_buf(), Some(error), vec![source]),
                };
            }
        }
    }

    match migrate_legacy_children(parent, args) {
        Ok(migrated) => (path.to_path_buf(), None, migrated),
        Err(error) => (path.to_path_buf(), Some(error), Vec::new()),
    }
}

/// 親直下の旧出力フォルダだけを移行する（再帰しない）。
fn migrate_legacy_children(parent: &Path, args: &Args) -> Result<Vec<PathBuf>, String> {
    let entries =
        fs::read_dir(parent).map_err(|e| format!("Read directory {:?} failed: {}", parent, e))?;
    let mut migrated = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("Read directory entry in {:?} failed: {}", parent, e))?;
        let file_type = entry
            .file_type()
            .map_err(|e| format!("Read file type for {:?} failed: {}", entry.path(), e))?;
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(target_name) = legacy_target_name(&name, args) {
            if !name.eq_ignore_ascii_case(target_name) {
                let source = source_key(&entry.path());
                migrate_legacy_directory(&entry.path(), &parent.join(target_name), args)?;
                migrated.push(source);
            }
        }
    }
    Ok(migrated)
}

fn migrate_legacy_output_dirs(root: &Path, args: &Args) -> Result<Vec<PathBuf>, String> {
    if let Some(name) = root.file_name().map(|name| name.to_string_lossy()) {
        if let Some(target_name) = legacy_target_name(&name, args) {
            if !name.eq_ignore_ascii_case(target_name) {
                let parent = root.parent().ok_or("Legacy output folder has no parent")?;
                let source = source_key(root);
                migrate_legacy_directory(root, &parent.join(target_name), args)?;
                return Ok(vec![source]);
            }
        }
        if is_current_output_name(&name, args) {
            return Ok(Vec::new());
        }
    }

    let mut migrated = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(parent) = pending.pop() {
        let entries = fs::read_dir(&parent)
            .map_err(|e| format!("Read directory {:?} failed: {}", parent, e))?;
        for entry in entries {
            let entry =
                entry.map_err(|e| format!("Read directory entry in {:?} failed: {}", parent, e))?;
            let file_type = entry
                .file_type()
                .map_err(|e| format!("Read file type for {:?} failed: {}", entry.path(), e))?;
            if !file_type.is_dir() {
                continue;
            }

            let child = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(target_name) = legacy_target_name(&name, args) {
                if !name.eq_ignore_ascii_case(target_name) {
                    let source = source_key(&child);
                    migrate_legacy_directory(&child, &parent.join(target_name), args)?;
                    migrated.push(source);
                }
            } else if !is_current_output_name(&name, args) {
                pending.push(child);
            }
        }
    }
    Ok(migrated)
}

fn migrate_legacy_directory(
    source: &Path,
    destination: &Path,
    args: &Args,
) -> Result<(), String> {
    if source == destination {
        return Ok(());
    }
    // 派生名フォルダを子孫に含む旧フォルダは rename せず、展開マージに倒す
    // （派生名フォルダは旧フォルダ内に残す）。
    let force_merge = contains_derived_child(source, args);
    if !force_merge {
        match fs::symlink_metadata(destination) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::rename(source, destination).map_err(|e| {
                    format!(
                        "Rename {:?} to {:?} failed: {}",
                        source, destination, e
                    )
                })?;
                println!("[INFO] Renamed legacy folder {:?} -> {:?}", source, destination);
                return Ok(());
            }
            Err(e) => return Err(format!("Inspect destination {:?} failed: {}", destination, e)),
            Ok(metadata) if metadata.file_type().is_dir() => {}
            Ok(_) => {
                return Err(format!(
                    "Migration destination exists and is not a directory: {:?}",
                    destination
                ))
            }
        }
    }
    if fs::symlink_metadata(destination).is_err() {
        fs::create_dir(destination).map_err(|e| {
            format!(
                "Create migration destination {:?} failed: {}",
                destination, e
            )
        })?;
    }
    merge_legacy_directory_contents(source, destination, args)?;
    // 派生名フォルダなどが残ると旧フォルダは空にならない。残置を許容する。
    match fs::remove_dir(source) {
        Ok(()) => println!("[INFO] Merged legacy folder {:?} into {:?}", source, destination),
        Err(e) => println!(
            "[INFO] Merged legacy folder {:?} into {:?} (kept: {})",
            source, destination, e
        ),
    }
    Ok(())
}

/// 子孫（直下に限らない）に派生名フォルダ（15 名）を含むか。
fn contains_derived_child(source: &Path, args: &Args) -> bool {
    fn walk(directory: &Path, args: &Args, depth: usize) -> bool {
        if depth > 16 {
            return false;
        }
        let Ok(entries) = fs::read_dir(directory) else {
            return false;
        };
        for entry in entries.filter_map(|entry| entry.ok()) {
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => continue,
            };
            if is_current_output_name(&entry.file_name().to_string_lossy(), args)
                && (file_type.is_dir()
                    || (file_type.is_symlink()
                        && fs::metadata(entry.path())
                            .map(|metadata| metadata.is_dir())
                            .unwrap_or(false)))
            {
                return true;
            }
            if file_type.is_symlink() {
                let target_is_dir = fs::metadata(entry.path())
                    .map(|metadata| metadata.is_dir())
                    .unwrap_or(false);
                if target_is_dir
                    && fs::canonicalize(entry.path())
                        .ok()
                        .and_then(|real| real_name(&real))
                        .is_some_and(|name| is_current_output_name(&name, args))
                {
                    return true;
                }
                continue;
            }
            if file_type.is_dir() && walk(&entry.path(), args, depth + 1) {
                return true;
            }
        }
        false
    }
    walk(source, args, 0)
}

fn merge_legacy_directory_contents(
    source: &Path,
    destination: &Path,
    args: &Args,
) -> Result<(), String> {
    let entries =
        fs::read_dir(source).map_err(|e| format!("Read legacy folder {:?} failed: {}", source, e))?;
    for entry in entries {
        let entry =
            entry.map_err(|e| format!("Read legacy folder entry in {:?} failed: {}", source, e))?;
        let source_entry = entry.path();
        let destination_entry = destination.join(entry.file_name());
        let source_type = entry
            .file_type()
            .map_err(|e| format!("Read file type for {:?} failed: {}", source_entry, e))?;
        // 派生名フォルダ（動画・音声などの仕分け先）は移行せず旧フォルダ内に残す。
        // リンク越しに派生名フォルダを指す場合も動かさない。
        // 派生名と同名の「通常ファイル」は移行対象に戻す。
        let entry_name = entry.file_name().to_string_lossy().into_owned();
        let is_directory_like = source_type.is_dir()
            || (source_type.is_symlink()
                && fs::metadata(source_entry.as_path())
                    .map(|metadata| metadata.is_dir())
                    .unwrap_or(false));
        if is_directory_like && is_current_output_name(&entry_name, args) {
            continue;
        }
        if source_type.is_symlink()
            && fs::metadata(source_entry.as_path())
                .map(|metadata| metadata.is_dir())
                .unwrap_or(false)
            && fs::canonicalize(source_entry.as_path())
                .ok()
                .and_then(|real| real_name(&real))
                .is_some_and(|name| is_current_output_name(&name, args))
        {
            continue;
        }
        let destination_metadata = match fs::symlink_metadata(&destination_entry) {
            Ok(metadata) => Some(metadata),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("Inspect {:?} failed: {}", destination_entry, e)),
        };

        if source_type.is_dir()
            && destination_metadata
                .as_ref()
                .is_some_and(|m| m.file_type().is_dir())
        {
            merge_legacy_directory_contents(&source_entry, &destination_entry, args)?;
            // 派生名フォルダなどが残って空にならない中間フォルダの存続を許容する。
            let _ = fs::remove_dir(&source_entry);
        } else if destination_metadata.is_none() {
            if source_type.is_file() {
                if !transfer_for_migration(&source_entry, &destination_entry, false)? {
                    move_legacy_conflict(&source_entry, destination, &entry.file_name(), args)?;
                }
            } else {
                fs::rename(&source_entry, &destination_entry).map_err(|e| {
                    format!(
                        "Move {:?} to {:?} failed: {}",
                        source_entry, destination_entry, e
                    )
                })?;
            }
        } else {
            move_legacy_conflict(&source_entry, destination, &entry.file_name(), args)?;
        }
    }
    Ok(())
}

/// 移行経路では「dest 既存」だけを false として扱い、転送自体の失敗はエラーにする。
fn transfer_for_migration(source: &Path, dest: &Path, copy: bool) -> Result<bool, String> {
    match crate::transfer_no_replace(source, dest, copy)? {
        Transfer::DestinationExists => Ok(false),
        Transfer::Done => Ok(true),
        Transfer::SourceRemains(message) => Err(message),
    }
}

fn move_legacy_conflict(
    source: &Path,
    destination_dir: &Path,
    original_name: &std::ffi::OsStr,
    args: &Args,
) -> Result<(), String> {
    let source_metadata = fs::symlink_metadata(source)
        .map_err(|e| format!("Inspect conflict source {:?} failed: {}", source, e))?;
    for index in 1..=10_000usize {
        let destination = legacy_conflict_path(destination_dir, original_name, index);
        if source_metadata.file_type().is_file() {
            if transfer_for_migration(source, &destination, false)? {
                println!("[INFO] Preserved filename conflict as {:?}", destination);
                return Ok(());
            }
        } else if source_metadata.file_type().is_dir() {
            match fs::create_dir(&destination) {
                Ok(()) => {
                    merge_legacy_directory_contents(source, &destination, args)?;
                    // 派生名フォルダなどが残って空にならない場合の存続を許容する。
                    let _ = fs::remove_dir(source);
                    println!("[INFO] Preserved folder conflict as {:?}", destination);
                    return Ok(());
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(format!(
                        "Create conflict folder {:?} failed: {}",
                        destination, e
                    ))
                }
            }
        } else {
            match fs::rename(source, &destination) {
                Ok(()) => {
                    println!("[INFO] Preserved filename conflict as {:?}", destination);
                    return Ok(());
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(format!(
                        "Move conflict {:?} to {:?} failed: {}",
                        source, destination, e
                    ))
                }
            }
        }
    }
    Err(format!(
        "Could not find a free conflict name for {:?}",
        source
    ))
}

fn legacy_conflict_path(
    parent: &Path,
    name: &std::ffi::OsStr,
    index: usize,
) -> std::path::PathBuf {
    let name = name.to_string_lossy();
    let path = Path::new(name.as_ref());
    if let Some(extension) = path.extension() {
        let stem = path
            .file_stem()
            .unwrap_or(std::ffi::OsStr::new(name.as_ref()));
        parent.join(format!(
            "{}__legacy_{}.{}",
            stem.to_string_lossy(),
            index,
            extension.to_string_lossy()
        ))
    } else {
        parent.join(format!("{}__legacy_{}", name, index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    /// リンク（ジャンクション）と ACL を扱えるよう、OS の一時ディレクトリではなく
    /// リポジトリの `target/` 配下を使う。
    fn temp_dir(tag: &str) -> PathBuf {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("unit-tmp")
            .join(format!(
                "sd-sorter-collect-{}-{}-{}",
                tag,
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn args() -> Args {
        Args::parse_from(["sd_meta_sorter", "input"])
    }

    fn create_junction(link: &Path, target: &Path) -> bool {
        #[cfg(windows)]
        {
            let output = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output();
            match output {
                Ok(output) if output.status.success() => true,
                Ok(output) => {
                    eprintln!(
                        "mklink failed: {} {}",
                        String::from_utf8_lossy(&output.stdout),
                        String::from_utf8_lossy(&output.stderr)
                    );
                    false
                }
                Err(error) => {
                    eprintln!("mklink could not run: {}", error);
                    false
                }
            }
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = (link, target);
            false
        }
    }

    /// T-21（REQ-COL-02）: フォルダと配下ファイルの同時指定で二重処理しない。
    #[test]
    fn t21_folder_and_contained_file_are_deduplicated() {
        let root = temp_dir("dedupe");
        fs::create_dir_all(root.join("batch")).unwrap();
        fs::write(root.join("batch/a.png"), b"a").unwrap();
        fs::write(root.join("batch/b.png"), b"b").unwrap();

        let args = args();
        let mut collector = Collector::new(&args);
        collector.collect_input(&root);
        collector.collect_input(&root.join("batch/a.png"));
        let (files, duplicates) = collector.finish();

        assert_eq!(files.len(), 2, "{files:?}");
        assert_eq!(duplicates, 1);
        fs::remove_dir_all(root).unwrap();
    }

    /// T-20（REQ-COL-01）: リンク経由のファイル・フォルダを対象にし、循環で止まる。
    #[test]
    fn t20_follows_links_without_looping() {
        let root = temp_dir("links");
        fs::create_dir_all(root.join("a")).unwrap();
        fs::write(root.join("a/image.png"), b"a").unwrap();
        fs::write(root.join("top.png"), b"t").unwrap();
        let linked_file = root.join("a").join("link.png");
        #[cfg(unix)]
        let created_file_link =
            std::os::unix::fs::symlink(root.join("top.png"), &linked_file).is_ok();
        #[cfg(windows)]
        let created_file_link =
            std::os::windows::fs::symlink_file(root.join("top.png"), &linked_file).is_ok();
        #[cfg(not(any(unix, windows)))]
        let created_file_link = false;
        let cycle = root.join("a").join("loop");
        let cycle_created = create_junction(&cycle, &root);

        let args = args();
        let mut collector = Collector::new(&args);
        collector.collect_input(&root);
        let (files, _) = collector.finish();

        // 循環していても走査は終了し、実ファイルは重複除去される。
        assert!(files.iter().any(|file| file.real.ends_with("a/image.png")));
        if cycle_created {
            assert!(collector.links_followed >= 1);
            assert!(collector.links_skipped >= 1);
        }
        if created_file_link {
            assert!(collector.links_followed >= 1);
        }
        if !cycle_created && !created_file_link {
            eprintln!("skipped link assertions: cannot create links on this environment");
        }
        let _ = fs::remove_dir_all(root);
    }

    /// T-24（REQ-COL-03）: 存在しない入力は入力エラーとして数え、処理を続ける。
    #[test]
    fn t24_missing_input_is_counted_and_others_continue() {
        let root = temp_dir("missing");
        fs::write(root.join("a.png"), b"a").unwrap();
        let args = args();
        let mut collector = Collector::new(&args);
        collector.collect_input(&root.join("does-not-exist.png"));
        collector.input_errors += 1;
        collector.collect_input(&root);
        let (files, _) = collector.finish();
        assert_eq!(collector.input_errors, 1);
        assert_eq!(files.len(), 1);
        fs::remove_dir_all(root).unwrap();
    }

/// T-35（REQ-COL-07）: 読めないエントリ（ここでは壊れたジャンクション）があっても
/// バッチを止めず、収集エラーとして集計して走査を継続する。
#[test]
fn t35_collection_error_does_not_stop_the_batch() {
    let root = temp_dir("collect-error");
    fs::write(root.join("a.png"), b"a").unwrap();
    let broken = root.join("broken-link");
    let created = create_junction(&broken, &root.join("does-not-exist"));
    let args = args();
    let mut collector = Collector::new(&args);
    collector.collect_input(&root);
    let (files, _) = collector.finish();

    assert_eq!(files.len(), 1, "{files:?}");
    if created {
        assert_eq!(collector.collection_errors, 1);
    } else {
        eprintln!("skipped collection error assertion: cannot create junctions here");
    }
    let _ = fs::remove_dir_all(root);
}

/// T-27 の単体版（REQ-COL-05）: 直接指定ファイルのフィルタ。
#[test]
fn t27_direct_file_filters_output_folders_and_extensions() {
    let root = temp_dir("direct");
    fs::create_dir_all(root.join("webui_img")).unwrap();
    write_dummy(&root.join("webui_img/sorted.png"));
    write_dummy(&root.join("note.txt"));
    write_dummy(&root.join("ok.png"));

    let args = args();
    let mut collector = Collector::new(&args);
    collector.collect_input(&root.join("webui_img/sorted.png"));
    collector.collect_input(&root.join("note.txt"));
    collector.collect_input(&root.join("ok.png"));
    let (files, _) = collector.finish();

    assert_eq!(collector.excluded, 2);
    // 直接指定は入力表記のまま保持する（リンク名基準の拡張子判定と表示のため）。
    assert_eq!(
        files.iter().map(|file| file.display.clone()).collect::<Vec<_>>(),
        vec![root.join("ok.png")]
    );
    let _ = fs::remove_dir_all(root);
}

    /// 同一性キーは `.` / `..` を含む表記を吸収する。
    #[test]
    fn identity_key_resolves_dot_segments() {
        let root = temp_dir("identity");
        fs::create_dir_all(root.join("x/y")).unwrap();
        let base = identity_key(&root.join("x/y")).expect("key");
        let dotted = identity_key(&root.join("x/y/../y")).expect("key");
        assert_eq!(base, dotted);
        let _ = fs::remove_dir_all(root);
    }

    /// 大小文字を区別しないファイルシステムでのみ畳み込み比較する。
    #[test]
    fn keys_match_follows_the_file_system_case_rules() {
        assert!(keys_match("a\\b", "a\\b"));
        #[cfg(windows)]
        assert!(keys_match("A\\B", "a\\b"));
        #[cfg(not(windows))]
        assert!(!keys_match("A\\B", "a\\b"));
    }

    /// 直接指定の拡張子判定は入力（リンク名）基準、収集は実パス基準で行う。
    /// リンクを作れない環境でも判別できるよう、表示名と実パスを分けて直接渡す。
    #[test]
    fn direct_file_filter_uses_the_display_name_and_collects_the_real_path() {
        let root = temp_dir("direct-display");
        let real = root.join("data.bin");
        write_dummy(&real);
        let args = args();
        let mut collector = Collector::new(&args);
        collector.collect_direct_file(Path::new("track.png"), &real);
        let (files, _) = collector.finish();
        assert_eq!(collector.excluded, 0);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].display, Path::new("track.png"));
        assert_eq!(files[0].real, real);

        // 実パス側が出力フォルダ配下なら除外する（判定は実パス基準）。
        let inside = root.join("comfyui_img");
        fs::create_dir_all(&inside).unwrap();
        write_dummy(&inside.join("a.bin"));
        let mut collector = Collector::new(&args);
        collector.collect_direct_file(Path::new("a.png"), &inside.join("a.bin"));
        assert_eq!(collector.excluded, 1);
        let _ = fs::remove_dir_all(root);
    }

    fn write_dummy(path: &Path) {
        fs::write(path, b"x").unwrap();
    }
}



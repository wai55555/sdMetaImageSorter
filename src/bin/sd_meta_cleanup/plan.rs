//! 相 2（移動）と相 3（フォルダ削除判定）の共通データと dry-run シミュレーション（§7.2）。
//!
//! 本実行は `execute.rs` が同じ順序・同じ集計型で行う。ここでは実移動をせずに
//! 「戻し予定」「衝突予測」「削除予定」を仮想状態で求める。
//!
//! 順序は決定的とする: 対象フォルダは深さ降順 → 正規化後パスの昇順、フォルダ内の
//! 戻し対象はファイル名の昇順（いずれも Unicode 小文字化した序数比較、同点は元の文字列）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use sd_meta_tools::common::is_supported_image_path;

use crate::args::Category;
use crate::fsx::{is_reparse_point, metadata_is_reparse};
use crate::normalize::{path_key, Target};
use crate::scan::{EntryKind, FileJudgement, Snapshot, Verdict};

/// §7.3 の集計カテゴリ（相互排他）。走査数＝6 カテゴリの和。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    pub kept_correct: usize,
    pub kept_unknown: usize,
    pub return_none: usize,
    pub return_misplaced: usize,
    pub collision: usize,
    pub error: usize,
}

impl Counts {
    pub fn scanned(&self) -> usize {
        self.kept_correct
            + self.kept_unknown
            + self.return_none
            + self.return_misplaced
            + self.collision
            + self.error
    }

    pub fn returns(&self) -> usize {
        self.return_none + self.return_misplaced
    }
}

/// 削除判定の結果（FR-RPT-01 のラベル）。
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DeleteOutcome {
    /// (a) 相 1 の直下読込失敗。
    ReadFailed,
    /// (b) 相 2 で戻し中止（親フォルダ読込失敗、または相 2 開始直前の再判定でリンク検出）。
    AbortedInPhase2(String),
    /// 削除（dry-run では削除予定、本実行では削除済み）。
    Deleted { already_empty: bool },
    /// 保持オプションにより存続。
    KeptByOption { already_empty: bool },
    /// 残留のため存続。
    KeptResidual,
    /// (c) 相 3 の再読込失敗（本実行のみ）。
    ReloadFailed(String),
    /// (d) 相 3 の再判定でリンク／リパースポイントを検出（本実行のみ）。
    LinkDetectedInPhase3(String),
    /// (e) 相 3 の再判定で属性取得に失敗（本実行のみ）。
    AttributeFailedInPhase3(String),
    /// フォルダ削除の失敗（本実行のみ）。
    DeleteFailed(String),
}

impl DeleteOutcome {
    /// フォルダ単位エラーか（終了コード 1 の条件）。
    pub fn is_folder_error(&self) -> bool {
        matches!(
            self,
            DeleteOutcome::ReadFailed
                | DeleteOutcome::AbortedInPhase2(_)
                | DeleteOutcome::ReloadFailed(_)
                | DeleteOutcome::LinkDetectedInPhase3(_)
                | DeleteOutcome::AttributeFailedInPhase3(_)
                | DeleteOutcome::DeleteFailed(_)
        )
    }

    pub fn deleted(&self) -> bool {
        matches!(self, DeleteOutcome::Deleted { .. })
    }
}

/// 残留内訳（FR-RPT-01）。種別件数の合計はエントリ総数と一致する。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Breakdown {
    pub total: usize,
    pub image_files: usize,
    pub other_files: usize,
    pub dirs: usize,
    pub links: usize,
    pub new_entries: usize,
}

/// フォルダ 1 件分の報告内容。
#[derive(Clone, Debug)]
pub struct FolderReport {
    pub path: PathBuf,
    pub category: Option<Category>,
    pub origin: Option<&'static str>,
    pub counts: Counts,
    /// 対象外残留の内訳（通常ファイル（その他）／ディレクトリ／リンク）。
    pub non_target: [usize; 3],
    /// 戻し予定／戻し済み（名前と、誤配置かどうか）。
    pub returns: Vec<(String, bool)>,
    /// 衝突スキップ（個別行、FR-RPT-02）。
    pub collisions: Vec<String>,
    /// エラー（個別行、FR-RPT-02）。
    pub errors: Vec<String>,
    pub outcome: DeleteOutcome,
    /// 存続時の残留内訳。読込失敗などで判定不能な場合は `None`（＝「不明」）。
    pub breakdown: Option<Breakdown>,
    /// 相 1 時点で空だったか（FR-MOV-05 の区別）。
    pub was_empty: bool,
    /// 走査数（相 1 読込失敗フォルダは不明）。
    pub scanned: Option<usize>,
}

/// 相 2・相 3 の結果（dry-run と本実行で共通の形）。
#[derive(Debug, Default)]
pub struct Simulation {
    pub folders: Vec<FolderReport>,
    /// 相 2・相 3 の処理順（深さ降順 → パス昇順）。報告もこの順で出す。
    pub order: Vec<usize>,
    pub duplicates: usize,
}

/// 相 1 のスナップショットから、相 2・相 3 の dry-run シミュレーションを行う。
pub fn simulate(
    targets: &[Target],
    snapshots: &[Result<Snapshot, String>],
    keep_empty_folders: bool,
    duplicates: usize,
) -> Simulation {
    let mut reports = build_reports(targets, snapshots);
    let order = folder_order(targets);
    let target_by_path = target_index_by_path(targets);
    let return_order = return_plan(snapshots);

    // 仮想エントリ集合（小文字化した名前 → 種別）。
    let mut virtuals: BTreeMap<String, BTreeMap<String, EntryKind>> = BTreeMap::new();
    for (index, snapshot) in snapshots.iter().enumerate() {
        if let Ok(snapshot) = snapshot {
            virtuals.insert(path_key(&targets[index].path), entry_map(&snapshot.entries));
        }
    }

    // 相 2: 開始時の戻し先読込可否。
    let mut aborts: Vec<Option<String>> = vec![None; targets.len()];
    for &index in &order {
        if return_order[index].is_empty() {
            continue;
        }
        let Some(parent) = targets[index].path.parent() else {
            aborts[index] = Some("親フォルダを取得できません".to_string());
            continue;
        };
        if !ensure_virtual(parent, &target_by_path, snapshots, &mut virtuals) {
            aborts[index] = Some(format!(
                "戻し先（親フォルダ）の読込に失敗: {}",
                parent.display()
            ));
        }
    }

    // 相 2: 深い順に、衝突を仮想で判定しながら戻す。
    for &index in &order {
        if return_order[index].is_empty() || aborts[index].is_some() {
            continue;
        }
        let target = &targets[index];
        let Some(parent) = target.path.parent() else {
            aborts[index] = Some("親フォルダを取得できません".to_string());
            continue;
        };
        // 本実行と同じ再判定を dry-run でも行う（読み取りのみ）。
        if let Some(reason) = reparse_abort(&target.path, Some(parent)) {
            aborts[index] = Some(reason);
            continue;
        }
        let own_key = path_key(&target.path);
        let parent_key = path_key(parent);
        let snapshot = snapshots[index].as_ref().ok().expect("相 1 成功");
        for &file_index in &return_order[index] {
            let file = &snapshot.files[file_index];
            let occupied = virtuals
                .get(&parent_key)
                .is_some_and(|entries| entries.contains_key(&file.lower));
            if occupied {
                record_collision(&mut reports, index, file);
                continue;
            }
            if let Some(entries) = virtuals.get_mut(&own_key) {
                entries.remove(&file.lower);
            }
            if let Some(entries) = virtuals.get_mut(&parent_key) {
                entries.insert(file.lower.clone(), EntryKind::ImageFile);
            }
        }
    }

    // 相 2 で中止したフォルダは、戻し予定分をエラーへ振り替え、相 3 からも除外する。
    for (index, abort) in aborts.iter().enumerate() {
        if let Some(reason) = abort {
            abort_folder(&mut reports, index, reason.clone());
        }
    }

    // 相 3: 深い順に、仮想残留で削除可否を判定する（子の削除を親の判定へ反映する）。
    let mut deleted_paths: BTreeSet<String> = BTreeSet::new();
    for &index in &order {
        // 相 1 読込失敗フォルダは相 3 の対象外（再読込・仮想判定もしない）。
        if matches!(reports[index].outcome, DeleteOutcome::ReadFailed) {
            continue;
        }
        let key = path_key(&targets[index].path);
        let snapshot = snapshots[index].as_ref().ok();
        if matches!(reports[index].outcome, DeleteOutcome::AbortedInPhase2(_)) {
            // (b): スナップショット時点の値 − 削除された子対象フォルダ ＋ 子からの戻入成功分。
            reports[index].breakdown = snapshot.map(|snapshot| {
                let mut residual = virtuals.get(&key).cloned().unwrap_or_default();
                remove_deleted_children(
                    &mut residual,
                    &key,
                    &deleted_paths,
                    targets,
                    &target_by_path,
                );
                breakdown_from(&residual, snapshot)
            });
            continue;
        }
        let residual = virtuals.get(&key).cloned().unwrap_or_default();
        if residual.is_empty() {
            if keep_empty_folders {
                reports[index].outcome = DeleteOutcome::KeptByOption {
                    already_empty: reports[index].was_empty,
                };
                reports[index].breakdown = Some(Breakdown::default());
            } else {
                reports[index].outcome = DeleteOutcome::Deleted {
                    already_empty: reports[index].was_empty,
                };
                deleted_paths.insert(key.clone());
                // 削除されるフォルダは親の仮想残留から取り除いてから親を判定する。
                if let Some(parent) = targets[index].path.parent() {
                    if let Some(entries) = virtuals.get_mut(&path_key(parent)) {
                        entries.remove(&targets[index].name.to_lowercase());
                    }
                }
            }
            continue;
        }
        reports[index].outcome = DeleteOutcome::KeptResidual;
        reports[index].breakdown = snapshot.map(|snapshot| breakdown_from(&residual, snapshot));
    }

    Simulation {
        folders: reports,
        order,
        duplicates,
    }
}

/// 相 1 の結果をフォルダごとの報告へ取り込む（本実行と dry-run で共通）。
pub fn build_reports(
    targets: &[Target],
    snapshots: &[Result<Snapshot, String>],
) -> Vec<FolderReport> {
    let mut reports: Vec<FolderReport> = targets
        .iter()
        .map(|target| FolderReport {
            path: target.path.clone(),
            category: target.category,
            origin: target.origin,
            counts: Counts::default(),
            non_target: [0, 0, 0],
            returns: Vec::new(),
            collisions: Vec::new(),
            errors: Vec::new(),
            outcome: DeleteOutcome::KeptResidual,
            breakdown: None,
            was_empty: false,
            scanned: None,
        })
        .collect();

    for (index, snapshot) in snapshots.iter().enumerate() {
        let Ok(snapshot) = snapshot else {
            reports[index].outcome = DeleteOutcome::ReadFailed;
            continue;
        };
        reports[index].scanned = Some(snapshot.files.len());
        reports[index].was_empty = snapshot.entries.is_empty();
        let [image_files, other_files, dirs, links] = snapshot.kind_counts();
        reports[index].non_target = [other_files, dirs, links];
        debug_assert_eq!(
            image_files, snapshot.files.len(),
            "対象拡張子の通常ファイル数は走査数と一致する"
        );
        for file in &snapshot.files {
            match &file.verdict {
                Verdict::KeepCorrect => reports[index].counts.kept_correct += 1,
                Verdict::KeepUnknown => reports[index].counts.kept_unknown += 1,
                Verdict::ReturnNone => {
                    reports[index].counts.return_none += 1;
                    reports[index].returns.push((file.name.clone(), false));
                }
                Verdict::ReturnMisplaced => {
                    reports[index].counts.return_misplaced += 1;
                    reports[index].returns.push((file.name.clone(), true));
                }
                Verdict::Error(reason) => {
                    reports[index].counts.error += 1;
                    reports[index]
                        .errors
                        .push(format!("{}（{}）", file.name, reason));
                }
            }
        }
        // 表示用の戻し予定一覧も、相 2 と同じファイル名昇順に固定する（§7.2 の決定的順序）。
        reports[index].returns.sort_by(|left, right| {
            left.0
                .to_lowercase()
                .cmp(&right.0.to_lowercase())
                .then_with(|| left.0.cmp(&right.0))
        });
        // §7.3 の検算式: 走査数＝6 カテゴリの和。
        debug_assert_eq!(
            snapshot.files.len(),
            reports[index].counts.scanned(),
            "走査数は集計カテゴリの和と一致する"
        );
    }
    reports
}

/// 各フォルダの戻し対象を、ファイル名の昇順で固定する（相 2 の処理順）。
pub fn return_plan(snapshots: &[Result<Snapshot, String>]) -> Vec<Vec<usize>> {
    let mut return_order: Vec<Vec<usize>> = vec![Vec::new(); snapshots.len()];
    for (index, snapshot) in snapshots.iter().enumerate() {
        let Ok(snapshot) = snapshot else { continue };
        for (file_index, file) in snapshot.files.iter().enumerate() {
            if file.verdict.is_return() {
                return_order[index].push(file_index);
            }
        }
        return_order[index].sort_by(|&left, &right| {
            let left_file = &snapshot.files[left];
            let right_file = &snapshot.files[right];
            left_file
                .lower
                .cmp(&right_file.lower)
                .then_with(|| left_file.name.cmp(&right_file.name))
        });
    }
    return_order
}

/// 相 2 で戻しを中止したフォルダの集計を、エラーへ振り替える（本実行と dry-run で共通）。
pub fn abort_folder(reports: &mut [FolderReport], index: usize, reason: String) {
    reports[index].counts.error += reports[index].counts.returns();
    reports[index].counts.return_none = 0;
    reports[index].counts.return_misplaced = 0;
    // FR-RPT-02: 戻せなかったファイルはファイル名が分かる形で個別行も出す。
    for (name, _) in std::mem::take(&mut reports[index].returns) {
        reports[index]
            .errors
            .push(format!("{}（フォルダ単位エラーのため戻さず残します）", name));
    }
    reports[index].outcome = DeleteOutcome::AbortedInPhase2(reason.clone());
    reports[index]
        .errors
        .push(format!("フォルダ単位エラー: {}", reason));
}

/// 衝突としてカウントし、戻し予定の一覧から外す（本実行と dry-run で共通）。
pub fn record_collision(reports: &mut [FolderReport], index: usize, file: &FileJudgement) {
    reports[index].counts.collision += 1;
    let entry = (file.name.clone(), file.verdict == Verdict::ReturnMisplaced);
    decrement_returns(&mut reports[index].counts, &entry.1);
    if let Some(position) = reports[index]
        .returns
        .iter()
        .position(|item| *item == entry)
    {
        reports[index].returns.remove(position);
    }
    reports[index].collisions.push(format!(
        "{}（戻し先に同名のエントリがあるため残します）",
        file.name
    ));
}

/// 戻しの失敗を「戻し」から「エラー」へ振り替える（本実行のみ）。
pub fn record_move_error(
    reports: &mut [FolderReport],
    index: usize,
    file: &FileJudgement,
    message: String,
) {
    reports[index].counts.error += 1;
    let entry = (file.name.clone(), file.verdict == Verdict::ReturnMisplaced);
    decrement_returns(&mut reports[index].counts, &entry.1);
    if let Some(position) = reports[index]
        .returns
        .iter()
        .position(|item| *item == entry)
    {
        reports[index].returns.remove(position);
    }
    reports[index]
        .errors
        .push(format!("{}（{}）", file.name, message));
}

fn decrement_returns(counts: &mut Counts, misplaced: &bool) {
    if *misplaced {
        counts.return_misplaced = counts.return_misplaced.saturating_sub(1);
    } else {
        counts.return_none = counts.return_none.saturating_sub(1);
    }
}

/// 相 2・相 3 の処理順（深さ降順 → 小文字化パス昇順 → 元のパス昇順）。
pub fn folder_order(targets: &[Target]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..targets.len()).collect();
    order.sort_by(|&left, &right| {
        let a = &targets[left];
        let b = &targets[right];
        b.depth
            .cmp(&a.depth)
            .then_with(|| path_key(&a.path).cmp(&path_key(&b.path)))
            .then_with(|| {
                a.path
                    .to_string_lossy()
                    .cmp(&b.path.to_string_lossy())
            })
    });
    order
}

/// 正規化後パス（小文字化）→ targets の添字。
pub fn target_index_by_path(targets: &[Target]) -> BTreeMap<String, usize> {
    targets
        .iter()
        .enumerate()
        .map(|(index, target)| (path_key(&target.path), index))
        .collect()
}

pub fn entry_map(entries: &[(String, EntryKind)]) -> BTreeMap<String, EntryKind> {
    entries
        .iter()
        .map(|(name, kind)| (name.to_lowercase(), *kind))
        .collect()
}

/// フォルダ自身と戻し先（親）のリンク／リパースポイント再判定（FR-TGT-06・FR-MOV-02）。
pub fn reparse_abort(folder: &Path, parent: Option<&Path>) -> Option<String> {
    match is_reparse_point(folder) {
        Err(error) => {
            return Some(format!(
                "属性取得に失敗（{}）: {}",
                folder.display(),
                error
            ))
        }
        Ok(true) => {
            return Some(format!(
                "リンク／リパースポイントを検出（{}）",
                folder.display()
            ))
        }
        Ok(false) => {}
    }
    if let Some(parent) = parent {
        match is_reparse_point(parent) {
            Err(error) => {
                return Some(format!(
                    "属性取得に失敗（戻し先 {}）: {}",
                    parent.display(),
                    error
                ))
            }
            Ok(true) => {
                return Some(format!(
                    "戻し先がリンク／リパースポイント（{}）",
                    parent.display()
                ))
            }
            Ok(false) => {}
        }
    }
    None
}

/// 仮想状態を用意する。対象フォルダは相 1 のスナップショット、それ以外は相 2 開始時の実読込。
fn ensure_virtual(
    path: &Path,
    target_by_path: &BTreeMap<String, usize>,
    snapshots: &[Result<Snapshot, String>],
    virtuals: &mut BTreeMap<String, BTreeMap<String, EntryKind>>,
) -> bool {
    let key = path_key(path);
    if virtuals.contains_key(&key) {
        return true;
    }
    if let Some(&index) = target_by_path.get(&key) {
        if let Ok(snapshot) = &snapshots[index] {
            virtuals.insert(key, entry_map(&snapshot.entries));
            return true;
        }
    }
    match read_entries(path) {
        Some(entries) => {
            virtuals.insert(key, entries);
            true
        }
        None => false,
    }
}

/// 相 2 開始時の実読込。個別エントリの失敗は読込全体の失敗とみなす（§7.2 共通規則）。
///
/// この集合は戻し先の占有（同名があるか）を調べるためだけに使う。エントリごとの
/// 属性取得（`symlink_metadata`）は行わず、ディレクトリ列挙が持つ型情報から種別を決める
/// （戻し先が巨大な写真ルートでも、エントリ数分の余計な呼び出しをしない）。
fn read_entries(path: &Path) -> Option<BTreeMap<String, EntryKind>> {
    read_entries_with(path, false)
}

/// 相 3 の再読込。残留内訳に使うため、属性（`symlink_metadata`）で種別を決める。
pub fn read_entries_accurate(path: &Path) -> Option<BTreeMap<String, EntryKind>> {
    read_entries_with(path, true)
}

fn read_entries_with(path: &Path, attributes: bool) -> Option<BTreeMap<String, EntryKind>> {
    let reader = fs::read_dir(path).ok()?;
    let mut entries = BTreeMap::new();
    for entry in reader {
        let entry = entry.ok()?;
        let kind = if attributes {
            let metadata = fs::symlink_metadata(entry.path()).ok()?;
            if metadata_is_reparse(&metadata) {
                EntryKind::Link
            } else if metadata.is_dir() {
                EntryKind::Directory
            } else if metadata.is_file() && is_supported_image_path(&entry.path()) {
                EntryKind::ImageFile
            } else {
                EntryKind::OtherFile
            }
        } else {
            let file_type = entry.file_type().ok()?;
            if file_type.is_symlink() {
                EntryKind::Link
            } else if file_type.is_dir() {
                EntryKind::Directory
            } else if is_supported_image_path(&entry.path()) {
                EntryKind::ImageFile
            } else {
                EntryKind::OtherFile
            }
        };
        entries.insert(entry.file_name().to_string_lossy().to_lowercase(), kind);
    }
    Some(entries)
}

/// (b) の算式: 削除された直下の子対象フォルダのエントリを仮想残留から減算する。
fn remove_deleted_children(
    residual: &mut BTreeMap<String, EntryKind>,
    folder_key: &str,
    deleted_paths: &BTreeSet<String>,
    targets: &[Target],
    target_by_path: &BTreeMap<String, usize>,
) {
    for deleted in deleted_paths {
        let Some(&index) = target_by_path.get(deleted) else {
            continue;
        };
        let Some(parent) = targets[index].path.parent() else {
            continue;
        };
        if path_key(parent) == folder_key {
            residual.remove(&targets[index].name.to_lowercase());
        }
    }
}

/// 残留から種別内訳と「スナップショット時点に無かったエントリ」を数える。
pub fn breakdown_from(residual: &BTreeMap<String, EntryKind>, snapshot: &Snapshot) -> Breakdown {
    let snapshot_names: BTreeSet<String> = snapshot.entry_names().into_iter().collect();
    let mut breakdown = Breakdown {
        total: residual.len(),
        ..Breakdown::default()
    };
    for (name, kind) in residual {
        match kind {
            EntryKind::ImageFile => breakdown.image_files += 1,
            EntryKind::OtherFile => breakdown.other_files += 1,
            EntryKind::Directory => breakdown.dirs += 1,
            EntryKind::Link => breakdown.links += 1,
        }
        if !snapshot_names.contains(name) {
            breakdown.new_entries += 1;
        }
    }
    breakdown
}

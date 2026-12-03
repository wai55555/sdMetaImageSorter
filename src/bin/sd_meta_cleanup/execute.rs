//! 相 2（移動）と相 3（フォルダ削除判定）の本実行（§7.2、FR-MOV）。
//!
//! 順序・集計・報告は dry-run（`plan::simulate`）と共通で、ここだけが実際に
//! ファイルを動かしフォルダを削除する。移動は sorter の `transfer_no_replace`
//! （上書きしない）を移動モード固定でそのまま使う（FR-MOV-02・FR-MOV-03）。
//! 移動は逐次実行する（NFR-PERF-02: 並列にすると排他作成の勝者が実行ごとに変わる）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use sd_meta_tools::transfer::{transfer_no_replace, Transfer};

use crate::fsx::{is_reparse_point, metadata_is_reparse, FileStamp};
use crate::normalize::{path_key, Target};
use crate::plan::{
    abort_folder, breakdown_from, build_reports, entry_map, folder_order, read_entries_accurate,
    record_collision, record_move_error, reparse_abort, return_plan, Breakdown, DeleteOutcome,
    Simulation,
};
use crate::scan::{EntryKind, Snapshot};

/// 相 2・相 3 を実行する。
pub fn execute(
    targets: &[Target],
    snapshots: &[Result<Snapshot, String>],
    keep_empty_folders: bool,
    duplicates: usize,
) -> Simulation {
    let mut reports = build_reports(targets, snapshots);
    let order = folder_order(targets);
    let return_order = return_plan(snapshots);

    // 相 2: 開始時の戻し先読込可否。同時に、戻し先の占有（小文字化したエントリ名）を
    // 親フォルダごとに 1 回だけ列挙して使い回す（衝突判定を dry-run と同じ照合にする）。
    let mut aborts: Vec<Option<String>> = vec![None; targets.len()];
    let mut occupancy: Occupancy = BTreeMap::new();
    for &index in &order {
        if return_order[index].is_empty() {
            continue;
        }
        let Some(parent) = targets[index].path.parent() else {
            aborts[index] = Some("親フォルダを取得できません".to_string());
            continue;
        };
        let key = path_key(parent);
        if !occupancy.contains_key(&key) {
            occupancy.insert(key.clone(), read_names(parent));
        }
        if let Some(Err(reason)) = occupancy.get(&key) {
            aborts[index] = Some(format!(
                "戻し先（親フォルダ）の読込に失敗: {}（{}）",
                parent.display(),
                reason
            ));
        }
    }

    // (b) の残留内訳のための記帳（スナップショット時点の値に足し引きする）。
    let mut returned_in: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut deleted_children: BTreeMap<String, Vec<String>> = BTreeMap::new();

    // 相 2: 深い順に逐次実行する。
    for &index in &order {
        if return_order[index].is_empty() || aborts[index].is_some() {
            continue;
        }
        let target = &targets[index];
        let Some(parent) = target.path.parent() else {
            aborts[index] = Some("親フォルダを取得できません".to_string());
            continue;
        };
        // 各フォルダの処理開始直前に、対象フォルダ自身と戻し先の再判定を行う。
        if let Some(reason) = reparse_abort(&target.path, Some(parent)) {
            aborts[index] = Some(reason);
            continue;
        }
        let parent_key = path_key(parent);
        let snapshot = snapshots[index].as_ref().ok().expect("相 1 成功");
        for &file_index in &return_order[index] {
            let file = &snapshot.files[file_index];
            // 戻し先の名前は元の OS 文字列のまま使う（表示用の lossy 名で改名しない）。
            let destination = parent.join(&file.file_name);

            // FR-MOV-02: 戻し先の事前存在確認。大小文字を区別しない照合で、dry-run の
            // 衝突予測と同じ判定にする（`A.PNG` がある親へ `a.png` を戻さない）。
            let occupied = occupancy
                .get(&parent_key)
                .and_then(|names| names.as_ref().ok())
                .is_some_and(|names| names.contains(&file.lower));
            if occupied {
                record_collision(&mut reports, index, file);
                continue;
            }

            // 同じく FR-MOV-02: その時点の状態に対する確認（リンクを辿らない）。
            match fs::symlink_metadata(&destination) {
                Ok(_) => {
                    record_collision(&mut reports, index, file);
                    continue;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    record_move_error(
                        &mut reports,
                        index,
                        file,
                        format!("戻し先の存在確認に失敗: {}", error),
                    );
                    continue;
                }
            }

            // FR-MOV-02: 移動元の再検証（相 1 の判定後に置き換わったものを戻さない）。
            if let Err(reason) = verify_source(&file.path, file.stamp.as_ref()) {
                record_move_error(&mut reports, index, file, reason);
                continue;
            }

            // FR-MOV-03: 移動モード固定（コピーを残さない）。
            match transfer_no_replace(&file.path, &destination, false) {
                Ok(Transfer::Done) => {
                    mark_occupied(&mut occupancy, &parent_key, &file.lower);
                    returned_in
                        .entry(parent_key.clone())
                        .or_default()
                        .push(file.lower.clone());
                }
                Ok(Transfer::SourceRemains(message)) => {
                    // 戻し先への作成は完了している（複製が残る）。ファイルはフォルダ内に残る。
                    // 戻し先には実体があるので占有に加え、残留内訳にも戻入として数える。
                    mark_occupied(&mut occupancy, &parent_key, &file.lower);
                    returned_in
                        .entry(parent_key.clone())
                        .or_default()
                        .push(file.lower.clone());
                    record_move_error(
                        &mut reports,
                        index,
                        file,
                        format!(
                            "戻し先への作成は完了したが元ファイルを削除できません（戻し先にも複製が残っています）: {}",
                            message
                        ),
                    );
                }
                Ok(Transfer::DestinationExists) => {
                    // 事前確認を通過した後に起きた失敗は、理由を問わずエラー。
                    record_move_error(
                        &mut reports,
                        index,
                        file,
                        "事前確認の後に戻し先へ同名のエントリが現れたため移動できません"
                            .to_string(),
                    );
                }
                Err(message) => {
                    // リンクを辿らずに「戻し先に何か残っているか」を確認する。
                    let incomplete = fs::symlink_metadata(&destination).is_ok();
                    let note = if incomplete {
                        "。戻し先に不完全なファイルが残っている可能性があります"
                    } else {
                        ""
                    };
                    record_move_error(
                        &mut reports,
                        index,
                        file,
                        format!("移動に失敗: {}{}", message, note),
                    );
                }
            }
        }
    }

    // 相 2 で中止したフォルダは、戻し予定分をエラーへ振り替え、相 3 からも除外する。
    for (index, abort) in aborts.iter().enumerate() {
        if let Some(reason) = abort {
            abort_folder(&mut reports, index, reason.clone());
        }
    }

    // 相 3: 深い順に 1 件ずつ、再判定 → 再読込 → 空なら即削除を完了させる。
    for &index in &order {
        if matches!(reports[index].outcome, DeleteOutcome::ReadFailed) {
            continue;
        }
        let target = &targets[index];
        let key = path_key(&target.path);
        let snapshot = snapshots[index].as_ref().ok();

        if matches!(reports[index].outcome, DeleteOutcome::AbortedInPhase2(_)) {
            // (b): スナップショット時点の値 − 削除された子対象フォルダ ＋ 子からの戻入成功分。
            reports[index].breakdown = snapshot.map(|snapshot| {
                let mut residual = entry_map(&snapshot.entries);
                if let Some(children) = deleted_children.get(&key) {
                    for name in children {
                        residual.remove(name);
                    }
                }
                if let Some(names) = returned_in.get(&key) {
                    for name in names {
                        residual.insert(name.clone(), EntryKind::ImageFile);
                    }
                }
                breakdown_from(&residual, snapshot)
            });
            continue;
        }

        // FR-MOV-04: 削除判定の直前に、対象フォルダ自身のリンク／リパースポイントを再判定する。
        match is_reparse_point(&target.path) {
            Err(error) => {
                reports[index].outcome = DeleteOutcome::AttributeFailedInPhase3(format!(
                    "属性取得に失敗（{}）: {}",
                    target.path.display(),
                    error
                ));
                continue;
            }
            Ok(true) => {
                reports[index].outcome = DeleteOutcome::LinkDetectedInPhase3(format!(
                    "リンク／リパースポイントを検出（{}）",
                    target.path.display()
                ));
                continue;
            }
            Ok(false) => {}
        }

        // 再読込して「エントリが 1 件も無い」ことを確認できた場合に限り削除する。
        let Some(entries) = read_entries_accurate(&target.path) else {
            reports[index].outcome = DeleteOutcome::ReloadFailed(format!(
                "直下の再読込に失敗（{}）",
                target.path.display()
            ));
            continue;
        };
        if !entries.is_empty() {
            reports[index].outcome = DeleteOutcome::KeptResidual;
            reports[index].breakdown =
                snapshot.map(|snapshot| breakdown_from(&entries, snapshot));
            continue;
        }
        if keep_empty_folders {
            reports[index].outcome = DeleteOutcome::KeptByOption {
                already_empty: reports[index].was_empty,
            };
            reports[index].breakdown = Some(Breakdown::default());
            continue;
        }
        // 再帰削除は使わない（空でなければ失敗する API で二重に守る）。
        match fs::remove_dir(&target.path) {
            Ok(()) => {
                reports[index].outcome = DeleteOutcome::Deleted {
                    already_empty: reports[index].was_empty,
                };
                reports[index].breakdown = None;
                if let Some(parent) = target.path.parent() {
                    deleted_children
                        .entry(path_key(parent))
                        .or_default()
                        .push(target.name.to_lowercase());
                }
            }
            Err(error) => {
                reports[index].outcome =
                    DeleteOutcome::DeleteFailed(format!("{}", error));
                reports[index].breakdown = Some(Breakdown::default());
            }
        }
    }

    Simulation {
        folders: reports,
        order,
        duplicates,
    }
}

/// 戻し先の占有（小文字化したエントリ名）。親フォルダごとに 1 回だけ列挙する。
type Occupancy = BTreeMap<String, Result<BTreeSet<String>, String>>;

/// フォルダ直下のエントリ名（小文字化）。個別エントリの失敗は読込全体の失敗とみなす。
fn read_names(path: &Path) -> Result<BTreeSet<String>, String> {
    let reader = fs::read_dir(path).map_err(|error| error.to_string())?;
    let mut names = BTreeSet::new();
    for entry in reader {
        let entry = entry.map_err(|error| error.to_string())?;
        names.insert(entry.file_name().to_string_lossy().to_lowercase());
    }
    Ok(names)
}

/// 戻した名前を占有へ反映する（同じ親へ同名を戻す 2 件目を衝突にする）。
fn mark_occupied(occupancy: &mut Occupancy, parent_key: &str, lower: &str) {
    if let Some(Ok(names)) = occupancy.get_mut(parent_key) {
        names.insert(lower.to_string());
    }
}

/// FR-MOV-02: 移動直前の移動元再検証。
fn verify_source(path: &Path, stamp: Option<&FileStamp>) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("移動元の属性取得に失敗: {}", error))?;
    if metadata_is_reparse(&metadata) {
        return Err("移動元がリンク／リパースポイントになったため移動しません".to_string());
    }
    if !metadata.is_file() {
        return Err("移動元が通常ファイルでないため移動しません".to_string());
    }
    let Some(stamp) = stamp else {
        return Err("相 1 のサイズ・更新時刻が記録されていないため移動しません".to_string());
    };
    if !stamp.matches(&metadata) {
        return Err(
            "相 1 の判定後にサイズまたは更新時刻が変わったため移動しません".to_string(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "sd-cleanup-verify-{}-{}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    /// 占有は小文字化した名前で持つため、大小文字だけが違う同名も衝突として扱える
    /// （区別するファイルシステムでも dry-run の予測と一致させるための前提）。
    #[test]
    fn occupancy_names_are_lowercased() {
        let root = temp_dir("occupancy");
        fs::write(root.join("A.PNG"), b"x").unwrap();
        let key = path_key(&root);
        let mut occupancy: Occupancy = BTreeMap::new();
        occupancy.insert(key.clone(), read_names(&root));
        let names = occupancy[&key].as_ref().unwrap();
        assert!(names.contains("a.png"), "{names:?}");
        // 戻した名前も占有へ反映され、同じ親への 2 件目が衝突になる。
        mark_occupied(&mut occupancy, &key, "b.png");
        assert!(occupancy[&key].as_ref().unwrap().contains("b.png"));
        fs::remove_dir_all(root).unwrap();
    }

    /// 相 1 の記録と一致する通常ファイルだけを移動対象にする（FR-MOV-02）。
    #[test]
    fn verify_source_accepts_an_unchanged_regular_file() {
        let root = temp_dir("ok");
        let file = root.join("a.png");
        fs::write(&file, b"abc").unwrap();
        let stamp = FileStamp::from_metadata(&fs::symlink_metadata(&file).unwrap()).unwrap();
        assert!(verify_source(&file, Some(&stamp)).is_ok());
        fs::remove_dir_all(root).unwrap();
    }

    /// 相 1 の判定後にサイズが変わったファイルは戻さない。
    #[test]
    fn verify_source_rejects_a_file_changed_after_the_snapshot() {
        let root = temp_dir("changed");
        let file = root.join("a.png");
        fs::write(&file, b"abc").unwrap();
        let stamp = FileStamp::from_metadata(&fs::symlink_metadata(&file).unwrap()).unwrap();
        fs::write(&file, b"abcdef").unwrap();
        let error = verify_source(&file, Some(&stamp)).unwrap_err();
        assert!(error.contains("変わった"), "{error}");
        fs::remove_dir_all(root).unwrap();
    }

    /// 通常ファイルでなくなった（フォルダに置き換わった）移動元は戻さない。
    #[test]
    fn verify_source_rejects_a_non_regular_file() {
        let root = temp_dir("dir");
        let path = root.join("a.png");
        fs::create_dir_all(&path).unwrap();
        let error = verify_source(&path, None).unwrap_err();
        assert!(error.contains("通常ファイルでない"), "{error}");
        fs::remove_dir_all(root).unwrap();
    }

    /// 消失した移動元は戻さない。
    #[test]
    fn verify_source_rejects_a_missing_file() {
        let root = temp_dir("missing");
        let error = verify_source(&root.join("a.png"), None).unwrap_err();
        assert!(error.contains("属性取得に失敗"), "{error}");
        fs::remove_dir_all(root).unwrap();
    }

    /// 相 1 の記録が無いファイルは戻さない（防御的扱い）。
    #[test]
    fn verify_source_rejects_a_file_without_a_snapshot_stamp() {
        let root = temp_dir("no-stamp");
        let file = root.join("a.png");
        fs::write(&file, b"abc").unwrap();
        let error = verify_source(&file, None).unwrap_err();
        assert!(error.contains("記録されていない"), "{error}");
        fs::remove_dir_all(root).unwrap();
    }
}

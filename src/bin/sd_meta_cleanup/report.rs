//! dry-run の報告（FR-RPT-01〜04、§7.3）。
//!
//! ラベルは §7.2 相 3 の dry-run 仕様に合わせ「予定」を付けて出す。Phase 1 では
//! 実移動・実削除を行わないため、本実行用のラベル（削除済み等）はまだ出さない。

use crate::plan::{Breakdown, Counts, DeleteOutcome, FolderReport, Simulation};
use crate::normalize::Target;

/// 実行の見出し。
pub fn print_header(dry_run: bool) {
    println!("==================================================");
    println!("sd_meta_cleanup {}", env!("CARGO_PKG_VERSION"));
    if dry_run {
        println!("--dry-run: 判定と報告のみを行います（ファイル移動・フォルダ削除はしません）");
    }
    println!("==================================================");
}

/// フォルダ 1 件分の報告（FR-RPT-01・FR-RPT-02）。
pub fn print_folder(report: &FolderReport) {
    println!();
    println!("[フォルダ] {}", report.path.display());
    match (report.category, report.origin) {
        (Some(category), Some(origin)) => println!("  対応付け: {}（{}）", category.label(), origin),
        _ => println!("  対応付け: なし（末尾 _img / _image のみ該当。None のみ戻します）"),
    }

    match report.scanned {
        Some(_) => {
            println!("  集計: {}", counts_line(&report.counts));
            println!(
                "  対象外残留: {}（通常ファイル（その他） {} / ディレクトリ {} / リンク・リパースポイント {}）",
                report.non_target.iter().sum::<usize>(),
                report.non_target[0],
                report.non_target[1],
                report.non_target[2]
            );
        }
        // 直下を読めていないフォルダでは、残留の内訳と同じく 0 件と断定しない（FR-RPT-01 (a)）。
        None => {
            println!("  集計: 走査 不明（相 1 の直下読込に失敗したため判定していません）");
            println!("  対象外残留: 不明");
        }
    }

    if !report.returns.is_empty() {
        let listed: Vec<String> = report
            .returns
            .iter()
            .map(|(name, misplaced)| {
                if *misplaced {
                    format!("{}（誤配置）", name)
                } else {
                    format!("{}（None）", name)
                }
            })
            .collect();
        println!("  戻し予定: {}", listed.join(", "));
    }
    for collision in &report.collisions {
        println!("  衝突予測: {}", collision);
    }
    for error in &report.errors {
        println!("  エラー: {}", error);
    }

    match &report.outcome {
        DeleteOutcome::ReadFailed => {
            println!("  フォルダ: 判定不能のため存続（フォルダ単位エラー）");
            println!("  残留内訳: 不明");
        }
        DeleteOutcome::AbortedInPhase2(reason) => {
            println!("  フォルダ: 存続（相 2 で戻し中止）");
            println!("  残留内訳: {}", breakdown_line(report.breakdown.as_ref()));
            println!("  戻し中止の理由: {}", reason);
        }
        DeleteOutcome::DeletePlanned => println!("  フォルダ: 削除予定"),
        DeleteOutcome::DeletePlannedAlreadyEmpty => {
            println!("  フォルダ: 削除予定（空のため削除。処理対象ファイルなし）");
        }
        DeleteOutcome::KeptByOption => {
            println!("  フォルダ: 存続予定（保持オプション --keep-empty-folders により削除しない）");
            println!("  残留内訳: {}", breakdown_line(report.breakdown.as_ref()));
        }
        DeleteOutcome::KeptResidual => {
            println!("  フォルダ: 存続予定（残留のため削除しない）");
            println!("  残留内訳: {}", breakdown_line(report.breakdown.as_ref()));
        }
    }
}

/// 全体サマリ（FR-RPT-03）。
pub fn print_summary(simulation: &Simulation, targets: &[Target], warnings: &[String]) {
    let total = simulation.folders.len();
    let deleted = simulation
        .folders
        .iter()
        .filter(|folder| {
            matches!(
                folder.outcome,
                DeleteOutcome::DeletePlanned | DeleteOutcome::DeletePlannedAlreadyEmpty
            )
        })
        .count();
    let remained = total - deleted;
    let scanned: usize = simulation
        .folders
        .iter()
        .filter_map(|folder| folder.scanned)
        .sum();
    let unknown_scanned = simulation
        .folders
        .iter()
        .filter(|folder| folder.scanned.is_none())
        .count();
    let returns: usize = simulation
        .folders
        .iter()
        .map(|folder| folder.counts.returns())
        .sum();
    let unmapped: Vec<&Target> = targets
        .iter()
        .filter(|target| target.category.is_none())
        .collect();

    println!();
    println!("--------------------------------------------------");
    println!("[全体サマリ] --dry-run（予定形のラベルで表示します）");
    println!("対象フォルダ数: {}", total);
    println!("対応付けできないフォルダ: {}", unmapped.len());
    for target in &unmapped {
        println!("  - {}（末尾 _img / _image のみ。None のみ戻します）", target.path.display());
    }
    if unknown_scanned == 0 {
        println!("処理ファイル総数: {}", scanned);
    } else {
        println!(
            "処理ファイル総数: {}（相 1 読込失敗の {} フォルダは不明のため含みません）",
            scanned, unknown_scanned
        );
    }
    println!("戻し予定総数: {}", returns);
    println!("削除予定フォルダ数: {}", deleted);
    println!("存続予定フォルダ数: {}", remained);
    if simulation.duplicates > 0 {
        println!("重複入力として除去: {}", simulation.duplicates);
    }
    println!("警告: {}", warnings.len());
    for warning in warnings {
        println!("  - {}", warning);
    }
    println!("--------------------------------------------------");
}

/// FR-CLI-03: 2 の条件は main 側で判定済み。ここでは 1／0 を返す。
pub fn exit_code(simulation: &Simulation) -> i32 {
    let failed = simulation.folders.iter().any(|folder| {
        folder.counts.collision > 0
            || folder.counts.error > 0
            || matches!(
                folder.outcome,
                DeleteOutcome::ReadFailed | DeleteOutcome::AbortedInPhase2(_)
            )
    });
    if failed {
        1
    } else {
        0
    }
}

fn counts_line(counts: &Counts) -> String {
    // §7.3 の検算式: 走査数（対象拡張子ファイル数）＝6 カテゴリの和。
    format!(
        "走査 {} = 残留（正しい仕分け） {} + 残留（判定材料なし） {} + 戻し（None） {} + 戻し（誤配置） {} + 衝突スキップ {} + エラー {}",
        counts.scanned(),
        counts.kept_correct,
        counts.kept_unknown,
        counts.return_none,
        counts.return_misplaced,
        counts.collision,
        counts.error
    )
}

fn breakdown_line(breakdown: Option<&Breakdown>) -> String {
    match breakdown {
        None => "不明".to_string(),
        Some(breakdown) => format!(
            "エントリ総数 {}（通常ファイル（対象拡張子） {} / 通常ファイル（その他） {} / ディレクトリ {} / リンク・リパースポイント {}）／スナップショット時点に無かったエントリ {}",
            breakdown.total,
            breakdown.image_files,
            breakdown.other_files,
            breakdown.dirs,
            breakdown.links,
            breakdown.new_entries
        ),
    }
}

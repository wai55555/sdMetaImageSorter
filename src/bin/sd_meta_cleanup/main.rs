//! sd_meta_cleanup: 誤検知フォルダ整理ツール（sorter の逆操作）。
//!
//! 仕分け済みフォルダを入力として受け取り、sorter v2 と同じ分類で再判定し、
//! 誤検知（分類なし）と誤配置（フォルダと分類の不一致）だけを親フォルダへ戻す。
//!
//! 実装範囲（§11.1 Phase 1〜2）:
//! - 引数処理と入力正規化（FR-TGT 群、FR-MAP-01〜04・06）
//! - 相 1 の判定スナップショット
//! - 相 2（親フォルダへの移動）と相 3（空になったフォルダの削除）（FR-MOV 群）
//! - `--dry-run` は同じ順序・判定で報告だけを行う（FR-CLI-02）

mod args;
mod console;
mod execute;
mod fsx;
mod normalize;
mod plan;
mod report;
mod scan;

use clap::Parser;
use rayon::prelude::*;

fn main() {
    // 日本語のラベルをコードページ 932 のコンソールでも読めるようにする。
    // 終了時に元へ戻すため、終了コードの決定と復元をここへ集約する。
    let previous_code_page = console::use_utf8_output();
    let code = run();
    console::restore(previous_code_page);
    std::process::exit(code);
}

fn run() -> i32 {
    let args = match <args::Args as Parser>::try_parse() {
        Ok(args) => args,
        Err(error) => {
            // --help / --version は 0、引数の誤りは 2（clap の既定に合わせる）。
            let _ = error.print();
            return error.exit_code();
        }
    };

    // FR-MAP-03/04/06: 対応表の構築と検証は処理開始前に行い、違反は終了コード 2。
    let mapping = match args::Mapping::build(&args) {
        Ok(mapping) => mapping,
        Err(message) => {
            eprintln!("[ERROR] {}", message);
            eprintln!(
                "使い方: sd_meta_cleanup [OPTIONS] <FOLDER>...  （--dry-run で判定のみ）"
            );
            return 2;
        }
    };

    let normalized = normalize::normalize_inputs(&args.inputs, &mapping);
    for warning in &normalized.warnings {
        eprintln!("[WARN] {}", warning);
    }
    if normalized.targets.is_empty() {
        // FR-CLI-03: 全入力が無効で対象フォルダ 0 件なら 2（キー待ちもしない）。
        eprintln!("[ERROR] 対象フォルダが 0 件のため処理を開始しません。");
        return 2;
    }

    let targets = normalized.targets;

    // 相 1: 判定（スナップショット）。並列化はこの相に限る（NFR-PERF-02）。
    let snapshots: Vec<Result<scan::Snapshot, String>> = targets
        .par_iter()
        .map(|target| scan::snapshot(&target.path, target.category))
        .collect();

    // 相 2・相 3: dry-run はシミュレーション、本実行は実移動・実削除。
    let mode = if args.dry_run {
        report::Mode::DryRun
    } else {
        report::Mode::Real
    };
    let simulation = if args.dry_run {
        plan::simulate(
            &targets,
            &snapshots,
            args.keep_empty_folders,
            normalized.duplicates,
        )
    } else {
        execute::execute(
            &targets,
            &snapshots,
            args.keep_empty_folders,
            normalized.duplicates,
        )
    };

    report::print_header(mode);
    for &index in &simulation.order {
        report::print_folder(&simulation.folders[index], mode);
    }
    report::print_summary(&simulation, &targets, &normalized.warnings, mode);

    let code = report::exit_code(&simulation);
    // FR-RPT-04: 処理を行った実行（対象 1 件以上）の終了時のみ、端末なら 1 回待つ。
    wait_for_key();
    code
}

/// FR-RPT-04: 標準入力と標準出力の両方が端末の場合にのみ 1 回待つ（ハング防止）。
fn wait_for_key() {
    use std::io::{IsTerminal, Write};
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return;
    }
    println!();
    print!("Enter キーを押すと終了します...");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
}

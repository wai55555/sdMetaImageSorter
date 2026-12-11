use clap::Parser;
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

// §7.1: 分類と移動は共通モジュール（lib クレート）から両バイナリが参照する。
use sd_meta_tools::classifier::{ClassifierSink, TargetType};
use sd_meta_tools::transfer::{transfer_no_replace, Transfer};

const LEGACY_WEBUI_OUTPUT_DIR_NAME: &str = "webui_image";

#[derive(Parser)]
#[command(name = "sd_meta_sorter", version = "3.0.0")]
struct Args {
    #[arg(required = true)]
    inputs: Vec<String>,

    #[arg(short = 'c', long, default_value = "comfyui_img")]
    comfy_dir_name: String,

    #[arg(short = 'w', long, default_value = "webui_img")]
    webui_dir_name: String,

    #[arg(
        short = 'n',
        long = "novelai-dir-name",
        alias = "novelai-dir",
        default_value = "NovelAI_img"
    )]
    novelai_dir_name: String,

    #[arg(short = 's', long = "swarm-dir-name", default_value = "SwarmUI_img")]
    swarm_dir_name: String,

    #[arg(short = 'i', long = "invoke-dir-name", default_value = "InvokeAI_img")]
    invoke_dir_name: String,

    #[arg(long)]
    copy: bool,
}

mod collect;
mod media;
mod report;

use collect::Collector;
use report::{ProcessResult, Report};

fn main() {
    let args = Args::parse();

    // REQ-COL-06: 分類先フォルダ名は処理開始前に検証し、1 ファイルも移動せずに終了コード 2。
    if let Err(message) = validate_output_folder_names(&args) {
        eprintln!("[ERROR] Invalid output folder name: {}", message);
        eprintln!(
            "Usage: sd_meta_sorter <inputs...> [-c <name>] [-w <name>] [-n <name>] [-s <name>] [-i <name>] [--copy]"
        );
        std::process::exit(2);
    }

    println!("Scanning inputs (migrating old output folders first)...");

    let mut collector = Collector::new(&args);
    for input in &args.inputs {
        let path = Path::new(input);
        // REQ-COL-03: 存在しない入力は無言で無視せず、他の入力の処理を継続する。
        if !path.exists() {
            eprintln!("[WARN] Input path does not exist: {}", input);
            collector.input_errors += 1;
            continue;
        }
        collector.collect_input(path);
    }

    let (target_files, duplicates) = collector.finish();
    let total = target_files.len();
    println!("Found {} files. Processing...", total);

    let report = Report {
        input_errors: collector.input_errors,
        collection_errors: collector.collection_errors,
        excluded: collector.excluded,
        duplicates,
        links_followed: collector.links_followed,
        links_skipped: collector.links_skipped,
        ..Report::default()
    };

    let created_dirs = DirectoryCache::default();
    let unavailable_reported: Mutex<HashSet<PathBuf>> = Mutex::new(HashSet::new());
    target_files.par_iter().for_each(|file| {
        match process_media(file, &args, &created_dirs, &unavailable_reported) {
            Ok((result, incomplete)) => report.record(&result, incomplete),
            Err(error) => {
                eprintln!("[ERROR] {:?}: {}", file.real, error);
                report.record_error();
            }
        }
    });

    // §12: 入力ファイル総数 ＝ 5 種の和（デバッグビルドで不変条件を確認する）。
    debug_assert_eq!(report.accounted_files(), total, "result tally must sum to the total");
    report.print(total);
    if report.failed() {
        std::process::exit(1);
    }
}

/// REQ-COL-06: 分類先フォルダ名の開始前検証。
fn validate_output_folder_names(args: &Args) -> Result<(), String> {
    let names = [
        ("comfy", &args.comfy_dir_name),
        ("webui", &args.webui_dir_name),
        ("novelai", &args.novelai_dir_name),
        ("swarm", &args.swarm_dir_name),
        ("invoke", &args.invoke_dir_name),
    ];
    for (label, name) in names {
        if name.is_empty() {
            return Err(format!("{}: must not be empty", label));
        }
        if name == "." || name == ".." {
            return Err(format!("{}: `{}` is not a folder name", label, name));
        }
        if name.contains('/') || name.contains('\\') {
            return Err(format!("{}: must not contain a path separator (`{}`)", label, name));
        }
        if Path::new(name).is_absolute() || name.contains(':') {
            return Err(format!("{}: must be a relative folder name (`{}`)", label, name));
        }
    }
    for (index, (label, name)) in names.iter().enumerate() {
        for (other_label, other_name) in names.iter().skip(index + 1) {
            if name.eq_ignore_ascii_case(other_name) {
                return Err(format!(
                    "{} and {} must be different folder names (`{}`)",
                    label, other_label, name
                ));
            }
        }
    }

    // 派生名（5 分類 × 3 種別 = 15 名）の相互相異と、旧名との衝突を開始前に検証する。
    let derived: Vec<(String, &str, media::MediaKind)> = names
        .iter()
        .flat_map(|(label, base)| {
            media::MediaKind::all()
                .into_iter()
                .map(move |kind| (media::derive_folder_name(base, kind), *label, kind))
        })
        .collect();
    for (index, (name, label, kind)) in derived.iter().enumerate() {
        if name.eq_ignore_ascii_case(LEGACY_WEBUI_OUTPUT_DIR_NAME) {
            return Err(format!(
                "{} ({:?}) derived folder name `{}` collides with the legacy output folder name",
                label, kind, name
            ));
        }
        for (other_name, other_label, other_kind) in derived.iter().skip(index + 1) {
            if name.eq_ignore_ascii_case(other_name) {
                return Err(format!(
                    "derived folder names collide: {} ({:?}) and {} ({:?}) are both `{}`",
                    label, kind, other_label, other_kind, name
                ));
            }
        }
    }
    Ok(())
}

/// 同じ整理先フォルダへの `create_dir_all` を 1 回に集約する。
#[derive(Default)]
struct DirectoryCache {
    created: Mutex<HashSet<PathBuf>>,
}

impl DirectoryCache {
    fn ensure(&self, path: &Path) -> Result<(), String> {
        if self.created.lock().unwrap().contains(path) {
            return Ok(());
        }
        fs::create_dir_all(path).map_err(|e| format!("Create dir failed: {}", e))?;
        self.created.lock().unwrap().insert(path.to_path_buf());
        Ok(())
    }
}

pub(crate) fn legacy_target_name<'a>(name: &str, args: &'a Args) -> Option<&'a str> {
    if name.eq_ignore_ascii_case(LEGACY_WEBUI_OUTPUT_DIR_NAME) {
        Some(&args.webui_dir_name)
    } else {
        None
    }
}

/// 仕分け先フォルダ名（5 分類 × 3 種別 = 15 名）。完全一致（大小不問）で除外判定に使う。
pub(crate) fn output_folder_names(args: &Args) -> Vec<String> {
    base_folder_names(args)
        .into_iter()
        .flat_map(|base| {
            media::MediaKind::all()
                .into_iter()
                .map(move |kind| media::derive_folder_name(base, kind))
        })
        .collect()
}

/// 画像用の 5 名（利用者が指定した既定名／カスタム名）。
pub(crate) fn base_folder_names(args: &Args) -> [&str; 5] {
    [
        &args.comfy_dir_name,
        &args.webui_dir_name,
        &args.novelai_dir_name,
        &args.swarm_dir_name,
        &args.invoke_dir_name,
    ]
}

/// 種別ごとの仕分け先フォルダ名。
pub(crate) fn folder_name_for(args: &Args, target: TargetType, kind: media::MediaKind) -> String {
    let base = match target {
        TargetType::ComfyUI => &args.comfy_dir_name,
        TargetType::WebUI => &args.webui_dir_name,
        TargetType::NovelAI => &args.novelai_dir_name,
        TargetType::SwarmUI => &args.swarm_dir_name,
        TargetType::InvokeAI => &args.invoke_dir_name,
        TargetType::None => return String::new(),
    };
    media::derive_folder_name(base, kind)
}

/// 出力フォルダ名か（15 名のいずれかに完全一致。末尾一致では判定しない）。
pub(crate) fn is_current_output_name(name: &str, args: &Args) -> bool {
    output_folder_names(args)
        .iter()
        .any(|output| output.eq_ignore_ascii_case(name))
}

fn process_media(
    file: &collect::CollectedFile,
    args: &Args,
    created_dirs: &DirectoryCache,
    unavailable_reported: &Mutex<HashSet<PathBuf>>,
) -> Result<(ProcessResult, bool), String> {
    // sorter 本体だけが AV レコードの分類経路を有効化する（cleanup は既定オフのまま）。
    let mut sink = ClassifierSink::with_av();
    // 子プロセス時代の隔離性を、ファイル単位の catch_unwind で代替する。
    let scan_result = catch_unwind(AssertUnwindSafe(|| {
        fast_meta::scan_file(&file.real, &fast_meta::ScanOptions::default(), &mut sink)
    }))
    .map_err(|_| "scan panicked".to_string())?;
    let outcome = scan_result.map_err(|error| error.to_string())?;
    let incomplete = outcome.completion == fast_meta::ScanCompletion::Incomplete;

    // 形式が確定しないファイルは仕分けない（分類が立っていても同じ）。
    let Some(format) = outcome.format else {
        return Ok((ProcessResult::SkippedNoMetadata, false));
    };

    let target = sink.decide().unwrap_or(TargetType::None);
    if target == TargetType::None {
        return Ok((ProcessResult::SkippedNoMetadata, incomplete));
    }

    // 種別は実形式で決める（.avif かつ Mp4 のときだけ画像）。
    let kind = media::kind_of_format(format, &file.real);
    let folder_name = folder_name_for(args, target, kind);

    // 親ディレクトリ取得（リンク経由でも実ファイルの親へ戻す）
    let parent_dir = file.real.parent().ok_or("Cannot get parent dir")?;

    // 親ディレクトリ内にフォルダを作成
    let dest_dir = parent_dir.join(&folder_name);
    if let Err(error) = created_dirs.ensure(&dest_dir) {
        // REQ-TRN-03: 出力フォルダを作成できない場合は「dest 作成不可」として別集計する。
        // 同じ分類先についてのメッセージは 1 回までに抑える。
        let first = unavailable_reported.lock().unwrap().insert(dest_dir.clone());
        if first {
            eprintln!(
                "[WARN] Cannot create destination folder {:?} ({}); those files are left in place",
                dest_dir, error
            );
        }
        return Ok((ProcessResult::DestUnavailable, incomplete));
    }

    let file_name = file.real.file_name().ok_or("Cannot get file name")?;
    let dest_path = dest_dir.join(file_name);
    let result = match transfer_no_replace(&file.real, &dest_path, args.copy)? {
        Transfer::Done => ProcessResult::Sorted(target),
        // REQ-TRN-01: dest 同名衝突は「メタデータ無し」と区別して集計する。
        Transfer::DestinationExists => ProcessResult::DestConflict,
        // REQ-TRN-02: 仕分けは完了したが元ファイルが残った（安全側）。警告として別集計。
        Transfer::SourceRemains(warning) => ProcessResult::SortedWithWarning(target, warning),
    };
    Ok((result, incomplete))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn transfers_never_replace_existing_files() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("sd-sorter-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&dir).unwrap();
        let source = dir.join("source");
        let dest = dir.join("dest");
        fs::write(&source, b"source").unwrap();
        fs::write(&dest, b"existing").unwrap();
        for copy in [true, false] {
            assert_eq!(
                transfer_no_replace(&source, &dest, copy).unwrap(),
                Transfer::DestinationExists
            );
            assert_eq!(fs::read(&source).unwrap(), b"source");
            assert_eq!(fs::read(&dest).unwrap(), b"existing");
        }
        fs::remove_file(&dest).unwrap();
        assert_eq!(
            transfer_no_replace(&source, &dest, true).unwrap(),
            Transfer::Done
        );
        assert_eq!(fs::read(&source).unwrap(), b"source");
        fs::remove_file(&dest).unwrap();
        assert_eq!(
            transfer_no_replace(&source, &dest, false).unwrap(),
            Transfer::Done
        );
        assert!(!source.exists());
        assert_eq!(fs::read(&dest).unwrap(), b"source");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn concurrent_copies_do_not_overwrite() {
        let dir = std::env::temp_dir().join(format!("sd-sorter-race-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let a = dir.join("a");
        let b = dir.join("b");
        let dest = dir.join("dest");
        fs::write(&a, b"first").unwrap();
        fs::write(&b, b"second").unwrap();
        std::thread::scope(|scope| {
            let one = scope.spawn(|| transfer_no_replace(&a, &dest, true).unwrap());
            let two = scope.spawn(|| transfer_no_replace(&b, &dest, true).unwrap());
            let first = one.join().unwrap();
            let second = two.join().unwrap();
            // どちらか一方だけが dest を確保する（既存ファイルは上書きしない）。
            assert_ne!(
                matches!(first, Transfer::DestinationExists),
                matches!(second, Transfer::DestinationExists)
            );
        });
        let result = fs::read(&dest).unwrap();
        assert!(result == b"first" || result == b"second");
        assert!(transfer_no_replace(&dir.join("missing"), &dir.join("other"), true).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    fn default_args() -> Args {
        Args {
            inputs: Vec::new(),
            comfy_dir_name: "comfyui_img".to_string(),
            webui_dir_name: "webui_img".to_string(),
            novelai_dir_name: "NovelAI_img".to_string(),
            swarm_dir_name: "SwarmUI_img".to_string(),
            invoke_dir_name: "InvokeAI_img".to_string(),
            copy: false,
        }
    }

    #[test]
    fn derived_folder_name_collisions_are_rejected() {
        // comfyui の動画名 `x_video` と webui の画像名 `x_video` が衝突する。
        let mut args = default_args();
        args.comfy_dir_name = "x".to_string();
        args.webui_dir_name = "x_video".to_string();
        let error = validate_output_folder_names(&args).unwrap_err();
        assert!(error.contains("collide"), "{error}");

        // 既定名の組み合わせは衝突しない。
        assert!(validate_output_folder_names(&default_args()).is_ok());
    }

    #[test]
    fn legacy_name_collision_is_rejected() {
        // 画像用名が旧名 `webui_image` と一致すると移行対象に吸われるため開始前エラー。
        let mut args = default_args();
        args.comfy_dir_name = "webui_image".to_string();
        let error = validate_output_folder_names(&args).unwrap_err();
        assert!(error.contains("legacy"), "{error}");
    }

    #[test]
    fn collects_images_and_migrates_legacy_directory_in_one_pass() {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "sd-sorter-scan-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("batch")).unwrap();
        fs::create_dir_all(root.join("webui_image")).unwrap();
        fs::create_dir_all(root.join("comfyui_img")).unwrap();
        fs::write(root.join("batch/a.png"), b"a").unwrap();
        fs::write(root.join("batch/note.txt"), b"note").unwrap();
        fs::write(root.join("webui_image/b.png"), b"b").unwrap();
        fs::write(root.join("comfyui_img/c.png"), b"c").unwrap();

        let args = default_args();
        let mut collector = Collector::new(&args);
        collector.collect_input(&root);
        let (files, duplicates) = collector.finish();

        assert_eq!(
            files.iter().map(|file| file.display.clone()).collect::<Vec<_>>(),
            vec![fs::canonicalize(root.join("batch/a.png")).unwrap()]
        );
        assert_eq!(duplicates, 0);
        assert!(!root.join("webui_image").exists());
        assert!(root.join("webui_img/b.png").is_file());
        assert!(root.join("comfyui_img/c.png").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn directory_cache_is_idempotent() {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "sd-sorter-cache-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let cache = DirectoryCache::default();
        cache.ensure(&path).unwrap();
        cache.ensure(&path).unwrap();
        assert!(path.is_dir());
        fs::remove_dir_all(path).unwrap();
    }
}

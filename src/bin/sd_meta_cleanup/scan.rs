//! 相 1（判定スナップショット、§7.2）。
//!
//! 直下のエントリ一覧と各対象ファイルの判定結果を、処理開始時点の状態で確定させる。
//! 分類は sorter 本体と同じ `ClassifierSink` / `decide()` と fast_meta をそのまま使う
//! （§0-2）。ここで分類条件を書き直してはならない。

use std::ffi::OsString;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use sd_meta_tools::classifier::{ClassifierSink, TargetType};
use sd_meta_tools::common::is_supported_image_path;

use crate::args::Category;
use crate::fsx::{metadata_is_reparse, FileStamp};

/// 直下エントリの種別（FR-SCN-03・FR-RPT-01 の 4 種別）。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryKind {
    /// 通常ファイル（対象拡張子）。
    ImageFile,
    /// 通常ファイル（その他）。
    OtherFile,
    /// ディレクトリ（サブフォルダ）。
    Directory,
    /// リンク／リパースポイント（ファイル・フォルダを問わない）。
    Link,
}

/// §5.1 の判定結果（§7.3 の集計カテゴリに対応する）。
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Verdict {
    /// #1 `decide() == None`。親フォルダへ戻す。
    ReturnNone,
    /// #2 対応付けのあるフォルダで分類が一致しない。親フォルダへ戻す。
    ReturnMisplaced,
    /// #3 正しい仕分け。動かさない。
    KeepCorrect,
    /// #4 対応付けできないフォルダの AI 由来ファイル。動かさない。
    KeepUnknown,
    /// 走査エラー／パニック、またはサイズ・更新時刻の取得失敗。
    Error(String),
}

impl Verdict {
    pub fn is_return(&self) -> bool {
        matches!(self, Verdict::ReturnNone | Verdict::ReturnMisplaced)
    }
}

/// 対象拡張子の通常ファイル 1 件。
#[derive(Clone, Debug)]
pub struct FileJudgement {
    /// 戻し先の名前を変えないための元の OS 文字列（`name` は表示用の可逆でない変換）。
    pub file_name: OsString,
    pub name: String,
    pub lower: String,
    pub path: PathBuf,
    /// 相 1 のサイズと更新時刻（FR-MOV-02 の移動直前再検証で使う）。
    pub stamp: Option<FileStamp>,
    pub verdict: Verdict,
}

/// フォルダ 1 件のスナップショット。
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// 直下の全エントリ（名前と種別）。相 3 の残留内訳と衝突予測に使う。
    pub entries: Vec<(String, EntryKind)>,
    /// 対象拡張子の通常ファイル（走査数はこの長さ）。
    pub files: Vec<FileJudgement>,
}

impl Snapshot {
    pub fn entry_names(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|(name, _)| name.to_lowercase())
            .collect()
    }

    pub fn kind_counts(&self) -> [usize; 4] {
        let mut counts = [0usize; 4];
        for (_, kind) in &self.entries {
            counts[*kind as usize] += 1;
        }
        counts
    }
}

/// 直下を読み、各ファイルを判定する。`Err` はフォルダ単位エラー（相 2・相 3 から除外）。
pub fn snapshot(folder: &Path, category: Option<Category>) -> Result<Snapshot, String> {
    let mut snapshot = Snapshot::default();
    let reader =
        fs::read_dir(folder).map_err(|error| format!("直下の読込に失敗: {}", error))?;

    let mut candidates: Vec<(OsString, String, PathBuf, FileStamp)> = Vec::new();
    for entry in reader {
        // §7.2 共通規則: 個別エントリの取得失敗はその読込全体の失敗とみなす。
        let entry = entry.map_err(|error| format!("直下のエントリ取得に失敗: {}", error))?;
        let path = entry.path();
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy().into_owned();
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("属性取得に失敗（{}）: {}", name, error))?;

        // 種別の優先順位: REPARSE_POINT は種別を問わずリンク。残りでディレクトリ／通常ファイルを分ける。
        // 対象拡張子でも通常ファイルでないもの（FIFO・ソケット・デバイス等）は判定対象にしない。
        let kind = if metadata_is_reparse(&metadata) {
            EntryKind::Link
        } else if metadata.is_dir() {
            EntryKind::Directory
        } else if metadata.is_file() && is_supported_image_path(&path) {
            EntryKind::ImageFile
        } else {
            EntryKind::OtherFile
        };
        snapshot.entries.push((name.clone(), kind));

        if kind != EntryKind::ImageFile {
            continue;
        }
        // サイズ・更新時刻が取れないファイルだけをファイル単位エラーにする（フォルダ単位にしない）。
        match FileStamp::from_metadata(&metadata) {
            Ok(stamp) => candidates.push((file_name, name, path, stamp)),
            Err(error) => snapshot.files.push(FileJudgement {
                lower: name.to_lowercase(),
                file_name,
                name,
                path,
                stamp: None,
                verdict: Verdict::Error(format!("サイズ・更新時刻の取得に失敗: {}", error)),
            }),
        }
    }

    // 判定（走査）はこの相だけ並列化してよい（NFR-PERF-02）。`collect` は添字順を保つため、
    // files の並びは候補の積み上げ順のまま決定的になる（表示順は plan 側で名前順に固定する）。
    let judged: Vec<FileJudgement> = candidates
        .into_par_iter()
        .map(|(file_name, name, path, stamp)| {
            let verdict = match decide_file(&path) {
                Err(reason) => Verdict::Error(reason),
                Ok(None) => Verdict::ReturnNone,
                Ok(Some(target)) => match category {
                    Some(expected) if Category::from_target(target) == Some(expected) => {
                        Verdict::KeepCorrect
                    }
                    Some(_) => Verdict::ReturnMisplaced,
                    None => Verdict::KeepUnknown,
                },
            };
            FileJudgement {
                lower: name.to_lowercase(),
                file_name,
                name,
                path,
                stamp: Some(stamp),
                verdict,
            }
        })
        .collect();
    snapshot.files.extend(judged);

    Ok(snapshot)
}

/// 拡張子が `.avif` か（大小文字を区別しない）。
fn is_avif_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.to_string_lossy().eq_ignore_ascii_case("avif"))
}

/// ファイル 1 件の判定。sorter 本体と同じ形（ファイルごとに sink を作り catch_unwind で包む）。
fn decide_file(path: &Path) -> Result<Option<TargetType>, String> {
    // REQ-AVIF-01: `.avif` は sorter と同じく AV 経路で分類する（Mp4 形式の AVIF を
    // 画像として扱うため）。それ以外の拡張子では既定 sink のまま。
    let mut sink = if is_avif_path(path) {
        ClassifierSink::with_av()
    } else {
        ClassifierSink::default()
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        fast_meta::scan_file(path, &fast_meta::ScanOptions::default(), &mut sink)
    }));
    match outcome {
        // パニックしたファイルは判定しない（None を誤検知と混同しない）。
        Err(_) => Err("走査中にパニックしました".to_string()),
        Ok(Err(error)) => Err(error.to_string()),
        // fast_meta v2.3.0 は走査結果（ScanOutcome）を返す。判定には使わない。
        Ok(Ok(_)) => Ok(sink.decide()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "sd-cleanup-scan-{}-{}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &byte in bytes {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb8_8320 } else { 0 };
                }
            }
            !crc
        }
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
        chunk.extend_from_slice(kind);
        chunk.extend_from_slice(data);
        chunk.extend_from_slice(&crc32(&chunk[4..]).to_be_bytes());
        chunk
    }

    fn write_png(path: &Path, metadata: &[Vec<u8>]) {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        png.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
        for chunk in metadata {
            png.extend_from_slice(chunk);
        }
        png.extend_from_slice(&png_chunk(
            b"IDAT",
            &[120, 156, 99, 96, 0, 2, 0, 0, 5, 0, 1],
        ));
        png.extend_from_slice(&png_chunk(b"IEND", &[]));
        fs::write(path, png).unwrap();
    }

    fn text_chunk(keyword: &str, text: &str) -> Vec<u8> {
        let mut data = keyword.as_bytes().to_vec();
        data.push(0);
        data.extend_from_slice(text.as_bytes());
        png_chunk(b"tEXt", &data)
    }

    /// §5.1 の 4 分岐と、種別の優先順位。
    #[test]
    fn classifies_direct_entries_into_the_four_categories() {
        let root = temp_dir("verdicts");
        write_png(
            &root.join("a1111.png"),
            &[text_chunk("parameters", "a cat\nSteps: 20")],
        );
        write_png(
            &root.join("comfy.png"),
            &[text_chunk("workflow", "{}")],
        );
        write_png(
            &root.join("celsys.png"),
            &[text_chunk("Software", "Celsys Studio Tool")],
        );
        fs::write(root.join("note.txt"), b"x").unwrap();
        fs::create_dir_all(root.join("nested.png")).unwrap();

        // webui_img: WebUI 対応。a1111 は正しい、comfy は誤配置、celsys は None。
        let webui = snapshot(&root, Some(Category::WebUI)).unwrap();
        assert_eq!(webui.files.len(), 3);
        let verdict = |name: &str| {
            webui
                .files
                .iter()
                .find(|file| file.name == name)
                .unwrap()
                .verdict
                .clone()
        };
        assert_eq!(verdict("a1111.png"), Verdict::KeepCorrect);
        assert_eq!(verdict("comfy.png"), Verdict::ReturnMisplaced);
        assert_eq!(verdict("celsys.png"), Verdict::ReturnNone);
        // 対象外ファイルと、名前が対象拡張子で終わるフォルダは走査数に入らない。
        assert!(webui
            .entries
            .iter()
            .any(|(name, kind)| name == "note.txt" && *kind == EntryKind::OtherFile));
        assert!(webui
            .entries
            .iter()
            .any(|(name, kind)| name == "nested.png" && *kind == EntryKind::Directory));

        // 対応付けできないフォルダ（photo_img）では AI 由来は残す。
        let unknown = snapshot(&root, None).unwrap();
        let unknown_verdict = |name: &str| {
            unknown
                .files
                .iter()
                .find(|file| file.name == name)
                .unwrap()
                .verdict
                .clone()
        };
        assert_eq!(unknown_verdict("a1111.png"), Verdict::KeepUnknown);
        assert_eq!(unknown_verdict("celsys.png"), Verdict::ReturnNone);

        fs::remove_dir_all(root).unwrap();
    }

    /// 相 1 はサイズと更新時刻を記録する（FR-MOV-02 の再検証で使う）。
    #[test]
    fn snapshot_records_size_and_modified_time() {
        let root = temp_dir("stamp");
        write_png(&root.join("x.png"), &[]);
        let snapshot = snapshot(&root, None).unwrap();
        let stamp = snapshot.files[0].stamp.expect("stamp");
        assert_eq!(stamp.size, fs::metadata(root.join("x.png")).unwrap().len());
        assert!(stamp.modified.is_some());
        assert!(stamp.matches(&fs::metadata(root.join("x.png")).unwrap()));
        fs::remove_dir_all(root).unwrap();
    }

    /// 読めないフォルダはフォルダ単位エラー（相 2・相 3 から除外される）。
    #[test]
    fn unreadable_folder_is_a_folder_level_error() {
        let root = temp_dir("missing");
        let missing = root.join("does-not-exist");
        assert!(snapshot(&missing, None).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    /// 0 バイトのファイルは走査エラーとして集計し、移動しない（NFR-ROB-01・§10.2）。
    /// 走査が `Err` を返したファイルを、None 誤検知として戻してはならない。
    #[test]
    fn empty_file_is_a_scan_error_not_a_false_positive() {
        let root = temp_dir("empty");
        fs::write(root.join("empty.png"), b"").unwrap();
        let snapshot = snapshot(&root, Some(Category::WebUI)).unwrap();
        assert!(
            matches!(snapshot.files[0].verdict, Verdict::Error(_)),
            "{:?}",
            snapshot.files[0].verdict
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// メタデータを持たない AVIF は分類なしとして戻し対象になる。
    #[test]
    fn avif_files_without_metadata_are_returned_as_none() {
        let root = temp_dir("avif");
        fs::write(root.join("x.avif"), b"not really avif").unwrap();
        let snapshot = snapshot(&root, Some(Category::ComfyUI)).unwrap();
        assert_eq!(snapshot.files[0].verdict, Verdict::ReturnNone);
        fs::remove_dir_all(root).unwrap();
    }

    /// AVIF は sorter と同じ AV 経路で分類する（`.avif` 以外は既定 sink のまま）。
    #[test]
    fn avif_uses_the_av_classification_path() {
        // brand=avif の ISOBMFF に ComfyUI の prompt を入れたもの。
        let atom = |kind: &[u8; 4], payload: &[u8]| {
            let mut out = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
            out.extend_from_slice(kind);
            out.extend_from_slice(payload);
            out
        };
        let hdlr = |handler: &[u8; 4]| {
            let mut payload = vec![0u8; 4];
            payload.extend_from_slice(handler);
            payload.extend_from_slice(b"appl");
            payload.extend_from_slice(&[0u8; 9]);
            payload.extend_from_slice(b" ");
            atom(b"hdlr", &payload)
        };
        let mut ftyp_payload = b"avif".to_vec();
        ftyp_payload.extend_from_slice(&0u32.to_be_bytes());
        ftyp_payload.extend_from_slice(b"avif");
        let mut keys_payload = vec![0u8; 4];
        keys_payload.extend_from_slice(&1u32.to_be_bytes());
        let mut entry = vec![0u8; 4];
        entry.extend_from_slice(b"mdta");
        entry.extend_from_slice(b"prompt");
        let size = entry.len() as u32;
        entry[0..4].copy_from_slice(&size.to_be_bytes());
        keys_payload.extend_from_slice(&entry);
        let mut data_payload = 1u32.to_be_bytes().to_vec();
        data_payload.extend_from_slice(&[0u8; 4]);
        data_payload.extend_from_slice(br#"{"1":{"class_type":"KSampler"}}"#);
        let mut ilst_payload = atom(&1u32.to_be_bytes(), &atom(b"data", &data_payload));
        ilst_payload.truncate(ilst_payload.len());
        let mut meta_payload = vec![0u8; 4];
        meta_payload.extend_from_slice(&hdlr(b"mdta"));
        meta_payload.extend_from_slice(&atom(b"keys", &keys_payload));
        meta_payload.extend_from_slice(&atom(b"ilst", &ilst_payload));
        let mut moov_payload = hdlr(b"mdir");
        moov_payload.extend_from_slice(&atom(b"meta", &meta_payload));
        let mut file = atom(b"ftyp", &ftyp_payload);
        file.extend_from_slice(&atom(b"moov", &moov_payload));

        let root = temp_dir("avif-classify");
        fs::write(root.join("comfy.avif"), &file).unwrap();
        let snapshot = snapshot(&root, Some(Category::ComfyUI)).unwrap();
        assert_eq!(snapshot.files[0].verdict, Verdict::KeepCorrect);
        fs::remove_dir_all(root).unwrap();
    }

    /// 対象拡張子でも通常ファイルでないエントリは走査しない（FR-SCN-03・NFR-ROB-01）。
    /// FIFO は読み取りで止まり得るため、判定対象に入れず「対象外残留」として数える。
    #[cfg(unix)]
    #[test]
    fn non_regular_files_are_not_scanned() {
        let root = temp_dir("fifo");
        let fifo = root.join("pipe.png");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("run mkfifo");
        assert!(status.success(), "mkfifo failed");
        let snapshot = snapshot(&root, Some(Category::WebUI)).unwrap();
        assert!(snapshot.files.is_empty(), "FIFO must not be scanned");
        assert!(snapshot
            .entries
            .iter()
            .any(|(name, kind)| name == "pipe.png" && *kind == EntryKind::OtherFile));
        fs::remove_dir_all(root).unwrap();
    }
}

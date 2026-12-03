//! sd_meta_cleanup の本実行（相 2 の移動と相 3 のフォルダ削除）の統合テスト（§10.2）。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "sd-cleanup-exec-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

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

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = Vec::new();
    chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(data);
    chunk.extend_from_slice(&crc32(&chunk[4..]).to_be_bytes());
    chunk
}

fn text_chunk(keyword: &str, text: &str) -> Vec<u8> {
    let mut data = keyword.as_bytes().to_vec();
    data.push(0);
    data.extend_from_slice(text.as_bytes());
    png_chunk(b"tEXt", &data)
}

fn png_bytes(metadata: &[Vec<u8>]) -> Vec<u8> {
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
    png
}

fn write_png(directory: &Path, name: &str, metadata: &[Vec<u8>]) {
    fs::create_dir_all(directory).unwrap();
    fs::write(directory.join(name), png_bytes(metadata)).unwrap();
}

/// N-02: Celsys の Software だけを持つ PNG（誤検知）。
fn write_celsys(directory: &Path, name: &str) {
    write_png(
        directory,
        name,
        &[text_chunk("Software", "Celsys Studio Tool")],
    );
}

/// P-01: A1111 の parameters（正例）。
fn write_a1111(directory: &Path, name: &str) {
    write_png(
        directory,
        name,
        &[text_chunk("parameters", "a cat\nNegative steps 20")],
    );
}

fn run(paths: &[&Path], extra: &[&str]) -> std::process::Output {
    let mut args: Vec<String> = paths
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    args.extend(extra.iter().map(|value| value.to_string()));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    Command::new(env!("CARGO_BIN_EXE_sd_meta_cleanup"))
        .args(refs)
        .output()
        .expect("run sd_meta_cleanup")
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn exit_code(output: &std::process::Output) -> i32 {
    output.status.code().unwrap_or(-1)
}

/// ファイル・フォルダの配置（名前・種別・バイト長・内容）を記録する。
fn tree(root: &Path) -> Vec<String> {
    let mut entries = Vec::new();
    fn walk(directory: &Path, prefix: &str, entries: &mut Vec<String>) {
        let mut children: Vec<_> = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap())
            .collect();
        children.sort_by_key(|entry| entry.file_name());
        for entry in children {
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative = format!("{}{}", prefix, name);
            if entry.file_type().unwrap().is_dir() {
                entries.push(format!("dir|{}", relative));
                walk(&entry.path(), &format!("{}/", relative), entries);
            } else {
                let bytes = fs::read(entry.path()).unwrap();
                entries.push(format!("file|{}|{}", relative, crc32(&bytes)));
            }
        }
    }
    walk(root, "", &mut entries);
    entries
}

/// 全件戻ったフォルダは削除され、ファイルは親へ移る（FR-MOV-01・FR-MOV-04）。
#[test]
fn a_folder_whose_files_all_return_is_deleted() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_celsys(&webui, "celsys.png");

    let output = run(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(out.contains("本実行: 誤検知を親フォルダへ戻し"), "{out}");
    assert!(out.contains("戻し済み: celsys.png（None）"), "{out}");
    assert!(out.contains("フォルダ: 削除済み"), "{out}");
    assert!(out.contains("戻し総数: 1"), "{out}");
    assert!(out.contains("削除フォルダ数: 1"), "{out}");
    assert!(out.contains("残ったフォルダ数: 0"), "{out}");

    assert!(dir.path.join("celsys.png").is_file(), "file must move to parent");
    assert!(!webui.exists(), "empty folder must be removed");
}

/// FR-MOV-02: 親に同名があると上書きせず、元ファイルを残して衝突スキップにする。
#[test]
fn a_collision_never_overwrites_and_keeps_the_file_in_place() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_celsys(&webui, "a.png");
    // 大小文字だけが違う同名を親に置く。
    fs::write(dir.path.join("A.PNG"), b"existing-content").unwrap();

    let output = run(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 1, "{out}{}", stderr(&output));
    assert!(
        out.contains("衝突スキップ: a.png（戻し先に同名のエントリがあるため残します）"),
        "{out}"
    );
    assert!(!out.contains("戻し済み: a.png"), "{out}");
    assert!(out.contains("フォルダ: 存続（残留のため削除しない）"), "{out}");
    assert!(out.contains("削除フォルダ数: 0"), "{out}");

    assert_eq!(
        fs::read(dir.path.join("A.PNG")).unwrap(),
        b"existing-content",
        "the existing file must not be overwritten"
    );
    assert!(webui.join("a.png").is_file(), "collided file stays");
}

/// 残留（正しい仕分け）があるフォルダは削除されない。
#[test]
fn a_folder_with_a_correct_file_is_kept() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_a1111(&webui, "keep.png");

    let output = run(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(out.contains("フォルダ: 存続（残留のため削除しない）"), "{out}");
    assert!(webui.join("keep.png").is_file());
}

/// 対象外ファイルやサブフォルダが残るフォルダも削除されない（FR-SCN-01〜03）。
#[test]
fn a_folder_with_non_target_entries_is_kept() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_celsys(&webui, "celsys.png");
    fs::write(webui.join("note.txt"), b"note").unwrap();
    fs::create_dir_all(webui.join("nested.png")).unwrap();

    let output = run(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    // 誤検知だけが戻り、対象外はその場に残る。
    assert!(dir.path.join("celsys.png").is_file());
    assert!(webui.join("note.txt").is_file());
    assert!(webui.join("nested.png").is_dir());
    assert!(out.contains("フォルダ: 存続（残留のため削除しない）"), "{out}");
    assert!(
        out.contains("エントリ総数 2（通常ファイル（対象拡張子） 0 / 通常ファイル（その他） 1 / ディレクトリ 1 / リンク・リパースポイント 0）"),
        "{out}"
    );
}

/// FR-MOV-05: 処理前から空だったフォルダは区別して報告し、削除する。
#[test]
fn a_folder_that_was_already_empty_is_deleted_and_reported() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    fs::create_dir_all(&webui).unwrap();

    let output = run(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(
        out.contains("フォルダ: 削除済み（空のため削除。処理対象ファイルなし）"),
        "{out}"
    );
    assert!(!webui.exists());
}

/// FR-MOV-07: 保持オプションを指定すると、空になっても削除しない。
#[test]
fn keep_empty_folders_leaves_the_folder_in_place() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_celsys(&webui, "celsys.png");

    let output = run(&[&webui], &["--keep-empty-folders"]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(
        out.contains("フォルダ: 存続（保持オプション --keep-empty-folders により削除しない）"),
        "{out}"
    );
    assert!(dir.path.join("celsys.png").is_file());
    assert!(webui.is_dir(), "the folder must be kept");
    assert!(out.contains("削除フォルダ数: 0"), "{out}");
}

/// §10.2 入れ子入力: 子の負例は中間フォルダで止まり、祖父フォルダへは行かない。
#[test]
fn nested_inputs_move_files_up_only_one_level() {
    let dir = TempDir::new();
    let batch = dir.path.join("batch_img");
    let sub = batch.join("sub_img");
    write_celsys(&sub, "inner.png");
    write_celsys(&batch, "outer.png");

    let output = run(&[&batch, &sub], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));

    // 子の負例は中間フォルダ（batch_img）へ。祖父（root）へは行かない。
    assert!(batch.join("inner.png").is_file(), "{out}");
    assert!(!dir.path.join("inner.png").exists(), "must not cascade");
    assert!(dir.path.join("outer.png").is_file());
    assert!(!sub.exists(), "the empty child folder is removed");
    assert!(batch.is_dir(), "the parent keeps the returned file");
    assert!(out.contains("削除フォルダ数: 1"), "{out}");
    assert!(out.contains("残ったフォルダ数: 1"), "{out}");
}

/// 同一親・同名の 2 フォルダ: 先に処理された側だけが戻り、2 件目は衝突スキップ。
#[test]
fn the_second_folder_with_the_same_name_collides() {
    let dir = TempDir::new();
    let comfy = dir.path.join("comfyui_img");
    let webui = dir.path.join("webui_img");
    write_a1111(&comfy, "same.png");
    write_celsys(&webui, "same.png");
    let first_bytes = fs::read(comfy.join("same.png")).unwrap();

    let output = run(&[&webui, &comfy], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 1, "{out}{}", stderr(&output));
    // パス昇順で comfyui_img が先（誤配置として戻る）。
    assert_eq!(fs::read(dir.path.join("same.png")).unwrap(), first_bytes);
    assert!(webui.join("same.png").is_file(), "the loser stays");
    assert!(!comfy.exists());
    assert!(out.contains("衝突スキップ: same.png"), "{out}");
}

/// 親子とも空になる入れ子入力 → 両方削除される。
#[test]
fn nested_inputs_that_both_become_empty_are_both_deleted() {
    let dir = TempDir::new();
    let parent = dir.path.join("parent_img");
    let child = parent.join("child_img");
    fs::create_dir_all(&child).unwrap();

    let output = run(&[&parent, &child], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(!child.exists());
    assert!(!parent.exists());
    assert!(out.contains("削除フォルダ数: 2"), "{out}");
}

/// §6.2 注記: AVIF は None として親フォルダへ戻る。
#[test]
fn avif_is_returned_to_the_parent() {
    let dir = TempDir::new();
    let comfy = dir.path.join("comfyui_img");
    fs::create_dir_all(&comfy).unwrap();
    fs::write(comfy.join("photo.avif"), b"not really avif").unwrap();

    let output = run(&[&comfy], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(dir.path.join("photo.avif").is_file());
    assert!(!comfy.exists());
}

/// 走査できないファイルはエラーとして残り、フォルダも削除されない（NFR-ROB-01）。
#[test]
fn an_unreadable_file_stays_and_is_counted_as_an_error() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    fs::create_dir_all(&webui).unwrap();
    fs::write(webui.join("empty.png"), b"").unwrap();
    write_a1111(&webui, "a1111.png");

    let output = run(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 1, "{out}{}", stderr(&output));
    assert!(webui.join("empty.png").is_file());
    assert!(out.contains("エラー: empty.png（"), "{out}");
    assert!(out.contains("フォルダ: 存続（残留のため削除しない）"), "{out}");
}

/// FR-CLI-02: 同じ状態から開始した dry-run と本実行で、判定・衝突予測・削除予定が一致する。
#[test]
fn dry_run_predictions_match_the_real_run() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    let photo = dir.path.join("photo_img");
    let swarm = dir.path.join("swarmui_img");
    // webui_img: 衝突する誤検知 + 正しい仕分け → 存続（衝突 1 件）。
    write_celsys(&webui, "returns.png");
    write_a1111(&webui, "keep.png");
    // photo_img: 対応付けなし → None だけ戻り、AI 由来は残る → 存続。
    write_celsys(&photo, "unknown_returns.png");
    write_a1111(&photo, "unknown_stays.png");
    // swarmui_img: 全件戻る → 削除。
    write_celsys(&swarm, "only.png");
    // 衝突を 1 件作る。
    fs::write(dir.path.join("returns.png"), b"existing").unwrap();

    let before = tree(&dir.path);
    let dry = run(&[&webui, &photo, &swarm], &["--dry-run"]);
    let dry_out = stdout(&dry);
    assert_eq!(exit_code(&dry), 1, "{dry_out}{}", stderr(&dry));
    // dry-run は何も変えない。
    assert_eq!(before, tree(&dir.path), "dry-run must not change anything");
    assert!(dry_out.contains("戻し予定総数: 2"), "{dry_out}");
    assert!(dry_out.contains("削除予定フォルダ数: 1"), "{dry_out}");
    assert!(dry_out.contains("存続予定フォルダ数: 2"), "{dry_out}");
    assert!(dry_out.contains("衝突予測: returns.png"), "{dry_out}");

    let real = run(&[&webui, &photo, &swarm], &[]);
    let real_out = stdout(&real);
    assert_eq!(exit_code(&real), 1, "{real_out}{}", stderr(&real));
    // 予測と本実行の件数が一致する。
    assert!(real_out.contains("戻し総数: 2"), "{real_out}");
    assert!(real_out.contains("削除フォルダ数: 1"), "{real_out}");
    assert!(real_out.contains("残ったフォルダ数: 2"), "{real_out}");
    assert!(real_out.contains("衝突スキップ: returns.png"), "{real_out}");
    // 実際の配置も予測どおり。
    assert!(dir.path.join("unknown_returns.png").is_file());
    assert!(dir.path.join("only.png").is_file());
    assert!(!swarm.exists(), "the all-returned folder is removed");
    assert!(photo.join("unknown_stays.png").is_file());
    assert!(webui.join("returns.png").is_file());
    assert!(webui.join("keep.png").is_file());
    assert_eq!(fs::read(dir.path.join("returns.png")).unwrap(), b"existing");
}

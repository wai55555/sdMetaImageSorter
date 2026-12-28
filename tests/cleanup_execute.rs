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
        // pid 再利用時の残留を混入させないため、必ず事前に掃除してから作る。
        let _ = fs::remove_dir_all(&path);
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

/// Windows でジャンクションを作る（管理者権限は不要）。作れない環境では false。
#[cfg(windows)]
fn make_junction(link: &Path, target: &Path) -> bool {
    Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// Windows でフォルダ直下の列挙を拒否（icacls (RD)）する。設定できない環境では false。
#[cfg(windows)]
fn deny_listing(path: &Path) -> bool {
    let user = std::env::var("USERNAME").unwrap_or_default();
    Command::new("icacls")
        .arg(path)
        .args(["/deny", &format!("{}:(RD)", user)])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

#[cfg(windows)]
fn allow_listing(path: &Path) {
    let user = std::env::var("USERNAME").unwrap_or_default();
    let _ = Command::new("icacls")
        .arg(path)
        .args(["/remove:d", &user])
        .output();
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
    // 処理前から空のフォルダも、同じ指定でどう扱われたかが分かるようにする。
    let was_empty = dir.path.join("empty_img");
    fs::create_dir_all(&was_empty).unwrap();

    let output = run(&[&webui, &was_empty], &["--keep-empty-folders"]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(
        out.contains("フォルダ: 存続（保持オプション --keep-empty-folders により削除しない）"),
        "{out}"
    );
    assert!(
        out.contains("フォルダ: 存続（保持オプション --keep-empty-folders により削除しない。処理前から空）"),
        "{out}"
    );
    assert!(was_empty.is_dir());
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
    // 対応付けなしのフォルダで、親の同名（大小文字だけが違う）と衝突する誤検知。
    write_celsys(&photo, "case.png");
    // 衝突を 2 件作る（完全一致 1 件・大小文字違い 1 件）。
    fs::write(dir.path.join("returns.png"), b"existing").unwrap();
    fs::write(dir.path.join("case.PNG"), b"existing").unwrap();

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
    // 大小文字だけが違う同名も衝突として予測する。
    assert!(dry_out.contains("衝突予測: case.png"), "{dry_out}");

    let real = run(&[&webui, &photo, &swarm], &[]);
    let real_out = stdout(&real);
    assert_eq!(exit_code(&real), 1, "{real_out}{}", stderr(&real));
    // 予測と本実行の件数が一致する。
    assert!(real_out.contains("戻し総数: 2"), "{real_out}");
    assert!(real_out.contains("削除フォルダ数: 1"), "{real_out}");
    assert!(real_out.contains("残ったフォルダ数: 2"), "{real_out}");
    assert!(real_out.contains("衝突スキップ: returns.png"), "{real_out}");
    assert!(real_out.contains("衝突スキップ: case.png"), "{real_out}");
    // 大小文字違いの衝突では移動しておらず、親に同名の別ファイルも増えていない。
    assert!(photo.join("case.png").is_file());
    assert_eq!(fs::read(dir.path.join("case.PNG")).unwrap(), b"existing");
    // 実際の配置も予測どおり。
    assert!(dir.path.join("unknown_returns.png").is_file());
    assert!(dir.path.join("only.png").is_file());
    assert!(!swarm.exists(), "the all-returned folder is removed");
    assert!(photo.join("unknown_stays.png").is_file());
    assert!(webui.join("returns.png").is_file());
    assert!(webui.join("keep.png").is_file());
    assert_eq!(fs::read(dir.path.join("returns.png")).unwrap(), b"existing");
}

/// §10.2 入れ子の同名ケース: 子の戻し対象は衝突し、親自身の戻し対象は祖父へ戻る。
#[test]
fn nested_folders_with_the_same_name_collide_in_the_child() {
    let dir = TempDir::new();
    let parent = dir.path.join("parent_img");
    let child = parent.join("child_img");
    write_celsys(&parent, "same.png");
    write_celsys(&child, "same.png");

    let output = run(&[&parent, &child], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 1, "{out}{}", stderr(&output));
    // 子は親に同名があるため戻せない。
    assert!(out.contains("衝突スキップ: same.png"), "{out}");
    assert!(child.join("same.png").is_file());
    // 親自身の分は祖父へ戻る。
    assert!(dir.path.join("same.png").is_file());
    assert!(!parent.join("same.png").exists());
    assert!(out.contains("削除フォルダ数: 0"), "{out}");
}

/// FR-RPT-01 (a): 相 1 で直下が読めないフォルダは、判定不能として存続し内訳は不明。
#[cfg(windows)]
#[test]
fn an_unreadable_folder_is_reported_as_not_judgeable() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_celsys(&webui, "a.png");
    if !deny_listing(&webui) {
        eprintln!("skipped: cannot deny list permission on this environment");
        return;
    }
    let dry = run(&[&webui], &["--dry-run"]);
    let real = run(&[&webui], &[]);
    allow_listing(&webui);

    for (label, output) in [("dry-run", &dry), ("real", &real)] {
        let out = stdout(output);
        assert_eq!(exit_code(output), 1, "{label}: {out}{}", stderr(output));
        assert!(
            out.contains("フォルダ: 判定不能のため存続（フォルダ単位エラー）"),
            "{label}: {out}"
        );
        assert!(out.contains("残留内訳: 不明"), "{label}: {out}");
        assert!(out.contains("対象外残留: 不明"), "{label}: {out}");
        assert!(out.contains("走査 不明"), "{label}: {out}");
    }
    // 読めなかったフォルダは削除しない。
    assert!(webui.is_dir());
    assert!(webui.join("a.png").is_file());
}

/// FR-RPT-01 (b): 戻し先が読めないフォルダでも、子からの戻入は残留内訳に含める。
#[cfg(windows)]
#[test]
fn a_folder_whose_parent_is_unreadable_counts_returns_from_its_child() {
    let dir = TempDir::new();
    let denied = dir.path.join("denied_dir");
    let parent = denied.join("parent_img");
    let child = parent.join("child_img");
    write_celsys(&parent, "own.png");
    write_celsys(&child, "inner.png");
    if !deny_listing(&denied) {
        eprintln!("skipped: cannot deny list permission on this environment");
        return;
    }
    let output = run(&[&parent, &child], &[]);
    allow_listing(&denied);

    let out = stdout(&output);
    assert_eq!(exit_code(&output), 1, "{out}{}", stderr(&output));
    // 親の戻しは中止され、自分の負例はエラーとして残る。
    assert!(out.contains("フォルダ: 存続（相 2 で戻し中止）"), "{out}");
    // 子からの戻入は成功し、子は削除される。
    assert!(parent.join("inner.png").is_file(), "{out}");
    assert!(!child.exists(), "{out}");
    // 内訳は スナップショット（own.png + child_img）− 子の削除 ＋ 戻入（inner.png）。
    assert!(
        out.contains("エントリ総数 2（通常ファイル（対象拡張子） 2 / 通常ファイル（その他） 0 / ディレクトリ 0 / リンク・リパースポイント 0）／スナップショット時点に無かったエントリ 1"),
        "{out}"
    );
}

/// FR-MOV-02: 戻し先への作成後に元ファイルを削除できなかった場合はエラーとして残し、
/// 戻し先に複製が残っている旨を個別行で報告する（上書きや消失は起こさない）。
#[cfg(windows)]
#[test]
fn a_source_that_cannot_be_removed_is_reported_as_an_error() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_celsys(&webui, "a.png");
    let source = webui.join("a.png");
    let user = std::env::var("USERNAME").unwrap_or_default();
    let denied = Command::new("icacls")
        .arg(&source)
        .args(["/deny", &format!("{}:(DE)", user)])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    if !denied {
        eprintln!("skipped: cannot deny delete permission on this environment");
        return;
    }
    let output = run(&[&webui], &[]);
    let _ = Command::new("icacls")
        .arg(&source)
        .args(["/remove:d", &user])
        .output();

    let out = stdout(&output);
    assert_eq!(exit_code(&output), 1, "{out}{}", stderr(&output));
    assert!(out.contains("エラー: a.png（戻し先への作成は完了したが元ファイルを削除できません"), "{out}");
    // 戻し先にも複製が残り、元もフォルダ内に残る（消失しない）。
    assert!(dir.path.join("a.png").is_file());
    assert!(source.is_file());
    assert!(out.contains("フォルダ: 存続（残留のため削除しない）"), "{out}");
}

/// 復元したファイルの名前は元のまま（表示用の変換で別名にならない）。
#[test]
fn returned_files_keep_their_original_name() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_celsys(&webui, "日本語のファイル名.png");
    write_celsys(&webui, "with space & symbol.png");

    let output = run(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(dir.path.join("日本語のファイル名.png").is_file());
    assert!(dir.path.join("with space & symbol.png").is_file());
}

/// 有効な Unicode でないファイル名でも、元の名前のまま戻す（置換文字の別名を作らない）。
#[cfg(windows)]
#[test]
fn returned_files_keep_names_that_are_not_valid_unicode() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    fs::create_dir_all(&webui).unwrap();
    // 対にならない下位サロゲートを含む UTF-16 名（Rust の `str` では表現できない）。
    let mut wide: Vec<u16> = "broken".encode_utf16().collect();
    wide.push(0xD800);
    wide.extend(".png".encode_utf16());
    let name = OsString::from_wide(&wide);
    if fs::write(webui.join(&name), b"x").is_err() {
        eprintln!("skipped: file system rejects a name that is not valid Unicode");
        return;
    }

    let output = run(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(dir.path.join(&name).exists(), "the original name must be kept");
    let replaced = dir.path.join(format!("broken{}.png", '\u{FFFD}'));
    assert!(!replaced.exists(), "must not rename to the lossy name");
}

/// FR-TGT-06: ジャンクションのフォルダは処理せず警告し、中身にも削除にも触れない。
#[cfg(windows)]
#[test]
fn a_junction_input_is_warned_about_and_left_alone() {
    let dir = TempDir::new();
    let real = dir.path.join("real_img");
    write_celsys(&real, "a.png");
    let link = dir.path.join("link_img");
    if !make_junction(&link, &real) {
        eprintln!("skipped: cannot create a junction on this environment");
        return;
    }

    let output = run(&[&link], &[]);
    let out = stdout(&output);
    // 処理対象が 0 件になるため実行せず終了コード 2（キー待ちもしない）。
    assert_eq!(exit_code(&output), 2, "{out}{}", stderr(&output));
    assert!(
        stderr(&output).contains("リンク／ジャンクションのため処理しません"),
        "{}",
        stderr(&output)
    );
    assert!(real.join("a.png").is_file(), "the target content must stay");
    assert!(!dir.path.join("a.png").exists());
    // ジャンクション自体が残っていること（同名の通常フォルダに置き換わっていないこと）。
    assert!(is_junction(&link), "the junction itself must not be removed");
}

/// 戻し先（親）がジャンクションの場合は戻しを中止し、dry-run と本実行で一致する。
#[cfg(windows)]
#[test]
fn a_folder_under_a_junction_parent_aborts_in_both_modes() {
    let dir = TempDir::new();
    let real = dir.path.join("real_dir");
    let folder = real.join("parent_img");
    write_celsys(&folder, "a.png");
    let link = dir.path.join("link_dir");
    if !make_junction(&link, &real) {
        eprintln!("skipped: cannot create a junction on this environment");
        return;
    }
    let target = link.join("parent_img");

    let dry = run(&[&target], &["--dry-run"]);
    let real_run = run(&[&target], &[]);
    for (label, output) in [("dry-run", &dry), ("real", &real_run)] {
        let out = stdout(output);
        assert_eq!(exit_code(output), 1, "{label}: {out}{}", stderr(output));
        assert!(
            out.contains("フォルダ: 存続（相 2 で戻し中止）"),
            "{label}: {out}"
        );
        assert!(
            out.contains("戻し先がリンク／リパースポイント"),
            "{label}: {out}"
        );
    }
    // 表示行の集合が両モードで一致する（「予定」と「済み」の語だけを吸収して比較する）。
    assert_eq!(
        normalize_mode_words(&stdout(&dry)),
        normalize_mode_words(&stdout(&real_run)),
        "dry-run and the real run must report the same lines"
    );
    // 戻していない・削除していない。ジャンクション親も残っている。
    assert!(folder.join("a.png").is_file());
    assert!(!real.join("a.png").exists());
    assert!(folder.is_dir());
    assert!(is_junction(&link), "the junction parent must stay a junction");
}

/// 非 Windows ではジャンクションのテストが対象外であることを、テスト一覧で分かるようにする。
#[cfg(not(windows))]
#[test]
fn junction_coverage_is_out_of_scope_outside_windows() {}

/// パスがジャンクション（リパースポイント）のままかを属性で確認する。
#[cfg(windows)]
fn is_junction(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    fs::symlink_metadata(path)
        .map(|metadata| metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
        .unwrap_or(false)
}

/// dry-run と本実行で異なる語（「予定」と「済み」）を吸収し、他の表示行を比較できる形にする。
#[cfg(windows)]
fn normalize_mode_words(out: &str) -> String {
    let mut normalized = out.to_string();
    for (from, to) in [
        (
            "--dry-run: 判定と報告のみを行います（ファイル移動・フォルダ削除はしません）",
            "本実行: 誤検知を親フォルダへ戻し、空になったフォルダを削除します",
        ),
        (
            "[全体サマリ] --dry-run（予定形のラベルで表示します）",
            "[全体サマリ]",
        ),
        ("戻し予定総数", "戻し予定総数"),
        ("戻し総数", "戻し予定総数"),
        ("削除フォルダ数", "削除予定フォルダ数"),
        ("残ったフォルダ数", "存続予定フォルダ数"),
        ("戻し済み:", "戻し予定:"),
        ("衝突スキップ:", "衝突予測:"),
        ("フォルダ: 削除済み", "フォルダ: 削除予定"),
        ("フォルダ: 存続（", "フォルダ: 存続予定（"),
    ] {
        normalized = normalized.replace(from, to);
    }
    normalized
}

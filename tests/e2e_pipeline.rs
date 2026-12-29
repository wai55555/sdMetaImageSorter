//! E2E 導線テスト（1 本）: 混在フィクスチャツリーの仕分け → 消失・複製なしの検証 → 2 回目実行の冪等性。
//!
//! 既存の統合テストは単一フォルダ・単一観点の確認が中心のため、ここでは
//! 「サブフォルダを含む混在ツリーを実バイナリへ渡し、ツリー全体の配置と内容の保存を
//! 確認したうえで、再実行しても配置スナップショットが一切変わらないこと」を 1 本で固定する。

mod common;

use common::{
    itxt_chunk, jpeg_com, jpeg_with_exif_ifd, png_bytes, text_chunk, write_png, TempDir,
    NOVELAI_SETTINGS_JSON,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

const A1111_COMFY_VERSION: &str =
    "a cat\nNegative prompt: blur\nSteps: 20, Sampler: euler, Version: ComfyUI";

fn run(dir: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_sd_meta_sorter"))
        .arg(dir)
        .output()
        .expect("run sd_meta_sorter")
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// ツリー全体の配置スナップショットの 1 要素。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    /// ディレクトリ（空ディレクトリも記録し、出力フォルダの量産・空フォルダ生成を検出する）。
    Dir,
    /// ファイル（内容の CRC32）。
    File(u32),
}

/// ツリー全体の配置スナップショット（相対パスを `/` 区切りに正規化 → 種別と内容）。
fn snapshot(root: &Path) -> BTreeMap<String, Entry> {
    fn walk(directory: &Path, prefix: &str, entries: &mut BTreeMap<String, Entry>) {
        let mut children: Vec<_> = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap())
            .collect();
        children.sort_by_key(|entry| entry.file_name());
        for entry in children {
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative = if prefix.is_empty() {
                name
            } else {
                format!("{}/{}", prefix, name)
            };
            if entry.file_type().unwrap().is_dir() {
                entries.insert(relative.clone(), Entry::Dir);
                walk(&entry.path(), &relative, entries);
            } else {
                let bytes = fs::read(entry.path()).unwrap();
                entries.insert(relative, Entry::File(common::crc32(&bytes)));
            }
        }
    }
    let mut entries = BTreeMap::new();
    walk(root, "", &mut entries);
    entries
}

/// スナップショット内のファイル数。
fn file_count(entries: &BTreeMap<String, Entry>) -> usize {
    entries
        .values()
        .filter(|entry| matches!(entry, Entry::File(_)))
        .count()
}

/// スナップショット内のファイル内容ハッシュ（昇順）。
fn file_hashes(entries: &BTreeMap<String, Entry>) -> Vec<u32> {
    let mut hashes: Vec<u32> = entries
        .values()
        .filter_map(|entry| match entry {
            Entry::File(hash) => Some(*hash),
            Entry::Dir => None,
        })
        .collect();
    hashes.sort_unstable();
    hashes
}

/// 最小のメタデータ無し JPEG。
fn jpeg_plain() -> Vec<u8> {
    b"\xff\xd8\xff\xda".to_vec()
}

/// 混在ツリー（サブフォルダ含む）を仕分け、消失・複製なしで配置が確定し、
/// 2 回目の実行で配置スナップショットが完全に一致する（冪等）ことを確認する。
#[test]
fn e2e_mixed_tree_sorts_preserves_files_and_is_idempotent() {
    let dir = TempDir::with_tag("e2e");
    let root = &dir.path;

    // ---- 混在フィクスチャツリーを作る（PNG / JPEG、複数担体、負例含む）----
    // gallery_a: 正例 4 分類（A1111 / ComfyUI / NovelAI / SwarmUI を PNG tEXt で）＋ 対象外ファイル
    // ＋ 別サブフォルダと同名のファイル（basename キーで重複排除されないことの確認）。
    let gallery_a = root.join("gallery_a");
    write_png(
        &gallery_a,
        "a1111.png",
        &[text_chunk("parameters", "a cat\nNegative prompt: blur\nSteps: 20")],
    );
    write_png(&gallery_a, "comfy.png", &[text_chunk("workflow", "{}")]);
    write_png(
        &gallery_a,
        "novelai.png",
        &[text_chunk("Comment", NOVELAI_SETTINGS_JSON)],
    );
    write_png(
        &gallery_a,
        "swarm.png",
        &[text_chunk("sui_image_params", r#"{"prompt": "a cat"}"#)],
    );
    write_png(
        &gallery_a,
        "dup.png",
        &[text_chunk("parameters", "a dog\nNegative prompt: blur\nSteps: 20")],
    );
    fs::write(gallery_a.join("note.txt"), b"sidecar note").unwrap();

    // gallery_b: JPEG の複数担体（EXIF UserComment の Version: ComfyUI / JPEG COM の NovelAI JSON）
    // と、InvokeAI の正例、負例（非AIソフト名のみ・メタデータなし）。
    let gallery_b = root.join("gallery_b");
    fs::create_dir_all(&gallery_b).unwrap();
    let mut user_comment = b"ASCII\0\0\0".to_vec();
    user_comment.extend_from_slice(A1111_COMFY_VERSION.as_bytes());
    fs::write(
        gallery_b.join("comfy_exif.jpg"),
        jpeg_with_exif_ifd(0x9286, 7, &user_comment),
    )
    .unwrap();
    fs::write(gallery_b.join("nai_com.jpg"), jpeg_com(NOVELAI_SETTINGS_JSON)).unwrap();
    write_png(
        &gallery_b,
        "invoke.png",
        &[text_chunk("invokeai_metadata", r#"{"prompt": "a cat"}"#)],
    );
    write_png(
        &gallery_b,
        "celsys.png",
        &[text_chunk("Software", "Celsys Studio Tool")],
    );
    // plain.jpg は対象拡張子だがメタデータ無し。走査は完走して（Incomplete scans に数えず）
    // Skipped (no metadata) として数えられ、その場に残ることを assert で固定する。
    fs::write(gallery_b.join("plain.jpg"), jpeg_plain()).unwrap();

    // gallery_c/nested: 入れ子のサブフォルダ（XMP の iTXt で WebUI、大文字拡張子も混在、
    // gallery_a と同名の dup.png も置く）。
    let nested = root.join("gallery_c").join("nested");
    fs::create_dir_all(&nested).unwrap();
    let packet = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:i='http://iptc.org/std/Iptc4xmpExt/2008-02-29/'><i:AIPromptInformation>a cat</i:AIPromptInformation></rdf:Description></rdf:RDF></x:xmpmeta>";
    fs::write(
        nested.join("xmp_upper.PNG"),
        png_bytes(&[itxt_chunk("XML:com.adobe.xmp", packet)]),
    )
    .unwrap();
    write_png(
        &nested,
        "dup.png",
        &[text_chunk("parameters", "a bird\nNegative prompt: blur\nSteps: 20")],
    );

    let before = snapshot(root);
    assert_eq!(file_count(&before), 13, "フィクスチャのファイル数: {before:?}");

    // ---- 1 回目の実行（実バイナリ）----
    let first = run(root);
    let first_out = stdout(&first);
    let first_err = stderr(&first);
    assert!(first.status.success(), "{first_out}{first_err}");
    assert!(first_out.contains("Found 12 files."), "{first_out}");
    assert!(first_out.contains("  -> ComfyUI: 2"), "{first_out}");
    assert!(first_out.contains("  -> WebUI: 4"), "{first_out}");
    assert!(first_out.contains("  -> NovelAI: 2"), "{first_out}");
    assert!(first_out.contains("  -> SwarmUI: 1"), "{first_out}");
    assert!(first_out.contains("  -> InvokeAI: 1"), "{first_out}");
    // 走査は完走（Incomplete scans: 0）。plain.jpg / celsys.png は Skipped (no metadata) に数えられる。
    assert!(first_out.contains("Incomplete scans: 0"), "{first_out}");
    assert!(first_out.contains("  -> Skipped (no metadata): 2"), "{first_out}");
    assert!(first_out.contains("  -> Skipped (dest conflict): 0"), "{first_out}");
    assert!(first_out.contains("  -> Errors: 0"), "{first_out}");

    // ---- 期待する最終配置（元の相対パス → 仕分け後の相対パス）----
    let moves: &[(&str, &str)] = &[
        ("gallery_a/a1111.png", "gallery_a/webui_img/a1111.png"),
        ("gallery_a/comfy.png", "gallery_a/comfyui_img/comfy.png"),
        ("gallery_a/novelai.png", "gallery_a/NovelAI_img/novelai.png"),
        ("gallery_a/swarm.png", "gallery_a/SwarmUI_img/swarm.png"),
        ("gallery_a/dup.png", "gallery_a/webui_img/dup.png"),
        ("gallery_b/comfy_exif.jpg", "gallery_b/comfyui_img/comfy_exif.jpg"),
        ("gallery_b/nai_com.jpg", "gallery_b/NovelAI_img/nai_com.jpg"),
        ("gallery_b/invoke.png", "gallery_b/InvokeAI_img/invoke.png"),
        ("gallery_c/nested/xmp_upper.PNG", "gallery_c/nested/webui_img/xmp_upper.PNG"),
        ("gallery_c/nested/dup.png", "gallery_c/nested/webui_img/dup.png"),
    ];
    let stays: &[&str] = &[
        "gallery_a/note.txt",
        "gallery_b/celsys.png",
        "gallery_b/plain.jpg",
    ];
    // 仕分けで作られる出力フォルダ（空フォルダの量産や未使用フォルダ生成もここで検出する）。
    let directories: &[&str] = &[
        "gallery_a",
        "gallery_a/webui_img",
        "gallery_a/comfyui_img",
        "gallery_a/NovelAI_img",
        "gallery_a/SwarmUI_img",
        "gallery_b",
        "gallery_b/comfyui_img",
        "gallery_b/NovelAI_img",
        "gallery_b/InvokeAI_img",
        "gallery_c",
        "gallery_c/nested",
        "gallery_c/nested/webui_img",
    ];
    let mut expected: BTreeMap<String, Entry> = BTreeMap::new();
    for directory in directories {
        expected.insert((*directory).to_string(), Entry::Dir);
    }
    for (source, destination) in moves {
        let file = before
            .get(*source)
            .unwrap_or_else(|| panic!("fixture missing: {source}"));
        assert!(
            matches!(file, Entry::File(_)),
            "fixture is not a file: {source}"
        );
        expected.insert((*destination).to_string(), *file);
    }
    for path in stays {
        let file = before
            .get(*path)
            .unwrap_or_else(|| panic!("fixture missing: {path}"));
        assert!(
            matches!(file, Entry::File(_)),
            "fixture is not a file: {path}"
        );
        expected.insert((*path).to_string(), *file);
    }

    let after_first = snapshot(root);
    assert_eq!(after_first, expected, "1 回目の配置が期待と一致しない");

    // 消失・複製なし: ファイル数と内容の多重集合が保存されている。
    assert_eq!(file_count(&after_first), file_count(&before), "ファイル数が変わった");
    assert_eq!(
        file_hashes(&after_first),
        file_hashes(&before),
        "内容の消失または複製がある"
    );

    // ---- 2 回目の実行（冪等性）----
    let second = run(root);
    let second_out = stdout(&second);
    let second_err = stderr(&second);
    assert!(second.status.success(), "{second_out}{second_err}");
    // 残った未仕分けの対象拡張子ファイル（celsys.png / plain.jpg）だけが再走査される。
    assert!(second_out.contains("Found 2 files."), "{second_out}");
    assert!(second_out.contains("Incomplete scans: 0"), "{second_out}");
    assert!(second_out.contains("  -> Skipped (no metadata): 2"), "{second_out}");
    assert!(second_out.contains("  -> Errors: 0"), "{second_out}");

    // 配置スナップショット（空ディレクトリを含む）が 1 回目と完全一致
    // （追加移動・上書き・消失・空フォルダ生成のいずれも無し）。
    let after_second = snapshot(root);
    assert_eq!(
        after_second, after_first,
        "2 回目の実行で配置が変わった（冪等でない）"
    );
}

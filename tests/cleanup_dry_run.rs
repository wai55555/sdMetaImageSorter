//! sd_meta_cleanup の Phase 1 検証（§10.1 の等価性を dry-run ベースで確認する）。
//!
//! 期待値は sorter v2 の分類テストコーパス（A-07）のものをそのまま使う。本ツール側で
//! 新たに正例・負例を決めていない。判定は sorter と同一の `ClassifierSink` / `decide()`
//! を通るため、ここでは「フォルダ名と分類の対応付け」「誤検知・誤配置の切り分け」
//! 「dry-run の予測（衝突・削除予定）」が仕様どおりかを確認する。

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
            "sd-cleanup-integration-{}-{}",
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

fn write_png(directory: &Path, name: &str, metadata: &[Vec<u8>]) {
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
    fs::create_dir_all(directory).unwrap();
    fs::write(directory.join(name), png).unwrap();
}

/// N-02: Celsys の Software だけを持つ PNG（今回の実例の負例）。
fn write_celsys(directory: &Path, name: &str) {
    write_png(
        directory,
        name,
        &[text_chunk("Software", "Celsys Studio Tool")],
    );
}

/// P-01: A1111 の parameters。
fn write_a1111(directory: &Path, name: &str) {
    write_png(
        directory,
        name,
        &[text_chunk("parameters", "a cat\nNegative prompt: blur\nSteps: 20")],
    );
}

/// P-03: ComfyUI の workflow。
fn write_comfy(directory: &Path, name: &str) {
    write_png(directory, name, &[text_chunk("workflow", "{}")]);
}

/// JPEG に JPEG COM（コメント）を 1 つ持たせた最小構成。
fn jpeg_with_comment(text: &str) -> Vec<u8> {
    let mut jpeg = b"\xff\xd8".to_vec();
    jpeg.extend_from_slice(&[0xff, 0xfe]);
    jpeg.extend_from_slice(&((text.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(text.as_bytes());
    jpeg.extend_from_slice(b"\xff\xda");
    jpeg
}

/// 1 エントリだけを持つリトルエンディアンの TIFF（EXIF 本体）。
fn tiff_with_ascii_tag(tag: u16, field_type: u16, value: &[u8]) -> Vec<u8> {
    let value_offset = 8 + 2 + 12 + 4; // ヘッダ + エントリ数 + エントリ + 次IFD
    let mut tiff = b"II*\0".to_vec();
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend_from_slice(&tag.to_le_bytes());
    tiff.extend_from_slice(&field_type.to_le_bytes());
    tiff.extend_from_slice(&(value.len() as u32).to_le_bytes());
    tiff.extend_from_slice(&(value_offset as u32).to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.extend_from_slice(value);
    tiff
}

/// JPEG の APP1 に EXIF（1 タグ）を格納した最小構成。
fn jpeg_with_exif_tag(tag: u16, field_type: u16, value: &[u8]) -> Vec<u8> {
    let tiff = tiff_with_ascii_tag(tag, field_type, value);
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(&tiff);
    let mut jpeg = b"\xff\xd8".to_vec();
    jpeg.extend_from_slice(&[0xff, 0xe1]);
    jpeg.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(&payload);
    jpeg.extend_from_slice(b"\xff\xda");
    jpeg
}

/// WebP の RIFF コンテナに 1 チャンクだけ格納した最小構成。
fn webp_with_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = Vec::new();
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(&(data.len() as u32).to_le_bytes());
    chunk.extend_from_slice(data);
    if data.len() % 2 != 0 {
        chunk.push(0);
    }
    let mut body = b"WEBP".to_vec();
    body.extend_from_slice(&chunk);
    let mut image = b"RIFF".to_vec();
    image.extend_from_slice(&(body.len() as u32).to_le_bytes());
    image.extend_from_slice(&body);
    image
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_sd_meta_cleanup"))
        .args(args)
        .output()
        .expect("run sd_meta_cleanup")
}

fn run_dry(paths: &[&Path], extra: &[&str]) -> std::process::Output {
    let mut args: Vec<String> = vec!["--dry-run".to_string()];
    args.extend(paths.iter().map(|path| path.to_string_lossy().into_owned()));
    args.extend(extra.iter().map(|value| value.to_string()));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run(&refs)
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

/// 出力から 1 フォルダ分のブロックを取り出す（末尾のフォルダ名で特定する）。
fn folder_block<'a>(out: &'a str, folder_name: &str) -> &'a str {
    out.split("[フォルダ] ")
        .find(|block| {
            block
                .lines()
                .next()
                .is_some_and(|line| line.trim_end().ends_with(folder_name))
        })
        // 末尾のフォルダのブロックは全体サマリまで含むため、区切り線で切る。
        .map(|block| match block.find("\n----") {
            Some(index) => &block[..index],
            None => block,
        })
        .unwrap_or_else(|| panic!("folder block `{folder_name}` not found in:\n{out}"))
}

/// ファイル・フォルダの配置を丸ごと記録する（dry-run が何も変えないことの確認用）。
/// 名前と種別に加えて、各ファイルのバイト長と内容の CRC32 も記録する（中身の書き換えを検出する）。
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
            let is_dir = entry.file_type().unwrap().is_dir();
            if is_dir {
                entries.push(format!("dir|{}", relative));
                walk(&entry.path(), &format!("{}/", relative), entries);
            } else {
                let bytes = fs::read(entry.path()).unwrap();
                entries.push(format!(
                    "file|{}|len={}|crc32={:08x}",
                    relative,
                    bytes.len(),
                    crc32(&bytes)
                ));
            }
        }
    }
    walk(root, "", &mut entries);
    entries
}

/// §10.1 負例: 誤検知は親フォルダへ戻る（分類は sorter と同一）。
#[test]
fn negative_samples_in_a_target_folder_are_returned() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_celsys(&webui, "celsys.png");
    // N-07: AI ツール名でも A1111 本文でもない Comment も負例。
    write_png(
        &webui,
        "plain.png",
        &[text_chunk("Comment", "edited in MyPainter 2.0")],
    );
    // N-08: `Steps: ` を 1 つだけ含む ImageDescription は弱シグナル 1 票に留まり負例。
    fs::create_dir_all(&webui).unwrap();
    fs::write(
        webui.join("steps_desc.jpg"),
        jpeg_with_exif_tag(0x010e, 2, b"A staircase with Steps: 3\0"),
    )
    .unwrap();

    let output = run_dry(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(out.contains("対応付け: WebUI（既定名）"), "{out}");
    assert!(
        out.contains("走査 3 = 残留（正しい仕分け） 0 + 残留（判定材料なし） 0 + 戻し（None） 3 + 戻し（誤配置） 0 + 衝突スキップ 0 + エラー 0"),
        "{out}"
    );
    assert!(
        out.contains("戻し予定: celsys.png（None）, plain.png（None）, steps_desc.jpg（None）"),
        "{out}"
    );
    assert!(out.contains("フォルダ: 削除予定"), "{out}");
    assert!(out.contains("戻し予定総数: 3"), "{out}");
    assert!(out.contains("削除予定フォルダ数: 1"), "{out}");
}

/// §10.1 正例: 正しいフォルダにある限り 1 枚も動かない。
#[test]
fn positive_samples_in_their_folders_stay() {
    let dir = TempDir::new();
    write_a1111(&dir.path.join("webui_img"), "a1111.png");
    write_comfy(&dir.path.join("comfyui_img"), "comfy.png");
    write_png(
        &dir.path.join("NovelAI_img"),
        "novelai.png",
        &[
            text_chunk("Description", "a cat"),
            text_chunk(
                "Comment",
                "{\"uc\":\"blur\",\"steps\":28,\"sampler\":\"k_euler_ancestral\",\"scale\":11}",
            ),
        ],
    );
    write_png(
        &dir.path.join("SwarmUI_img"),
        "swarm.png",
        &[text_chunk("sui_image_params", "{\"prompt\":\"cat\"}")],
    );
    write_png(
        &dir.path.join("InvokeAI_img"),
        "invoke.png",
        &[text_chunk("invokeai_metadata", "{\"prompt\":\"cat\"}")],
    );

    let folders = [
        dir.path.join("webui_img"),
        dir.path.join("comfyui_img"),
        dir.path.join("NovelAI_img"),
        dir.path.join("SwarmUI_img"),
        dir.path.join("InvokeAI_img"),
    ];
    let refs: Vec<&Path> = folders.iter().map(PathBuf::as_path).collect();
    let output = run_dry(&refs, &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    for line in [
        "対応付け: WebUI（既定名）",
        "対応付け: ComfyUI（既定名）",
        "対応付け: NovelAI（既定名）",
        "対応付け: SwarmUI（既定名）",
        "対応付け: InvokeAI（既定名）",
        "残留（正しい仕分け） 1 + 残留（判定材料なし） 0 + 戻し（None） 0 + 戻し（誤配置） 0 + 衝突スキップ 0 + エラー 0",
        "フォルダ: 存続予定（残留のため削除しない）",
    ] {
        assert!(out.contains(line), "missing `{line}`:\n{out}");
    }
    assert!(out.contains("戻し予定総数: 0"), "{out}");
    assert!(out.contains("削除予定フォルダ数: 0"), "{out}");
    assert!(out.contains("存続予定フォルダ数: 5"), "{out}");
}

/// §10.1 誤配置: 正例が誤ったフォルダにあると誤配置として戻る。
#[test]
fn positive_sample_in_the_wrong_folder_is_returned_as_misplaced() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_comfy(&webui, "comfy.png");

    let output = run_dry(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(
        out.contains("戻し（None） 0 + 戻し（誤配置） 1"),
        "{out}"
    );
    assert!(out.contains("comfy.png（誤配置）"), "{out}");
}

/// FR-TGT-02: 対応付けできないフォルダでは None のみ戻り、AI 由来は残る。
#[test]
fn unknown_img_folder_returns_only_none_and_is_listed_in_the_summary() {
    let dir = TempDir::new();
    let photo = dir.path.join("photo_img");
    write_a1111(&photo, "a1111.png");
    write_celsys(&photo, "celsys.png");

    let output = run_dry(&[&photo], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(
        out.contains("対応付け: なし（末尾 _img / _image のみ該当。None のみ戻します）"),
        "{out}"
    );
    assert!(
        out.contains("残留（正しい仕分け） 0 + 残留（判定材料なし） 1 + 戻し（None） 1"),
        "{out}"
    );
    assert!(out.contains("フォルダ: 存続予定（残留のため削除しない）"), "{out}");
    // FR-RPT-03: 保守規則が効くフォルダは名前つきで一覧に出す。
    assert!(out.contains("対応付けできないフォルダ: 1"), "{out}");
    assert!(out.contains("photo_img（末尾 _img / _image のみ。None のみ戻します）"), "{out}");
}

/// §10.1: PNG 以外の担体（JPEG EXIF・JPEG COM・WebP XMP）でも判定が一致する。
#[test]
fn jpeg_and_webp_files_are_judged_like_the_sorter_corpus() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    fs::create_dir_all(&webui).unwrap();

    // P-02: EXIF UserComment の A1111 本文 → WebUI（正例）。
    fs::write(
        webui.join("exif_a1111.jpg"),
        jpeg_with_exif_tag(
            0x9286,
            7,
            b"ASCII\0\0\0a cat\nNegative prompt: blur\nSteps: 20",
        ),
    )
    .unwrap();
    // P-14: JPEG COM に A1111 の両マーカー → WebUI（正例）。
    fs::write(
        webui.join("com_both.jpg"),
        jpeg_with_comment("a cat\nNegative prompt: blur\nSteps: 20"),
    )
    .unwrap();
    // P-13: WebP の XMP AIPromptInformation → WebUI（正例）。
    let packet = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:i='http://iptc.org/std/Iptc4xmpExt/2008-02-29/'><i:AIPromptInformation>a cat</i:AIPromptInformation></rdf:Description></rdf:RDF></x:xmpmeta>";
    fs::write(webui.join("webp_xmp.webp"), webp_with_chunk(b"XMP ", packet.as_bytes())).unwrap();

    // N-11: JPEG COM に片方のマーカーだけ → None（負例）。
    fs::write(
        webui.join("com_one.jpg"),
        jpeg_with_comment("Steps: 20 photo comment"),
    )
    .unwrap();
    // N-06: WebP の XMP CreatorTool が Photoshop → None（負例）。
    let adobe = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:xmp='http://ns.adobe.com/xap/1.0/' xmp:CreatorTool='Adobe Photoshop 25.0'/></rdf:RDF></x:xmpmeta>";
    fs::write(webui.join("webp_adobe.webp"), webp_with_chunk(b"XMP ", adobe.as_bytes())).unwrap();

    let output = run_dry(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(
        out.contains("走査 5 = 残留（正しい仕分け） 3 + 残留（判定材料なし） 0 + 戻し（None） 2 + 戻し（誤配置） 0 + 衝突スキップ 0 + エラー 0"),
        "{out}"
    );
    assert!(out.contains("戻し予定: com_one.jpg（None）, webp_adobe.webp（None）"), "{out}");
}

/// §10.1 条件付きケース: XMP の AIPromptInformation は WebUI（sorter の期待値どおり）。
/// XMP の description だけ（Midjourney 風のフラグ付き）は None。
#[test]
fn conditional_xmp_cases_follow_the_sorter_corpus() {
    let dir = TempDir::new();
    let packet = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:i='http://iptc.org/std/Iptc4xmpExt/2008-02-29/'><i:AIPromptInformation>a cat</i:AIPromptInformation></rdf:Description></rdf:RDF></x:xmpmeta>";
    let webui = dir.path.join("webui_img");
    write_png(
        &webui,
        "text_xmp.png",
        &[text_chunk("XML:com.adobe.xmp", packet)],
    );
    // 負例も正例と同じ well-formed な包みで、`dc:description` だけを持つパケットにする
    // （不正形式のパケットをパーサが拒否して None になった、という取り違えを避ける）。
    let description_only = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:dc='http://purl.org/dc/elements/1.1/'><dc:description>a cat --ar 1:1 --v 6</dc:description></rdf:Description></rdf:RDF></x:xmpmeta>";
    write_png(
        &webui,
        "description_only.png",
        &[text_chunk("XML:com.adobe.xmp", description_only)],
    );

    let output = run_dry(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(
        out.contains("残留（正しい仕分け） 1 + 残留（判定材料なし） 0 + 戻し（None） 1"),
        "{out}"
    );
    assert!(out.contains("戻し予定: description_only.png（None）"), "{out}");
}

/// §7.2: 戻し予定の一覧もファイル名昇順（`read_dir` の OS 依存順に左右されない）。
#[test]
fn returned_files_are_listed_in_name_order() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    for name in ["b.png", "C.png", "a.png"] {
        write_png(&webui, name, &[text_chunk("Software", "Celsys Studio Tool")]);
    }

    let output = run_dry(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(
        out.contains("戻し予定: a.png（None）, b.png（None）, C.png（None）"),
        "{out}"
    );
}

/// FR-CLI-02: dry-run はファイル配置もフォルダも一切変えない。
#[test]
fn dry_run_does_not_touch_the_file_system() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_celsys(&webui, "celsys.png");
    write_a1111(&webui, "a1111.png");
    // 親に同名ファイルを置いて衝突予測も発生させる。
    fs::write(dir.path.join("celsys.png"), b"existing").unwrap();
    let before = tree(&dir.path);

    let output = run_dry(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 1, "{out}{}", stderr(&output));
    assert!(out.contains("衝突予測"), "{out}");
    // 名前・種別だけでなく、ファイルのバイト長と内容も変わっていないこと。
    assert_eq!(before, tree(&dir.path), "dry-run must not change anything");
    assert!(before.iter().all(|entry| !entry.starts_with("file|") || entry.contains("crc32=")));
}

/// FR-MOV-02: 親に同名のエントリがあれば移動せず衝突スキップ（予測）。
/// 大小文字だけが違う同名、親に同名のフォルダがある場合も衝突になる。
#[test]
fn collisions_are_predicted_case_insensitively_including_folders() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_celsys(&webui, "a.png");
    write_celsys(&webui, "nested.png");
    fs::write(dir.path.join("A.PNG"), b"existing").unwrap();
    fs::create_dir_all(dir.path.join("nested.png")).unwrap();

    let output = run_dry(&[&webui], &[]);
    let out = stdout(&output);
    let block = folder_block(&out, "webui_img");
    assert_eq!(exit_code(&output), 1, "{out}{}", stderr(&output));
    assert!(
        out.contains("走査 2 = 残留（正しい仕分け） 0 + 残留（判定材料なし） 0 + 戻し（None） 0 + 戻し（誤配置） 0 + 衝突スキップ 2 + エラー 0"),
        "{out}"
    );
    assert!(out.contains("a.png（戻し先に同名のエントリがあるため残します）"), "{out}");
    assert!(out.contains("nested.png（戻し先に同名のエントリがあるため残します）"), "{out}");
    // 衝突したファイルは「戻し予定」に並べない（件数と一覧の不整合を作らない）。
    assert!(!block.contains("戻し予定"), "{out}");
    // 衝突で残るためフォルダは削除されない。
    assert!(out.contains("フォルダ: 存続予定（残留のため削除しない）"), "{out}");
}

/// 同一親を持つ 2 フォルダに同名の戻し対象がある → 先だけが戻り、2 件目は衝突予測。
#[test]
fn second_folder_with_the_same_name_collides() {
    let dir = TempDir::new();
    let comfy = dir.path.join("comfyui_img");
    let webui = dir.path.join("webui_img");
    write_celsys(&comfy, "same.png");
    write_celsys(&webui, "same.png");

    let output = run_dry(&[&webui, &comfy], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 1, "{out}{}", stderr(&output));
    // パス昇順で comfyui_img が先に処理される。
    let comfy_block = folder_block(&out, "comfyui_img");
    let webui_block = folder_block(&out, "webui_img");
    assert!(comfy_block.contains("戻し予定: same.png（None）"), "{out}");
    assert!(!comfy_block.contains("衝突予測"), "{out}");
    assert!(webui_block.contains("衝突予測: same.png"), "{out}");
    // 2 件目は戻さないので「戻し予定」には出さない。
    assert!(!webui_block.contains("戻し予定"), "{out}");
    assert!(out.contains("削除予定フォルダ数: 1"), "{out}");
    assert!(out.contains("存続予定フォルダ数: 1"), "{out}");
}

/// FR-TGT-05: 入れ子入力でもカスケードせず、戻しは 1 階層だけ。
#[test]
fn nested_inputs_do_not_cascade() {
    let dir = TempDir::new();
    let batch = dir.path.join("batch_img");
    let sub = batch.join("sub_img");
    write_celsys(&sub, "inner.png");
    write_celsys(&batch, "outer.png");

    let output = run_dry(&[&batch, &sub], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));

    let sub_block = folder_block(&out, "sub_img");
    // 子は自分の負例 1 件だけを走査する（親のファイルは走査しない）。
    assert!(sub_block.contains("走査 1 = "), "{out}");
    assert!(sub_block.contains("戻し予定: inner.png（None）"), "{out}");
    assert!(sub_block.contains("フォルダ: 削除予定"), "{out}");

    let batch_block = folder_block(&out, "batch_img");
    // 親も開始時点の 1 件だけを走査する（子から戻ったファイルは再走査しない）。
    assert!(batch_block.contains("走査 1 = "), "{out}");
    assert!(batch_block.contains("戻し予定: outer.png（None）"), "{out}");
    // 子から戻入した 1 件が残るため削除されない（祖父フォルダへは行かない）。
    assert!(batch_block.contains("フォルダ: 存続予定（残留のため削除しない）"), "{out}");
    assert!(
        batch_block.contains("エントリ総数 1（通常ファイル（対象拡張子） 1 / 通常ファイル（その他） 0 / ディレクトリ 0 / リンク・リパースポイント 0）／スナップショット時点に無かったエントリ 1"),
        "{out}"
    );
    assert!(out.contains("戻し予定総数: 2"), "{out}");
}

/// 親子とも空になる入れ子入力 → どちらも削除予定。
#[test]
fn nested_inputs_that_both_become_empty_are_both_deleted() {
    let dir = TempDir::new();
    let parent = dir.path.join("parent_img");
    fs::create_dir_all(parent.join("child_img")).unwrap();

    let output = run_dry(&[&parent, &parent.join("child_img")], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(out.contains("削除予定フォルダ数: 2"), "{out}");
    assert!(out.contains("フォルダ: 削除予定（空のため削除。処理対象ファイルなし）"), "{out}");
}

/// FR-MOV-07: 保持オプション時は、空になっても削除予定にせず、親の判定からも消さない。
#[test]
fn keep_empty_folders_keeps_both_the_child_and_the_parent() {
    let dir = TempDir::new();
    let parent = dir.path.join("parent_img");
    fs::create_dir_all(parent.join("child_img")).unwrap();

    let output = run_dry(
        &[&parent, &parent.join("child_img")],
        &["--keep-empty-folders"],
    );
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    // 処理前から空だったことが分かる形で存続する。
    assert!(
        out.contains("フォルダ: 存続予定（保持オプション --keep-empty-folders により削除しない。処理前から空）"),
        "{out}"
    );
    assert!(!out.contains("フォルダ: 削除予定"), "{out}");
    assert!(out.contains("存続予定フォルダ数: 2"), "{out}");
    // 存続したフォルダも残留内訳を出す（空のためエントリ総数は 0）。
    let child_block = folder_block(&out, "child_img");
    assert!(child_block.contains("残留内訳: エントリ総数 0"), "{out}");
    // 子のエントリが親の残留として残るため、親は「残留」で存続する。
    assert!(out.contains("フォルダ: 存続予定（残留のため削除しない）"), "{out}");
}

/// FR-MAP-02: カスタム名は追加。既定名のフォルダも従来どおり処理される。
#[test]
fn custom_folder_name_is_added_to_the_mapping() {
    let dir = TempDir::new();
    write_a1111(&dir.path.join("MyWebUI"), "custom.png");
    write_a1111(&dir.path.join("webui_img"), "default.png");

    let output = run_dry(
        &[&dir.path.join("MyWebUI"), &dir.path.join("webui_img")],
        &["-w", "MyWebUI"],
    );
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert_eq!(out.matches("対応付け: WebUI（カスタム名）").count(), 1, "{out}");
    assert_eq!(out.matches("対応付け: WebUI（既定名）").count(), 1, "{out}");
    assert_eq!(out.matches("残留（正しい仕分け） 1").count(), 2, "{out}");
}

/// FR-MAP-03: 対応名の衝突は起動時エラー（終了コード 2）。
#[test]
fn conflicting_custom_names_exit_with_two_before_processing() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_celsys(&webui, "celsys.png");
    let before = tree(&dir.path);

    let output = run_dry(&[&webui], &["-c", "webui_img"]);
    assert_eq!(exit_code(&output), 2, "{}", stdout(&output));
    let err = stderr(&output);
    assert!(err.contains("webui_img"), "{err}");
    assert!(err.contains("ComfyUI"), "{err}");
    assert!(err.contains("WebUI"), "{err}");
    assert_eq!(before, tree(&dir.path));
}

/// FR-MAP-04: フォルダ名として成立しない値、FR-MAP-06: 単一指定の重複。
#[test]
fn invalid_or_repeated_folder_names_exit_with_two() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_celsys(&webui, "celsys.png");

    for extra in [
        vec!["-w", "bad:name"],
        vec!["-w", ".."],
        vec!["-w", "CON"],
        vec!["-w", "trailing "],
        vec!["-w", "one", "-w", "two"],
        vec!["-n", "one", "--novelai-dir-name", "two"],
    ] {
        let output = run_dry(&[&webui], &extra);
        assert_eq!(exit_code(&output), 2, "{extra:?}: {}", stdout(&output));
        assert!(!stderr(&output).is_empty(), "{extra:?}");
    }
}

/// FR-TGT-01/03/04: 資格のないフォルダ・ファイル・存在しないパスは警告。
/// 全入力が無効なら終了コード 2（キー待ちもしない）。
#[test]
fn invalid_inputs_only_exit_with_two_and_report_warnings() {
    let dir = TempDir::new();
    let photos = dir.path.join("photos");
    fs::create_dir_all(&photos).unwrap();
    let file = dir.path.join("note.png");
    fs::write(&file, b"x").unwrap();
    let missing = dir.path.join("missing_img");

    let output = run_dry(
        &[&photos, &file, &missing],
        &[],
    );
    assert_eq!(exit_code(&output), 2, "{}", stdout(&output));
    let err = stderr(&output);
    assert!(err.contains("対象フォルダの資格がない"), "{err}");
    assert!(err.contains("ファイルが指定されました"), "{err}");
    assert!(err.contains("存在しない"), "{err}");
    assert!(err.contains("対象フォルダが 0 件"), "{err}");
}

/// 対象が 1 件でもあれば、警告は単独では終了コードに影響しない（FR-TGT-04・§9）。
#[test]
fn warnings_alone_do_not_change_the_exit_code() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_a1111(&webui, "a1111.png");
    let photos = dir.path.join("photos");
    fs::create_dir_all(&photos).unwrap();

    let output = run_dry(&[&webui, &photos, &dir.path.join("missing_img")], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(out.contains("警告: 2"), "{out}");
    assert!(out.contains("対象フォルダ数: 1"), "{out}");
}

/// §7.2: 重複入力は正規化後に 1 回だけ処理し、件数だけ報告する。
#[test]
fn duplicate_inputs_are_handled_once() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    write_a1111(&webui, "a1111.png");
    let with_dot = format!("{}{}.", webui.to_string_lossy(), std::path::MAIN_SEPARATOR);
    let upper = webui.to_string_lossy().to_uppercase();
    // 大小文字を区別しないファイルシステムでのみ大文字表記が同じフォルダを指す。
    // 区別する場合は存在しないパス（警告）になるので、期待値を環境で分ける。
    let case_insensitive = Path::new(&upper).is_dir();
    let with_dotdot = dir
        .path
        .join("webui_img")
        .join("..")
        .join("webui_img")
        .to_string_lossy()
        .into_owned();

    let output = run_dry(
        &[&webui, Path::new(&with_dot), Path::new(&upper), Path::new(&with_dotdot)],
        &[],
    );
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(out.contains("対象フォルダ数: 1"), "{out}");
    assert!(
        out.contains(&format!(
            "重複入力として除去: {}",
            if case_insensitive { 3 } else { 2 }
        )),
        "{out}"
    );
    assert!(out.contains(&format!("警告: {}", if case_insensitive { 0 } else { 1 })), "{out}");
}

/// FR-CLI-01: 引数なしは使い方を表示して終了コード 2。
#[test]
fn no_arguments_exit_with_two() {
    let output = run(&[]);
    assert_eq!(exit_code(&output), 2, "{}", stdout(&output));
    let err = stderr(&output);
    assert!(err.contains("sd_meta_cleanup"), "{err}");
    assert!(err.contains("FOLDER"), "{err}");
}

/// NFR-MNT-02: `--version` は CARGO_PKG_VERSION 由来。ヘルプは追加意味論を明記する。
#[test]
fn help_and_version_are_available() {
    let help = run(&["--help"]);
    assert!(help.status.success());
    let help = stdout(&help);
    assert!(help.contains("--novelai-dir"), "{help}");
    assert!(help.contains("--dry-run"), "{help}");
    assert!(help.contains("--keep-empty-folders"), "{help}");
    assert!(
        help.contains("追加の対応名として扱います"),
        "additive mapping semantics must be documented:\n{help}"
    );

    let version = run(&["--version"]);
    assert!(version.status.success());
    assert_eq!(
        stdout(&version).trim(),
        format!("sd_meta_cleanup {}", env!("CARGO_PKG_VERSION"))
    );
}

/// §6.2 注記: AVIF は fast_meta 未対応のため常に None になり、戻し対象になる。
/// バイナリ経由（exit code・表示）で固定する。
#[test]
fn avif_file_is_returned_as_none_through_the_binary() {
    let dir = TempDir::new();
    let comfy = dir.path.join("comfyui_img");
    fs::create_dir_all(&comfy).unwrap();
    fs::write(comfy.join("photo.avif"), b"not really avif").unwrap();

    let output = run_dry(&[&comfy], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(
        out.contains("走査 1 = 残留（正しい仕分け） 0 + 残留（判定材料なし） 0 + 戻し（None） 1"),
        "{out}"
    );
    assert!(out.contains("戻し予定: photo.avif（None）"), "{out}");
    assert!(out.contains("フォルダ: 削除予定"), "{out}");
}

/// NFR-ROB-01・§10.2: 走査できないファイルはエラーとして数え、戻さない（None 誤検知にしない）。
/// バイナリ経由で終了コード 1 と個別行の表示まで固定する。
#[test]
fn unreadable_file_is_an_error_and_is_not_returned() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    fs::create_dir_all(&webui).unwrap();
    fs::write(webui.join("empty.png"), b"").unwrap();
    write_a1111(&webui, "a1111.png");

    let output = run_dry(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 1, "{out}{}", stderr(&output));
    assert!(
        out.contains("走査 2 = 残留（正しい仕分け） 1 + 残留（判定材料なし） 0 + 戻し（None） 0 + 戻し（誤配置） 0 + 衝突スキップ 0 + エラー 1"),
        "{out}"
    );
    assert!(out.contains("エラー: empty.png（"), "{out}");
    assert!(!out.contains("戻し予定: empty.png"), "{out}");
}

// ---- A1111 形式本文の `Version: ComfyUI` 判定 / AVIF の分類 ----

const COMFY_A1111_BODY: &str = "a cat\nNegative prompt: blur\nSteps: 20, Sampler: euler, CFG scale: 8.0, Seed: 123, Size: 1x1, Model hash: abc, Model: x, VAE hash: def, VAE: y, TI hashes: \"\", Version: ComfyUI, Hashes: {\"model\": \"abc\"}";

/// `webui_img` 内の実サンプル形 JPEG は誤配置として親フォルダへ戻る。
#[test]
fn version_comfyui_file_in_webui_img_is_returned_by_cleanup() {
    let dir = TempDir::new();
    let webui = dir.path.join("webui_img");
    fs::create_dir_all(&webui).unwrap();
    fs::write(
        webui.join("comfy_sample.jpg"),
        jpeg_with_exif_tag(
            0x9286,
            7,
            format!("ASCII\0\0\0{}", COMFY_A1111_BODY).as_bytes(),
        ),
    )
    .unwrap();

    let output = run_dry(&[&webui], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(out.contains("戻し予定: comfy_sample.jpg（誤配置）"), "{out}");
    assert!(
        out.contains("戻し（None） 0 + 戻し（誤配置） 1"),
        "{out}"
    );
}

// ---- AVIF（sorter と同じ AV 経路で分類する） ----

fn isobmff_atom(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 8);
    out.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

fn isobmff_hdlr(handler_type: &[u8; 4]) -> Vec<u8> {
    let mut payload = vec![0u8; 4];
    payload.extend_from_slice(handler_type);
    payload.extend_from_slice(b"appl");
    payload.extend_from_slice(&[0u8; 9]);
    payload.extend_from_slice(b"\0");
    isobmff_atom(b"hdlr", &payload)
}

fn isobmff_data(value: &[u8]) -> Vec<u8> {
    let mut payload = 1u32.to_be_bytes().to_vec();
    payload.extend_from_slice(&0u16.to_be_bytes());
    payload.extend_from_slice(&0u16.to_be_bytes());
    payload.extend_from_slice(value);
    isobmff_atom(b"data", &payload)
}

/// 指定ブランドの ISOBMFF に mdta の 1 レコードを入れた最小構成。
fn isobmff_with_mdta(brand: &[u8; 4], key: &str, value: &str) -> Vec<u8> {
    let mut ftyp_payload = brand.to_vec();
    ftyp_payload.extend_from_slice(&0u32.to_be_bytes());
    ftyp_payload.extend_from_slice(brand);
    let ftyp = isobmff_atom(b"ftyp", &ftyp_payload);

    let mut keys_payload = vec![0u8; 4];
    keys_payload.extend_from_slice(&1u32.to_be_bytes());
    let mut entry = vec![0u8; 4];
    entry.extend_from_slice(b"mdta");
    entry.extend_from_slice(key.as_bytes());
    let size = entry.len() as u32;
    entry[0..4].copy_from_slice(&size.to_be_bytes());
    keys_payload.extend_from_slice(&entry);
    let keys = isobmff_atom(b"keys", &keys_payload);

    let mut item_payload = isobmff_data(value.as_bytes());
    let item = isobmff_atom(&1u32.to_be_bytes(), &item_payload);
    item_payload = item;
    let ilst = isobmff_atom(b"ilst", &item_payload);

    let mut meta_payload = vec![0u8; 4];
    meta_payload.extend_from_slice(&isobmff_hdlr(b"mdta"));
    meta_payload.extend_from_slice(&keys);
    meta_payload.extend_from_slice(&ilst);
    let meta = isobmff_atom(b"meta", &meta_payload);

    let mut moov_payload = isobmff_hdlr(b"mdir");
    moov_payload.extend_from_slice(&meta);
    let moov = isobmff_atom(b"moov", &moov_payload);

    let mut file = ftyp;
    file.extend_from_slice(&moov);
    file
}

/// ComfyUI メタデータを持つ AVIF は仕分け済みとして残り、親へ戻らない（`.avif` / `.AVIF`）。
#[test]
fn avif_with_comfyui_metadata_is_kept_by_cleanup() {
    for name in ["comfy.avif", "comfy.AVIF"] {
        let dir = TempDir::new();
        let comfy = dir.path.join("comfyui_img");
        fs::create_dir_all(&comfy).unwrap();
        fs::write(
            comfy.join(name),
            isobmff_with_mdta(b"avif", "prompt", "{\"1\":{\"class_type\":\"KSampler\"}}"),
        )
        .unwrap();

        let output = run_dry(&[&comfy], &[]);
        let out = stdout(&output);
        assert_eq!(exit_code(&output), 0, "{name}: {out}{}", stderr(&output));
        assert!(
            out.contains("残留（正しい仕分け） 1"),
            "{name}: {out}"
        );
        assert!(!out.contains(name), "{name}: {out}");
    }
}

/// メタデータ無しの AVIF は従来どおり親フォルダへ戻る。
#[test]
fn avif_without_metadata_is_still_returned() {
    let dir = TempDir::new();
    let comfy = dir.path.join("comfyui_img");
    fs::create_dir_all(&comfy).unwrap();
    let mut brand_payload = b"avif".to_vec();
    brand_payload.extend_from_slice(&0u32.to_be_bytes());
    brand_payload.extend_from_slice(b"avif");
    let mut file = isobmff_atom(b"ftyp", &brand_payload);
    file.extend_from_slice(&[0u8; 8]);
    fs::write(comfy.join("plain.avif"), &file).unwrap();

    let output = run_dry(&[&comfy], &[]);
    let out = stdout(&output);
    assert_eq!(exit_code(&output), 0, "{out}{}", stderr(&output));
    assert!(out.contains("戻し予定: plain.avif（None）"), "{out}");
}

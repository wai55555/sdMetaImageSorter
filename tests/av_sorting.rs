//! 動画・音声・GIF の仕分け（fast_meta v3 の実形式判定＋種別フォルダ）の統合テスト。
//!
//! 各コンテナはテスト内でバイト合成する（実ファイルは使わない）。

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
            "sd-sorter-av-{}-{}",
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

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_sd_meta_sorter"))
        .args(args)
        .output()
        .expect("run sd_meta_sorter")
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

// ---- MP4（ISOBMFF / mdta） ----

fn atom(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 8);
    out.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

fn ftyp() -> Vec<u8> {
    let mut payload = b"isom".to_vec();
    payload.extend_from_slice(&0u32.to_be_bytes());
    payload.extend_from_slice(b"isom");
    atom(b"ftyp", &payload)
}

fn hdlr(handler_type: &[u8; 4]) -> Vec<u8> {
    let mut payload = vec![0u8; 4];
    payload.extend_from_slice(handler_type);
    payload.extend_from_slice(b"appl");
    payload.extend_from_slice(&[0u8; 9]);
    payload.extend_from_slice(b"\0");
    atom(b"hdlr", &payload)
}

fn keys_atom(names: &[&str]) -> Vec<u8> {
    let mut payload = vec![0u8; 4];
    payload.extend_from_slice(&(names.len() as u32).to_be_bytes());
    for name in names {
        let mut entry = vec![0u8; 4];
        entry.extend_from_slice(b"mdta");
        entry.extend_from_slice(name.as_bytes());
        let size = entry.len() as u32;
        entry[0..4].copy_from_slice(&size.to_be_bytes());
        payload.extend_from_slice(&entry);
    }
    atom(b"keys", &payload)
}

fn data_atom(value: &[u8]) -> Vec<u8> {
    // data_type = 1（UTF-8）、国・言語は 0。
    let mut payload = 1u32.to_be_bytes().to_vec();
    payload.extend_from_slice(&0u16.to_be_bytes());
    payload.extend_from_slice(&0u16.to_be_bytes());
    payload.extend_from_slice(value);
    atom(b"data", &payload)
}

fn mdta_item(index: u32, value: &[u8]) -> Vec<u8> {
    atom(&index.to_be_bytes(), &data_atom(value))
}

/// 最終ブロックフラグが立たないまま末尾に達した FLAC（レコードは読めるが完了しない）。
fn flac_truncated_comments(entries: &[&str]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&(0u32).to_le_bytes());
    payload.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for entry in entries {
        payload.extend_from_slice(&(entry.len() as u32).to_le_bytes());
        payload.extend_from_slice(entry.as_bytes());
    }
    let mut file = b"fLaC".to_vec();
    file.extend_from_slice(&flac_block(0, &[0u8; 34], false));
    file.extend_from_slice(&flac_block(4, &payload, false));
    file
}

fn mp4_with_mdta(key: &str, value: &str) -> Vec<u8> {
    let mut file = ftyp();
    file.extend_from_slice(&build_moov(key, value));
    file
}

fn build_moov(key: &str, value: &str) -> Vec<u8> {
    let ilst = {
        let mut payload = mdta_item(1, value.as_bytes());
        payload.truncate(payload.len());
        atom(b"ilst", &payload)
    };
    let meta = {
        let mut payload = vec![0u8; 4];
        payload.extend_from_slice(&hdlr(b"mdta"));
        payload.extend_from_slice(&keys_atom(&[key]));
        payload.extend_from_slice(&ilst);
        atom(b"meta", &payload)
    };
    let mut payload = hdlr(b"mdir");
    payload.extend_from_slice(&meta);
    atom(b"moov", &payload)
}

// ---- WebM（Matroska Tags） ----

fn vint(value: usize) -> Vec<u8> {
    let mut length = 1;
    while length < 8 && value >= (1usize << (7 * length)) - 1 {
        length += 1;
    }
    let mut out = vec![0u8; length];
    let mut rest = value;
    for index in (0..length).rev() {
        out[index] = (rest & 0xFF) as u8;
        rest >>= 8;
    }
    out[0] |= 0x80 >> (length - 1);
    out
}

fn element(id: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend_from_slice(&vint(payload.len()));
    out.extend_from_slice(payload);
    out
}

fn webm_with_tag(name: &str, value: &str) -> Vec<u8> {
    let ebml_header = {
        let mut payload = element(&[0x42, 0x82], b"webm");
        payload.extend_from_slice(&element(&[0x42, 0x87], &[4]));
        payload.extend_from_slice(&element(&[0x42, 0x85], &[2]));
        element(&[0x1A, 0x45, 0xDF, 0xA3], &payload)
    };
    let simple_tag = {
        let mut payload = element(&[0x45, 0xA3], name.as_bytes());
        payload.extend_from_slice(&element(&[0x44, 0x87], value.as_bytes()));
        element(&[0x67, 0xC8], &payload)
    };
    let tag = element(&[0x73, 0x73], &simple_tag);
    let tags = element(&[0x12, 0x54, 0xC3, 0x67], &tag);
    let segment = element(&[0x18, 0x53, 0x80, 0x67], &tags);
    let mut file = ebml_header;
    file.extend_from_slice(&segment);
    file
}

// ---- FLAC（Vorbis comment） ----

fn flac_block(kind: u8, payload: &[u8], is_last: bool) -> Vec<u8> {
    let flags = if is_last { 0x80 | kind } else { kind };
    let length = payload.len();
    let mut out = vec![
        flags,
        ((length >> 16) & 0xFF) as u8,
        ((length >> 8) & 0xFF) as u8,
        (length & 0xFF) as u8,
    ];
    out.extend_from_slice(payload);
    out
}

fn flac_with_comments(entries: &[&str]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&(0u32).to_le_bytes()); // vendor 長 0
    payload.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for entry in entries {
        payload.extend_from_slice(&(entry.len() as u32).to_le_bytes());
        payload.extend_from_slice(entry.as_bytes());
    }
    let mut file = b"fLaC".to_vec();
    file.extend_from_slice(&flac_block(0, &[0u8; 34], false));
    file.extend_from_slice(&flac_block(4, &payload, true));
    file
}

// ---- MP3（ID3v2.3 TXXX + MPEG フレーム） ----

fn synchsafe(value: usize) -> [u8; 4] {
    [
        ((value >> 21) & 0x7F) as u8,
        ((value >> 14) & 0x7F) as u8,
        ((value >> 7) & 0x7F) as u8,
        (value & 0x7F) as u8,
    ]
}

fn mp3_with_txxx(description: &str, value: &str) -> Vec<u8> {
    let mut payload = vec![3u8];
    payload.extend_from_slice(description.as_bytes());
    payload.push(0);
    payload.extend_from_slice(value.as_bytes());
    let mut frame = b"TXXX".to_vec();
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(&[0, 0]);
    frame.extend_from_slice(&payload);

    let mut file = b"ID3\x03\x00\x00".to_vec();
    file.extend_from_slice(&synchsafe(frame.len()));
    file.extend_from_slice(&frame);
    // MPEG-1 Layer III のフレームヘッダ（検出用）。
    file.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
    file.extend_from_slice(&[0u8; 64]);
    file
}

// ---- WAV（RIFF INFO） ----

fn riff_chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn wav_with_comment(text: &str) -> Vec<u8> {
    let info = {
        let mut payload = b"INFO".to_vec();
        payload.extend_from_slice(&riff_chunk(b"ICMT", text.as_bytes()));
        riff_chunk(b"LIST", &payload)
    };
    let mut body = b"WAVE".to_vec();
    body.extend_from_slice(&riff_chunk(b"fmt ", &[0u8; 16]));
    body.extend_from_slice(&info);
    body.extend_from_slice(&riff_chunk(b"data", &[]));
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&(body.len() as u32).to_le_bytes());
    file.extend_from_slice(&body);
    file
}

// ---- GIF（Comment Extension） ----

fn gif_with_comment(text: &str) -> Vec<u8> {
    let mut file = b"GIF89a".to_vec();
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&[0x80, 0, 0]);
    file.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
    file.extend_from_slice(&[0x21, 0xFE]);
    file.push(text.len() as u8);
    file.extend_from_slice(text.as_bytes());
    file.push(0);
    file.extend_from_slice(&[0x2C]);
    file.extend_from_slice(&0u16.to_le_bytes());
    file.extend_from_slice(&0u16.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.push(0);
    file.push(2);
    file.push(2);
    file.extend_from_slice(&[0x44, 0x01]);
    file.push(0);
    file.push(0x3B);
    file
}

const BOTH_MARKERS: &str = "a cat\nNegative prompt: blur\nSteps: 20";

/// 種別ごとに派生フォルダへ仕分けられること（通し統合）。
#[test]
fn sorts_video_audio_and_gif_into_derived_folders() {
    let dir = TempDir::new();
    // MP4: mdta の prompt（JSON）→ ComfyUI → comfyui_video
    fs::write(
        dir.path.join("clip.mp4"),
        mp4_with_mdta("com.apple.quicktime.prompt", "{\"1\":{\"class_type\":\"KSampler\"}}"),
    )
    .unwrap();
    // WebM: Matroska の workflow → ComfyUI → comfyui_video
    fs::write(dir.path.join("clip.webm"), webm_with_tag("WORKFLOW", "{}")).unwrap();
    // FLAC: prompt（JSON）→ ComfyUI → comfyui_audio
    fs::write(
        dir.path.join("track.flac"),
        flac_with_comments(&["prompt={\"1\":{\"class_type\":\"KSampler\"}}"]),
    )
    .unwrap();
    // MP3: TXXX parameters → WebUI → webui_audio
    fs::write(
        dir.path.join("track.mp3"),
        mp3_with_txxx("parameters", "a cat\nSteps: 20"),
    )
    .unwrap();
    // WAV: ICMT の本文判定（両マーカー）→ WebUI → webui_audio
    fs::write(dir.path.join("voice.wav"), wav_with_comment(BOTH_MARKERS)).unwrap();
    // GIF: comment の本文判定（両マーカー）→ WebUI → webui_img
    fs::write(dir.path.join("anim.gif"), gif_with_comment(BOTH_MARKERS)).unwrap();

    let output = run(&[&dir.path.to_string_lossy()]);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    assert!(out.contains("Found 6 files."), "{out}");

    assert!(dir.path.join("comfyui_video/clip.mp4").is_file(), "{out}");
    assert!(dir.path.join("comfyui_video/clip.webm").is_file(), "{out}");
    assert!(dir.path.join("comfyui_audio/track.flac").is_file(), "{out}");
    assert!(dir.path.join("webui_audio/track.mp3").is_file(), "{out}");
    assert!(dir.path.join("webui_audio/voice.wav").is_file(), "{out}");
    assert!(dir.path.join("webui_img/anim.gif").is_file(), "{out}");

    // 再実行では派生フォルダを除外する（完全一致）。
    let rerun = run(&[&dir.path.to_string_lossy()]);
    let rerun_out = stdout(&rerun);
    assert!(rerun_out.contains("Found 0 files."), "{rerun_out}");
}

/// 拡張子の大小不問と、実形式による種別判定（拡張子と形式が違う場合は実形式に従う）。
#[test]
fn extension_case_and_real_format_decide_the_folder() {
    let dir = TempDir::new();
    // 大文字拡張子。
    fs::write(
        dir.path.join("LOUD.MP4"),
        mp4_with_mdta("prompt", "{\"1\":{\"class_type\":\"KSampler\"}}"),
    )
    .unwrap();
    // 拡張子 .mp4 でも中身が FLAC なら音声フォルダへ（種別が変わる組）。
    fs::write(
        dir.path.join("liar.mp4"),
        flac_with_comments(&["prompt={\"1\":{\"class_type\":\"KSampler\"}}"]),
    )
    .unwrap();

    let output = run(&[&dir.path.to_string_lossy()]);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    assert!(dir.path.join("comfyui_video/LOUD.MP4").is_file(), "{out}");
    assert!(dir.path.join("comfyui_audio/liar.mp4").is_file(), "{out}");
}

/// 直接指定・リンク経由のどちらでも同じ仕分け先になること。
#[test]
fn direct_and_link_inputs_sort_the_same() {
    let dir = TempDir::new();
    let nested = dir.path.join("source");
    fs::create_dir_all(&nested).unwrap();
    let file = nested.join("track.flac");
    fs::write(
        &file,
        flac_with_comments(&["prompt={\"1\":{\"class_type\":\"KSampler\"}}"]),
    )
    .unwrap();

    // 直接指定。
    let output = run(&[&file.to_string_lossy()]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(nested.join("comfyui_audio/track.flac").is_file());

    // リンク経由: まだ仕分けされていない実ファイルへのリンク（作成できない環境はスキップ）。
    let second = nested.join("second.flac");
    fs::write(
        &second,
        flac_with_comments(&["prompt={\"1\":{\"class_type\":\"KSampler\"}}"]),
    )
    .unwrap();
    let original = second.clone();
    let outside = dir.path.join("linked.flac");
    let created = {
        #[cfg(windows)]
        {
            Command::new("cmd")
                .args(["/C", "mklink"])
                .arg(&outside)
                .arg(&original)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&original, &outside).is_ok()
        }
    };
    if !created {
        eprintln!("skipped: cannot create a link on this environment");
        return;
    }
    let output = run(&[&outside.to_string_lossy()]);
    assert!(output.status.success(), "{}", stderr(&output));
    // リンク自体は残り（実ファイル移動後は dangling になるため symlink_metadata で見る）、
    // 実ファイルは実パスの親（source）の仕分け先へ移る。
    assert!(
        fs::symlink_metadata(&outside).is_ok(),
        "the link entry itself must stay"
    );
    assert!(nested.join("comfyui_audio/second.flac").is_file());
    assert!(!second.exists(), "the real file must be moved");
}

/// 未完スキャンでも分類が確定すれば仕分け、`Incomplete scans:` に数える（終了コードは不変）。
#[test]
fn incomplete_scan_still_sorts_and_is_counted() {
    let dir = TempDir::new();
    // 末尾で途切れた FLAC（レコードは読めるが完了しない）。
    fs::write(
        dir.path.join("broken.flac"),
        flac_truncated_comments(&["prompt={\"1\":{\"class_type\":\"KSampler\"}}"]),
    )
    .unwrap();
    // 正常なファイルも並べる。
    fs::write(
        dir.path.join("ok.flac"),
        flac_with_comments(&["prompt={\"1\":{\"class_type\":\"KSampler\"}}"]),
    )
    .unwrap();

    let output = run(&[&dir.path.to_string_lossy()]);
    let out = stdout(&output);
    let err = stderr(&output);
    // 終了コードは未完では変わらない。
    assert!(output.status.success(), "{out}{err}");
    assert!(out.contains("Incomplete scans: 1"), "{out}");
    // 分類が残っているので仕分けまで行う。
    assert!(dir.path.join("comfyui_audio/broken.flac").is_file(), "{out}");
    assert!(dir.path.join("comfyui_audio/ok.flac").is_file(), "{out}");
    assert!(out.contains("  -> ComfyUI: 2"), "{out}");
}

/// 出力フォルダ自体への別名リンクを入力・走査しても中身を収集しない（除外を突破しない）。
#[test]
fn alias_links_to_output_folders_are_not_collected() {
    let dir = TempDir::new();
    let output = dir.path.join("comfyui_img");
    fs::create_dir_all(&output).unwrap();
    fs::write(
        output.join("inside.png"),
        b"\x89PNG\r\n\x1a\n",
    )
    .unwrap();
    let alias = dir.path.join("alias");
    let created = {
        #[cfg(windows)]
        {
            Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&alias)
                .arg(&output)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&output, &alias).is_ok()
        }
    };
    if !created {
        eprintln!("skipped: cannot create a link on this environment");
        return;
    }

    // リンク自体を入力にしても、走査しても収集しない。
    let direct = run(&[&alias.to_string_lossy()]);
    let direct_out = stdout(&direct);
    assert!(direct.status.success(), "{}", stderr(&direct));
    assert!(direct_out.contains("Found 0 files."), "{direct_out}");

    let parent = dir.path.clone();
    let scanned = run(&[&parent.to_string_lossy()]);
    let scanned_out = stdout(&scanned);
    assert!(scanned.status.success(), "{}", stderr(&scanned));
    assert!(scanned_out.contains("Found 0 files."), "{scanned_out}");
}

/// 旧フォルダ移行で派生名フォルダ（動画・音声の仕分け先）は移動せず旧フォルダ内に残す。
#[test]
fn legacy_migration_leaves_derived_folders_in_place() {
    let dir = TempDir::new();
    let legacy = dir.path.join("webui_image");
    fs::create_dir_all(legacy.join("comfyui_video")).unwrap();
    fs::write(
        legacy.join("comfyui_video/clip.mp4"),
        mp4_with_mdta("prompt", "{\"1\":{\"class_type\":\"KSampler\"}}"),
    )
    .unwrap();
    // 旧フォルダ直下の画像は従来どおり移行される。
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&[0u8; 32]);
    fs::write(legacy.join("photo.png"), &png).unwrap();

    let output = run(&[&dir.path.to_string_lossy()]);
    assert!(output.status.success(), "{}", stderr(&output));

    // 直下の画像は移行されている（移行が no-op でも通るテストにしない）。
    assert!(
        dir.path.join("webui_img/photo.png").is_file(),
        "the legacy file must be migrated"
    );
    // 派生名フォルダは移行されず旧フォルダ内に残る。
    assert!(
        legacy.join("comfyui_video/clip.mp4").is_file(),
        "the derived folder must stay in the legacy folder"
    );
    assert!(
        !dir.path.join("webui_img/comfyui_video").exists(),
        "the derived folder must not be merged into the current output folder"
    );
}

/// 旧フォルダへの別名リンクを走査しても、実パス側で移行され中身を取りこぼさない。
#[test]
fn alias_links_to_legacy_folders_are_migrated_on_the_real_path() {
    let dir = TempDir::new();
    let legacy = dir.path.join("webui_image");
    fs::create_dir_all(&legacy).unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&[0u8; 32]);
    fs::write(legacy.join("photo.png"), &png).unwrap();
    let alias = dir.path.join("alias");
    let created = {
        #[cfg(windows)]
        {
            Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&alias)
                .arg(&legacy)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&legacy, &alias).is_ok()
        }
    };
    if !created {
        eprintln!("skipped: cannot create a link on this environment");
        return;
    }

    // リンク自体を入力にしても、移行は実パス側で行う。
    let output = run(&[&alias.to_string_lossy()]);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    assert!(
        dir.path.join("webui_img/photo.png").is_file(),
        "the real legacy folder must be migrated: {out}"
    );
}

/// 旧名を持つ別名リンク（webui_image -> 通常フォルダ）では、リンク先を移行しない。
#[test]
fn a_legacy_named_alias_to_a_normal_folder_is_not_migrated() {
    let dir = TempDir::new();
    let normal = dir.path.join("normal");
    fs::create_dir_all(&normal).unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&[0u8; 32]);
    fs::write(normal.join("photo.png"), &png).unwrap();
    let legacy_named = dir.path.join("webui_image");
    let created = {
        #[cfg(windows)]
        {
            Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&legacy_named)
                .arg(&normal)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&normal, &legacy_named).is_ok()
        }
    };
    if !created {
        eprintln!("skipped: cannot create a link on this environment");
        return;
    }

    let output = run(&[&legacy_named.to_string_lossy()]);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    // 実パス側は通常フォルダなので移行されず、中身が普通に収集される。
    assert!(normal.join("photo.png").is_file(), "{out}");
    assert!(
        !dir.path.join("webui_img").exists(),
        "the link target must not be migrated: {out}"
    );
}

/// 直接入力の除外は `Excluded` に数える（派生名フォルダ配下のファイル・フォルダ）。
#[test]
fn direct_inputs_inside_output_folders_are_excluded_and_counted() {
    let dir = TempDir::new();
    let output = dir.path.join("comfyui_img");
    fs::create_dir_all(&output).unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&[0u8; 32]);
    fs::write(output.join("inside.png"), &png).unwrap();

    let output_log = run(&[
        &output.join("inside.png").to_string_lossy(),
        &output.to_string_lossy(),
    ]);
    let out = stdout(&output_log);
    assert!(output_log.status.success(), "{out}{}", stderr(&output_log));
    assert!(out.contains("Found 0 files."), "{out}");
    assert!(
        out.contains("Excluded (output folder / unsupported): 2"),
        "{out}"
    );
}

/// 旧フォルダ内のファイルを直接指定すると、移行してから除外する（仕分けはしない）。
#[test]
fn a_direct_file_inside_the_legacy_folder_is_migrated_then_excluded() {
    let dir = TempDir::new();
    let legacy = dir.path.join("webui_image");
    fs::create_dir_all(&legacy).unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&[0u8; 32]);
    fs::write(legacy.join("inner.png"), &png).unwrap();

    let output = run(&[&legacy.join("inner.png").to_string_lossy()]);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    assert!(out.contains("Found 0 files."), "{out}");
    assert!(
        out.contains("Excluded (output folder / unsupported): 1"),
        "{out}"
    );
    // 移行は実行されている。
    assert!(dir.path.join("webui_img/inner.png").is_file(), "{out}");
}

/// 未完でも分類が付かないファイルは SkippedNoMetadata に計上し、未完件数にも数える。
#[test]
fn incomplete_file_without_classification_is_counted_as_skipped() {
    let dir = TempDir::new();
    // 生成キーを持たない未完 FLAC（レコードは空、完了フラグ無しで末尾）。
    fs::write(dir.path.join("anonymous.flac"), flac_truncated_comments(&[])).unwrap();

    let output = run(&[&dir.path.to_string_lossy()]);
    let out = stdout(&output);
    let err = stderr(&output);
    // 未完は終了コードに影響しない。
    assert!(output.status.success(), "{out}{err}");
    assert!(out.contains("Found 1 files."), "{out}");
    assert!(out.contains("Incomplete scans: 1"), "{out}");
    assert!(out.contains("  -> Skipped (no metadata): 1"), "{out}");
    assert!(out.contains("  -> Errors: 0"), "{out}");
}

/// 未完でも分類が確定し、戻し先に同名がある場合は DestConflict に計上し、未完件数にも数える。
#[test]
fn incomplete_file_with_a_destination_conflict_is_counted() {
    let dir = TempDir::new();
    let destination = dir.path.join("comfyui_audio");
    fs::create_dir_all(&destination).unwrap();
    // 戻し先に同名のファイルを先に置いて衝突させる。
    fs::write(destination.join("broken.flac"), b"existing").unwrap();
    fs::write(
        dir.path.join("broken.flac"),
        flac_truncated_comments(&["prompt={\"1\":{\"class_type\":\"KSampler\"}}"]),
    )
    .unwrap();

    let output = run(&[&dir.path.to_string_lossy()]);
    let out = stdout(&output);
    let err = stderr(&output);
    // 衝突はスキップ扱い（終了コードは 0）。
    assert!(output.status.success(), "{out}{err}");
    assert!(out.contains("Incomplete scans: 1"), "{out}");
    assert!(out.contains("  -> Skipped (dest conflict): 1"), "{out}");
    assert!(out.contains("  -> Skipped (no metadata): 0"), "{out}");
    // 既存ファイルは上書きされない。
    assert_eq!(fs::read(destination.join("broken.flac")).unwrap(), b"existing");
}

/// 未完でも分類が確定し、仕分け先フォルダを作れない場合は DestUnavailable に計上し、
/// 未完件数にも数える（終了コードは 1）。
#[test]
fn incomplete_file_with_an_unavailable_destination_is_counted() {
    let dir = TempDir::new();
    // 仕分け先と同名のファイルを置き、フォルダ作成を失敗させる。
    fs::write(dir.path.join("comfyui_audio"), b"not a directory").unwrap();
    fs::write(
        dir.path.join("broken.flac"),
        flac_truncated_comments(&["prompt={\"1\":{\"class_type\":\"KSampler\"}}"]),
    )
    .unwrap();

    let output = run(&[&dir.path.to_string_lossy()]);
    let out = stdout(&output);
    let err = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{out}{err}");
    assert!(out.contains("Incomplete scans: 1"), "{out}");
    assert!(out.contains("  -> Dest unavailable: 1"), "{out}");
    assert!(out.contains("  -> Errors: 0"), "{out}");
    // ファイルは動かず、元の場所に残る。
    assert!(dir.path.join("broken.flac").is_file());
}

/// リンクファイルの直接指定はリンク名で拡張子を判定する（走査経路と揃える）。
#[test]
fn a_direct_link_is_filtered_by_its_link_name() {
    let dir = TempDir::new();
    // 実体は対象外拡張子（.bin）、リンク名は対象拡張子（.png）。
    let real = dir.path.join("data.bin");
    fs::write(
        &real,
        flac_with_comments(&["prompt={\"1\":{\"class_type\":\"KSampler\"}}"]),
    )
    .unwrap();
    let link = dir.path.join("track.png");
    let created = {
        #[cfg(windows)]
        {
            Command::new("cmd")
                .args(["/C", "mklink"])
                .arg(&link)
                .arg(&real)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&real, &link).is_ok()
        }
    };
    if !created {
        eprintln!("skipped: cannot create a link on this environment");
        return;
    }

    let output = run(&[&link.to_string_lossy()]);
    let out = stdout(&output);
    assert!(output.status.success(), "{out}{}", stderr(&output));
    assert!(out.contains("Found 1 files."), "{out}");
    // 実体は実形式で判定され、実ファイル名のまま音声フォルダへ移る。
    assert!(dir.path.join("comfyui_audio/data.bin").is_file(), "{out}");
}

/// 旧フォルダ内ファイルの直接指定で移行に失敗したら、警告を出して collection error に数える。
#[test]
fn a_failed_migration_for_a_direct_legacy_file_is_reported() {
    let dir = TempDir::new();
    let legacy = dir.path.join("webui_image");
    fs::create_dir_all(&legacy).unwrap();
    fs::write(legacy.join("inner.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    // 移行先を通常ファイルとして塞ぐ（移行は失敗する）。
    fs::write(dir.path.join("webui_img"), b"not a directory").unwrap();

    let output = run(&[&legacy.join("inner.png").to_string_lossy()]);
    let out = stdout(&output);
    let err = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{out}{err}");
    assert!(
        err.contains("Could not migrate existing output folders (continuing)"),
        "{err}"
    );
    assert!(out.contains("  -> Collection errors: 1"), "{out}");
    assert!(out.contains("  -> Excluded (output folder / unsupported): 1"), "{out}");
}

/// 旧フォルダ直下の、派生名と同名の「通常ファイル」は移行する（残置は派生名フォルダのみ）。
#[test]
fn a_file_named_like_a_derived_folder_is_migrated() {
    let dir = TempDir::new();
    let legacy = dir.path.join("webui_image");
    fs::create_dir_all(&legacy).unwrap();
    fs::write(legacy.join("comfyui_video"), b"plain file").unwrap();

    let output = run(&[&dir.path.to_string_lossy()]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        dir.path.join("webui_img/comfyui_video").is_file(),
        "a plain file with a derived name must be migrated"
    );
}

/// 旧フォルダ内の派生名フォルダへのリンクは、移行先が無くても残置する。
#[test]
fn a_link_to_a_derived_folder_is_left_in_the_legacy_folder() {
    let dir = TempDir::new();
    let derived = dir.path.join("comfyui_video");
    fs::create_dir_all(&derived).unwrap();
    fs::write(derived.join("clip.mp4"), b"x").unwrap();
    let legacy = dir.path.join("webui_image");
    fs::create_dir_all(&legacy).unwrap();
    // 陽性対照: 通常ファイルは移行される（移行が丸ごと no-op でも通るテストにしない）。
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&[0u8; 32]);
    fs::write(legacy.join("photo.png"), &png).unwrap();
    let alias = legacy.join("alias");
    let created = {
        #[cfg(windows)]
        {
            Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&alias)
                .arg(&derived)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&derived, &alias).is_ok()
        }
    };
    if !created {
        eprintln!("skipped: cannot create a link on this environment");
        return;
    }

    let output = run(&[&dir.path.to_string_lossy()]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        dir.path.join("webui_img/photo.png").is_file(),
        "the plain file must be migrated"
    );
    // リンクは旧フォルダ内に残り、移行先へは移動しない。
    assert!(
        fs::symlink_metadata(&alias).is_ok(),
        "the derived-folder link must stay"
    );
    assert!(
        fs::symlink_metadata(dir.path.join("webui_img/alias")).is_err(),
        "the link must not be moved to the destination"
    );
}

/// 戻し先への作成後に元ファイルを削除できない未完ファイルは、SortedWithWarning に計上し
/// 未完件数にも数える（終了コードは 1）。
#[cfg(windows)]
#[test]
fn an_incomplete_file_with_a_source_removal_failure_is_counted() {
    let dir = TempDir::new();
    let source = dir.path.join("broken.flac");
    fs::write(
        &source,
        flac_truncated_comments(&["prompt={\"1\":{\"class_type\":\"KSampler\"}}"]),
    )
    .unwrap();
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
    let output = run(&[&dir.path.to_string_lossy()]);
    let _ = Command::new("icacls")
        .arg(&source)
        .args(["/remove:d", &user])
        .output();

    let out = stdout(&output);
    assert_eq!(output.status.code(), Some(1), "{out}{}", stderr(&output));
    assert!(out.contains("Incomplete scans: 1"), "{out}");
    assert!(
        out.contains("  -> (warning) Source not removed: 1"),
        "{out}"
    );
    assert!(out.contains("  -> ComfyUI: 1"), "{out}");
}

/// 旧フォルダとそれへの別名リンクが同居しても、走査順に依らず移行成功・エラーなしになる。
#[test]
fn a_legacy_folder_and_its_alias_do_not_depend_on_walk_order() {
    for alias_name in ["aalias", "zalias"] {
        let dir = TempDir::new();
        let legacy = dir.path.join("webui_image");
        fs::create_dir_all(&legacy).unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&[0u8; 32]);
        fs::write(legacy.join("photo.png"), &png).unwrap();
        let alias = dir.path.join(alias_name);
        let created = {
            #[cfg(windows)]
            {
                Command::new("cmd")
                    .args(["/C", "mklink", "/J"])
                    .arg(&alias)
                    .arg(&legacy)
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false)
            }
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&legacy, &alias).is_ok()
            }
        };
        if !created {
            eprintln!("skipped: cannot create a link on this environment");
            return;
        }

        let output = run(&[&dir.path.to_string_lossy()]);
        let out = stdout(&output);
        let err = stderr(&output);
        assert!(output.status.success(), "{alias_name}: {out}{err}");
        assert!(
            out.contains("  -> Collection errors: 0"),
            "{alias_name}: {out}{err}"
        );
        assert!(
            dir.path.join("webui_img/photo.png").is_file(),
            "{alias_name}: the legacy folder must be migrated: {out}"
        );
    }
}

/// 旧フォルダ内の、派生名と同名の「通常ファイル」へのリンクは移行する（残置はフォルダのみ）。
#[test]
fn a_link_to_a_plain_file_with_a_derived_name_is_migrated() {
    let dir = TempDir::new();
    let plain = dir.path.join("comfyui_video");
    fs::write(&plain, b"plain file").unwrap();
    let legacy = dir.path.join("webui_image");
    fs::create_dir_all(&legacy).unwrap();
    let alias = legacy.join("alias");
    let created = {
        #[cfg(windows)]
        {
            // ファイルへのシンボリックリンクは権限が要る。作れない環境はスキップする。
            Command::new("cmd")
                .args(["/C", "mklink"])
                .arg(&alias)
                .arg(&plain)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&plain, &alias).is_ok()
        }
    };
    if !created {
        eprintln!("skipped: cannot create a file link on this environment");
        return;
    }

    let output = run(&[&dir.path.to_string_lossy()]);
    assert!(output.status.success(), "{}", stderr(&output));
    // リンクは移行先へ動き、リンクのまま元のファイルを指す。旧位置には残らない。
    let moved = dir.path.join("webui_img/alias");
    let moved_metadata = fs::symlink_metadata(&moved).expect("the link must be migrated");
    assert!(
        moved_metadata.file_type().is_symlink(),
        "the moved entry must still be a link"
    );
    assert_eq!(
        fs::read_link(&moved).unwrap(),
        plain,
        "the moved link must still point at the original file"
    );
    assert!(
        fs::symlink_metadata(&alias).is_err(),
        "the link must not remain in the legacy folder"
    );
}

/// ジャンクションを作る（作成できない環境では false）。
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

/// 親フォルダ自体がリンク経由で到達しても、旧フォルダと別名リンクの同居でエラーにしない。
#[cfg(windows)]
#[test]
fn a_legacy_folder_reached_through_a_link_parent_is_handled() {
    let dir = TempDir::new();
    let group = dir.path.join("group");
    let legacy = group.join("webui_image");
    fs::create_dir_all(&legacy).unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&[0u8; 32]);
    fs::write(legacy.join("photo.png"), &png).unwrap();
    let alias = group.join("alias");
    if !make_junction(&alias, &legacy) {
        eprintln!("skipped: cannot create a junction on this environment");
        return;
    }
    // リンク名を `group` より前にして、リンク経由の列挙を先に走らせる。
    let group_link = dir.path.join("agroup_link");
    if !make_junction(&group_link, &group) {
        eprintln!("skipped: cannot create a junction on this environment");
        return;
    }

    let output = run(&[&dir.path.to_string_lossy()]);
    let out = stdout(&output);
    let err = stderr(&output);
    assert!(output.status.success(), "{out}{err}");
    assert!(out.contains("  -> Collection errors: 0"), "{out}{err}");
    assert!(group.join("webui_img/photo.png").is_file(), "{out}");
}

/// 別名リンクの指す先に `.` / `..` が含まれても二重到達として扱う。
#[cfg(windows)]
#[test]
fn aliases_with_dotted_targets_are_handled() {
    for alias_name in ["adot", "zdot"] {
        let dir = TempDir::new();
        let legacy = dir.path.join("webui_image");
        fs::create_dir_all(&legacy).unwrap();
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&[0u8; 32]);
        fs::write(legacy.join("photo.png"), &png).unwrap();
        // 相対（`.` を含む）ターゲットのジャンクション。
        let created = Command::new("cmd")
            .current_dir(&dir.path)
            .args(["/C", "mklink", "/J"])
            .arg(alias_name)
            .arg(".\\webui_image")
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false);
        if !created {
            eprintln!("skipped: cannot create a junction on this environment");
            return;
        }

        let output = run(&[&dir.path.to_string_lossy()]);
        let out = stdout(&output);
        let err = stderr(&output);
        assert!(output.status.success(), "{alias_name}: {out}{err}");
        assert!(
            out.contains("  -> Collection errors: 0"),
            "{alias_name}: {out}{err}"
        );
        assert!(
            dir.path.join("webui_img/photo.png").is_file(),
            "{alias_name}: {out}"
        );
    }
}

/// 別名リンクの連鎖（alias2 -> alias -> 旧フォルダ）でも二重到達として扱う。
#[cfg(windows)]
#[test]
fn chained_aliases_are_handled() {
    let dir = TempDir::new();
    let legacy = dir.path.join("webui_image");
    fs::create_dir_all(&legacy).unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&[0u8; 32]);
    fs::write(legacy.join("photo.png"), &png).unwrap();
    let first = dir.path.join("adot");
    if !make_junction(&first, &legacy) {
        eprintln!("skipped: cannot create a junction on this environment");
        return;
    }
    let second = dir.path.join("zchain");
    if !make_junction(&second, &first) {
        eprintln!("skipped: cannot create a junction on this environment");
        return;
    }

    let output = run(&[&dir.path.to_string_lossy()]);
    let out = stdout(&output);
    let err = stderr(&output);
    assert!(output.status.success(), "{out}{err}");
    assert!(out.contains("  -> Collection errors: 0"), "{out}{err}");
    assert!(dir.path.join("webui_img/photo.png").is_file(), "{out}");
}

/// 移行に失敗したとき、旧フォルダと別名リンクの両到達で二重に計上しない。
#[cfg(windows)]
#[test]
fn a_failed_migration_is_counted_once() {
    let dir = TempDir::new();
    let legacy = dir.path.join("webui_image");
    fs::create_dir_all(&legacy).unwrap();
    fs::write(legacy.join("inner.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    // 移行先を通常ファイルとして塞ぐ（移行は失敗する）。
    fs::write(dir.path.join("webui_img"), b"not a directory").unwrap();
    let alias = dir.path.join("alias");
    if !make_junction(&alias, &legacy) {
        eprintln!("skipped: cannot create a junction on this environment");
        return;
    }

    let output = run(&[&dir.path.to_string_lossy()]);
    let out = stdout(&output);
    let err = stderr(&output);
    assert_eq!(output.status.code(), Some(1), "{out}{err}");
    assert!(out.contains("  -> Collection errors: 1"), "{out}{err}");
}

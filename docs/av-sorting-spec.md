# sdMetaImageSorter fast_meta v3.0.0 追随・全種別仕分け 仕様（実装記録）

対象: sorter 3.0.0（fast_meta v3.0.0）。動画・音声・音楽・GIF を仕分け対象に追加する。

## 0. 前提と決定事項

- fast_meta を v2.3.0 → v3.0.0 へ更新し、動画・音声・GIF（AV）を仕分け対象に加える。
  理由: AI 動画生成では音楽・音声が同時に生成され個別ファイルにもなるため、機能として
  全種別を仕分け・整理する。
- 仕分け先は**種別**で分ける。GIF = `_img`、動画 = `_video`、音声 = `_audio`。
  フォルダ名は画像用名から派生する（`comfyui_img` → `comfyui_video` 等）。
- **sd_meta_cleanup は変更しない**。`src/bin/sd_meta_cleanup/**` と `src/common.rs` は
  diff ゼロ。cleanup の `--version` 表示だけはパッケージ版に追随して 3.0.0 になる（許容）。
- 未完スキャンでも分類が確定すれば仕分ける。`av-fallback-unproven` は弱シグナルとして隔離。
- 生成元が特定できるキーだけ強シグナル。`positiveprompt` 等は分類しない。
  comment 系は本文判定のみ。
- 対象拡張子: `gif`/`mp4`/`mov`/`m4v`/`mkv`/`webm`/`m4a`/`flac`/`ogg`/`opus`/`mp3`/`wav`/
  `aiff`/`aif` を追加。種別は拡張子ではなく実形式（`ScanOutcome.format`）で判定する。
- 既知の制限: `m4b`/`oga`/`mka` は対象外。AIFC は形式判定対象外。種別はコンテナ形式で
  決まるため音声のみの WebM/MP4 は `_video` に入る。Ogg コンテナの FLAC 等は仕分けられない。
  非準拠 ID3v2.4 の復旧経路で回収したレコードは unproven 印が付かない。

## 1. 依存・バージョン

- `Cargo.toml`: fast_meta tag `v3.0.0`。`Cargo.lock` 更新。
- sorter バージョン 3.0.0（`Cargo.toml` の package version と `main.rs` の clap version、
  統合テストのバージョン assert）。
- 画像形式の挙動は fast_meta 側で不変（常に Complete）。既存 classifier フィクスチャの
  期待値は変更しない。
- README の対応形式・仕分け先・既知の制限を更新。CLI 表示は `Found {} files.`。

## 2. 対象拡張子と収集（sorter 本体のみ）

- 拡張子リストは sorter 本体（`src/media.rs`）に閉じる。`common.rs` は変更しない。
  直接指定ファイル / リンク先ファイル / 走査ファイルの 3 経路すべてに適用する。
- 追加拡張子の照合は大小不問。
- 出力フォルダ除外: 派生 15 名（5 分類 × 3 種別）の**完全一致**（大小不問）で除外する。
  末尾一致では除外しない。接続先は走査・直接指定ファイルの祖先判定・旧フォルダ移行の
  停止判定・フォルダ入力の祖先判定・リンク先実パスの祖先判定。
- 直接入力（ファイル／フォルダ／リンク）の除外は `excluded` に数える（フォルダは 1 件）。
  除外判定は移行より前に置き、派生フォルダ配下の指定では移行副作用を実行しない。
  例外として旧フォルダ `webui_image` 内の**対象拡張子のファイル**は「移行してから除外」し、
  移行の失敗は通常経路と同じく警告と収集エラーにする（対象外拡張子は移行せず除外）。
  走査経由の除外は数えない（現行維持）。
- 旧フォルダとそれへの別名リンクが同居しても、移行で消えた実パスは二重到達として扱い、
  走査順に依らず収集エラーにしない。判定は「親を実パスへ解決した同一性キー」で行い、
  親フォルダがリンク経由で到達する場合・リンク先に `.` / `..` を含む場合・リンクの連鎖も
  同じに扱う。同一原因の移行失敗は 1 件だけ計上する。
- リンク経由ファイルの拡張子判定はリンク名基準（走査経路と同じ）。移行範囲と祖先判定は
  実パス側。
- リンクはリンク先実パスを保持し、実ファイルを移す（リンク自体は残す）。重複排除も実パス基準。
- 祖先判定は `canonicalize` 基準（失敗は収集エラー）。
- 旧フォルダ移行: 派生名フォルダは移行せず旧フォルダ内に残す。派生名を子孫に含む旧フォルダは
  rename せず展開マージに倒し、非空で残る旧フォルダ・中間フォルダの `remove_dir` 失敗は
  エラーにしない。
- `.avif` かつ形式 `Mp4` のときだけ種別を画像とする（拡張子は大小不問。リンクは実パス基準）。

## 3. 種別判定とフォルダ名派生

- `format` → 種別: Png/Jpeg/Webp/Gif = 画像、Mp4/Mov/Mkv/Webm = 動画、
  M4a/Flac/Mp3/Opus/Vorbis/Wav/Aiff = 音声。
- `format = None` は仕分けない（集計は SkippedNoMetadata、未完件数には数えない）。
- 拡張子と実形式が食い違う場合は実形式の種別フォルダへ（例外は上記 `.avif`）。
- フォルダ名派生: 画像用名の末尾 `_img`（大小不問）を `_video` / `_audio` に置換。
  `_img` で終わらないカスタム名は末尾に付加する。
- 分類（TargetType 6 値）は種別で増やさない。行き先は分類 × 種別の直積。
- 派生 15 名の相互相異と旧名 `webui_image` との衝突を開始前に検証し、衝突は開始前エラー。

## 4. AV レコードの分類（classifier.rs）

### 4.1 cleanup 隔離

- AV 経路は既定オフ。sorter 本体だけが `ClassifierSink::with_av()` で有効化する。
- AV 無効時は AV Source（Mp4Meta/Mp4Legacy/Mp4Xmp/MatroskaTag/FlacComment/OggComment/
  Id3/RiffInfo/GifComment/GifXmp）のレコードを unproven 判定より前にすべて無視する。
- 画像 Source の経路は変えない（既存フィクスチャ全件一致で固定）。

### 4.2 keyword 正規化と対応表

- 正規化は AV Source のみ。Mp4Meta は leaf 化（最後の `.` 以降）＋完全一致。
  Id3 / Mp4Meta は正規形の小文字（`dream` / `comment` / `description` / `software`）も
  資本化別名と同じに扱う（XMP 由来の小文字キーは既存アームのみで無効）。
  FlacComment / OggComment / MatroskaTag は小文字化して照合。Id3 / Mp4Meta は完全一致
  （`Dream` / `Software` / `Comment` / `Description` の別名を受ける）。
  RiffInfo は FourCC を大小不問（ICMT のみ有効。ISFT はエンコーダ名で不使用）。
  Mp4Legacy/Mp4Meta の `©xxx` は後ろ 3 文字を大小不問（©cmt / ©des / ©swr）。
  GifComment は `comment` 固定。
- 強シグナル: `prompt`（JSON オブジェクトのみ）/ `workflow` / `generation_data` /
  `comfy_workflow` → ComfyUI。`parameters` → WebUI（本文に `"sui_image_params"` を含めば
  SwarmUI も）。`sui_image_params` / `sui_extra_data` → SwarmUI。
  `invokeai_metadata` / `sd-metadata` / `invokeai_workflow` / `invokeai_graph` → InvokeAI。
  `dream`（値検証通過のみ）→ InvokeAI。`use_stable_diffusion_model` → WebUI。
  `aipromptinformation`（非空）/ `digitalsourcetype`（trainedAlgorithmicMedia 含有）→ WebUI。
- 分類しない生成キー: `positiveprompt` / `negativeprompt` / `uc` /
  `generationparameters` / `ai_prompt`。`model` / `usercomment` / `creatortool` 等も不使用。
- comment 系（`comment` / `©cmt` / `ICMT` / `COMM`・`COM` / `description` / `©des`）は
  本文の `Steps:` / `Negative prompt:` のみで判定。両マーカー = 中シグナル、片方 = 弱票。
  NovelAI 設定 JSON でも強シグナルにはしない。
- software 系（`software` / `©swr`）は AI ツール名照合のみ。NovelAI 名 = 強、
  他 AI 名 = 中、AI 名でなければ分類しない。`ISFT` / `TSSE` / `TSS` / encoder / vendor /
  writingapp / muxingapp は不使用。
- Mp4Xmp / GifXmp は既存 XMP アームと同じ判定（CreatorTool / AIPromptInformation /
  DigitalSourceType / UserComment / ImageDescription 等）。UserComment は画像 XMP と同様に
  各アームを独立評価する（排他にしない）。AV 対応表は適用しない（小文字キーは無効）。
  例外として `comfy_workflow` / `invokeai_workflow` / `invokeai_graph` は AV 対応表で補う。

### 4.3 値検証

- AV の生成キーは空本文では強シグナルにしない。AV の `prompt` は JSON オブジェクト必須
  （スカラーは強・弱とも不成立）。`workflow` 系は本文非空のみ。
- `detail` のトークンが `bytes=` で始まるバイナリ値レコードは強・弱とも不成立。

### 4.4 av-fallback-unproven の弱シグナル隔離

- `detail` のトークン完全一致で `av-fallback-unproven` を含むレコードは、XMP 由来でも
  強・中シグナルに使わず、方向別の弱票としてのみ数える（AV Source のみが対象）。
- 弱票は意味単位の種類IDで管理し、レコード順序に依存しない集合とする。同義キー
  （`©cmt` と `©des`、`invokeai_metadata` と `sd-metadata`、`parameters` 内 sui と
  `sui_image_params`）は同じ種類IDに畳み、単一レコードで弱複合を自己成立させない。
- 値検証に落ちたレコードは弱票にならない。unproven の `parameters` は弱票のみとし、
  `"sui_image_params"` を含む場合は SwarmUI 方向のみ（WebUI 方向には数えない）、
  含まない場合は WebUI 方向の弱票にする（単独確定させない）。
- 確定規則: 同方向の異なる種類 2 つ以上で確定。ComfyUI 方向は unproven 弱票を含む複合に
  限り確定（証明済みのみでは従来どおり確定しない）。SwarmUI / InvokeAI は異なるキーの
  unproven 弱票 2 種で確定する。
- 弱複合の優先順位は強シグナルに揃える: SwarmUI > InvokeAI > ComfyUI > NovelAI > WebUI。
  別レコードの強・中シグナルが確定する場合はそちらが優先。

## 5. 未完スキャンと集計

- `completion = Incomplete` でも分類が確定すれば仕分ける。
- 未完件数は内訳として `Incomplete scans: {n}` を分類別件数の直後に常時表示する
  （5 種の和の不変条件には入れない）。
- 未完は終了コードに影響させない。
- 結果区分が Sorted / SortedWithWarning / SkippedNoMetadata / DestConflict /
  DestUnavailable のいずれでも、未完フラグが立っていれば数える。スキャンエラー・パニック、
  転送エラー、`format = None` は数えない。

## 6. テスト

- 既存フィクスチャ全件一致（画像分類不変）。既存テスト一式（cleanup 系含む）が通ること。
- AV レコード単位: 正規化（leaf 化・大文字キー・comment が `Comment` アームに入らないこと）、
  追加強シグナル、分類しない生成キー、comment 系の本文判定、software 系と ISFT/TSSE の
  不使用、Mp4Xmp/GifXmp の Draw Things 検証、unproven 隔離（単独 None / 弱複合で確定 /
  ComfyUI 複合）。
- cleanup 隔離: AV 無効 sink に AV レコードを流しても分類なし。`src/bin/sd_meta_cleanup/**`
  と `src/common.rs` の diff ゼロ。
- 種別判定とフォルダ名派生、派生 15 名の衝突検証、出力フォルダ除外。
- 通し統合: 合成コンテナ（MP4 mdta prompt / WebM Matroska workflow / FLAC prompt /
  MP3 TXXX parameters / WAV ICMT 本文判定 / GIF comment 本文判定）で
  収集 → 分類 → 派生フォルダ移動を通す。拡張子の大小・実形式優先・直接指定／リンク経由・
  未完件数の計上と終了コード不変を固定する。
- 弱複合の優先順位（Swarm > Invoke > Comfy > NovelAI > WebUI）とレコード順序に依存しない
  こと、証明済みと unproven の同種票が 1 種類に畳まれることを固定する。
- 未完の計上は区分別に固定する。「レコードが残る形」で切り詰めたコンテナを使い、
  Sorted（移動先まで確認）・SkippedNoMetadata・DestConflict・DestUnavailable の各区分を
  統合テストで確認する。SortedWithWarning の統合テストは **Windows 専用**（`icacls` で
  削除権限を拒否して再現）で、権限を設定できない環境はスキップする。区分に依らず未完が
  1 件として数えられることは `Report::record` の単体テストでも固定する。
- 収集の回帰: 旧フォルダと別名リンクの同居（同一親・リンク経由の親・`.` / `..` を含む
  リンク先・リンクの連鎖）で走査順に依らず収集エラー 0、同一原因の移行失敗は 1 件、
  派生名と同名の通常ファイルへのリンクはリンクのまま移行されることを固定する。
- 派生フォルダ配下の直接指定（ファイル・フォルダ）が移行副作用なしで除外され、`excluded`
  に数えられることを固定する。
- README に旧バージョン表記・`Found.*images` が残らないこと。

## 7. 決定済み未決（U-1〜U-5）

- U-1: sorter は 3.0.0。
- U-2: `_img` で終わらなければ末尾に `_video` / `_audio` を付加。
- U-3: software 系は AI ツール名照合の対象。AI 名でなければ分類に使わない。
- U-4: 集計に未完件数を出す。
- U-5: 合成フィクスチャで完了とし、実ファイル確認は後追い任意。

# SD Meta Image Sorter

**SD Meta Image Sorter** は、AI生成画像（Stable Diffusion WebUI, ComfyUI, NovelAI, SwarmUI, InvokeAIなど）のメタデータを解析し、自動的にフォルダ分けを行うRust製の高速CLIツールです。

本リポジトリは 2 つのバイナリを持ちます。分類と移動の処理は同じコードを共有しています。

* **`sd_meta_sorter.exe`**: 未仕分けの画像を分類フォルダへ仕分ける（通常の使い方）
* **`sd_meta_cleanup.exe`**: 仕分け済みフォルダを洗い直し、誤検知だけを親フォルダへ戻す（[後述](#sd_meta_cleanup誤検知フォルダ整理ツール)）

画像ファイル（PNG, JPG, WEBP, AVIF）に含まれるメタデータをスキャンし、ComfyUI、WebUI、NovelAI、SwarmUI、InvokeAI を判別して整理します。AVIF は現行の解析エンジンが未対応のためスキップされます。

## 特徴

*   **高速動作**: Rust言語と並列処理（Rayon）により、大量の画像も一瞬でスキャン・仕分けします。
*   **インテリジェントな仕分け**:
    *   **ComfyUI**: `comfyui_img` フォルダへ移動
    *   **WebUI**: `webui_img` フォルダへ移動
    *   **NovelAI**: `NovelAI_img` フォルダへ移動
    *   **SwarmUI**: `SwarmUI_img` フォルダへ移動
    *   **InvokeAI**: `InvokeAI_img` フォルダへ移動
    *   **メタデータなし**: 移動せず、そのまま無視（スキップ）
*   **無駄のない動作**: 仕分け対象の画像が見つかった場合のみ、その画像があるフォルダ内にサブフォルダを作成します。空のフォルダは作られません。
*   **ステルス情報**: 内蔵の fast_meta ライブラリが Stealth PNG Info を検出します。構造（JSON のトップレベル）で判別できれば強い証拠として扱い、判別できない本文は
    「存在」「`workflow`／`novelai` の部分一致」という弱い証拠に留めます（弱い証拠だけでは仕分けません）。
*   **旧フォルダの移行**: 整理開始前に従来の `webui_image` を `webui_img` へ移します。同名ファイルがある場合は上書きせず、`__legacy_1` などの連番を付けて残します。
*   **重複の保護**: 整理先に同名の項目がある場合は、上書きせずスキップします。
*   **移動/コピー対応**: デフォルトは「移動」ですが、`--copy` オプションで「複製」も可能です。
*   **安全性**: 整理先の既存ファイルを上書きせず、操作失敗を報告します。

## 判定の原則と既知の制限

- **キー＋値で判定**します。キーの存在（`Comment` がある、`Software` がある）、担体の有無
  （XMP がある）だけでは仕分けません。存在シグナルは全廃済みです。
- 弱い証拠（本文の部分一致、Stealth の存在、Trailing／未証明レコード、COM 片方マーカー）は
  **同じ方向の異なる種類が 2 つ以上**揃ったときだけ確定に使います。単独では仕分けません。
- **分類に使わない担体**（EXIF `Make`／`Artist`／`XPComment`、IPTC Caption、XMP `title`／
  `description`、PNG `Title`／`Source`）は `doc/inventory-261127.md` に棚卸しとして固定して
  います。将来これらを使う場合は値検証を設計してからにしてください。
- **C2PA は未実装**です（`Source::C2pa` は予約のみ）。C2PA の生成宣言だけを持つ画像は
  どのフォルダにも仕分けられません（既知の制限）。
- **16MB 上限**: fast_meta は EXIF／XMP パケットが 16MB を超えると「その担体が 0 件」に
  なります（資源保護のための仕様）。
- **PNG の未証明レコード**: IEND 到達や CRC 接続証明が無いまま拾ったレコードは
  `Source::PngUnproven` として隔離し、弱い証拠としてのみ扱います。

## 動作の仕組み

本ツールは単一の exe で完結して動作します。画像の解析には
[fast_meta](https://github.com/wai55555/checkImageMetadata) v2.3.0 をライブラリとして
プロセス内で呼び出します。`fast_meta.exe` を別途ダウンロードしたり、同じフォルダに
置いたりする必要はありません。

## インストール

リリースページから最新の `sd_meta_sorter.exe` をダウンロードして実行します。

## ビルド方法

Rust 環境（Cargo）と C コンパイラが必要です。fast_meta の既定 feature である
`zlib-ng` がネイティブビルドされるためです。

```bash
git clone https://github.com/your-username/sdMetaImageSorter.git
cd sdMetaImageSorter
cargo build --release --locked
```

ビルドが完了すると `target/release/sd_meta_sorter.exe` と
`target/release/sd_meta_cleanup.exe` が生成されます。

## 使い道

### 基本的な使い方

フォルダパス、または画像ファイルをドラッグ＆ドロップ（引数指定）して実行します。

```powershell
# フォルダを指定（中の画像をすべて処理）
.\sd_meta_sorter.exe "C:\Path\To\Images"

# 複数のファイルを指定
.\sd_meta_sorter.exe image1.png image2.png
```

### オプション

```text
Usage: sd_meta_sorter.exe [OPTIONS] <INPUTS>...

Arguments:
  <INPUTS>...    入力ファイルまたはディレクトリへのパス

Options:
  -c, --comfy-dir-name <NAME>    ComfyUI用フォルダ名 (デフォルト: comfyui_img)
  -w, --webui-dir-name <NAME>    WebUI用フォルダ名 (デフォルト: webui_img)
  -n, --novelai-dir-name <NAME>  NovelAI用フォルダ名 (デフォルト: NovelAI_img)
  -s, --swarm-dir-name <NAME>    SwarmUI用フォルダ名 (デフォルト: SwarmUI_img)
  -i, --invoke-dir-name <NAME>   InvokeAI用フォルダ名 (デフォルト: InvokeAI_img)
      --copy                     ファイルを移動せず、コピーする
  -h, --help                     ヘルプを表示
  -V, --version                  バージョンを表示 (2.0.1b)
```

整理先フォルダ名を変更した場合も、次回実行時の走査からそのフォルダは除外されます。

### 実行例

**例：元ファイルを残したまま、コピーして仕分けたい場合**

```powershell
.\sd_meta_sorter.exe "C:\Images" --copy
```

## sd_meta_cleanup（誤検知フォルダ整理ツール）

`sd_meta_cleanup.exe` は、**sorter が作った仕分け済みフォルダを洗い直す**逆操作のツールです。
旧版の sorter が弱い条件で誤って仕分けた画像を、sorter v2 と同じ分類で再判定して
親フォルダへ戻し、空になった仕分けフォルダを削除します。

* 戻すのは **誤検知（分類なし）** と **誤配置（フォルダ名と分類の不一致）** だけです。
  正しく仕分けられているファイルは動かしません。
* 戻し先は常に**親フォルダ**です。正しいフォルダへ直接移したり、戻したファイルを
  仕分け直したりはしません。再仕分けは親フォルダに対して `sd_meta_sorter.exe` を
  実行してください。
* 上書きはしません。戻し先に同名があるファイルはその場に残し、衝突として報告します。

### 使い方（Everything でフォルダを集めて D&D）

1. Everything（voidtools）で仕分け済みフォルダを検索します。例: `*_img`、`*_image`
   （フォルダのみに絞り込む設定と併用してください。検索修飾子の書式は Everything の
   バージョン・設定で異なるため、実際に列挙されることを確認してから使ってください）
2. 検索結果からフォルダを選択し、`sd_meta_cleanup.exe` のアイコンへドラッグ＆ドロップします
   （エクスプローラーからの D&D でも同じです）
3. フォルダごとの結果と全体サマリが表示されます。空になったフォルダは削除されます

> **コマンドライン長の制約**: exe への D&D はコマンドライン引数として渡るため、Windows の
> コマンドライン長上限（32,767 文字）の制約を受けます。長いパスを数百件まとめて落とすと
> 起動自体ができない場合があります。その場合はフォルダ群を複数回に分けて D&D してください。
> 本ツール側でこの上限を回避する手段はありません。

### 安全な進め方（コピーで dry-run → 本実行）

実フォルダでいきなり実行せず、**コピーに対して `--dry-run`** を実行して戻し予定の一覧を
目視確認してから本実行してください。

```powershell
# 1. 実フォルダをコピーしておく（例: D:\Images → D:\Images_copy）

# 2. コピーに対して判定だけを行う（移動も削除もしない）
.\sd_meta_cleanup.exe --dry-run "D:\Images_copy\webui_img"

# 3. 戻し予定の一覧が目視と合っていれば、実フォルダに対して本実行する
.\sd_meta_cleanup.exe "D:\Images\webui_img"
```

同一のファイルシステム状態から開始した場合、dry-run の判定・衝突予測・削除予定は
本実行の結果と一致します（処理中に外部からファイルが増減した場合や、ロック等で
dry-run では予測できない移動失敗は除きます）。

### オプション

```text
Usage: sd_meta_cleanup.exe [OPTIONS] <FOLDER>...

Arguments:
  <FOLDER>...    仕分け済みフォルダ（複数可。D&D で渡される）

Options:
  -c, --comfy-dir-name <NAME>    ComfyUI 用フォルダ名（既定名に追加の対応名として扱う）
  -w, --webui-dir-name <NAME>    WebUI 用フォルダ名（既定名・旧名に追加の対応名として扱う）
  -n, --novelai-dir <NAME>       NovelAI 用フォルダ名（既定名に追加の対応名として扱う）
  -s, --swarm-dir-name <NAME>    SwarmUI 用フォルダ名（既定名に追加の対応名として扱う）
  -i, --invoke-dir-name <NAME>   InvokeAI 用フォルダ名（既定名に追加の対応名として扱う）
      --dry-run                  判定と報告のみ。移動・削除をしない
      --keep-empty-folders       空になってもフォルダを削除しない
  -h, --help                     ヘルプを表示
  -V, --version                  バージョンを表示
```

フォルダ名オプション（`-c` / `-w` / `-n` / `-s` / `-i`）は sorter と意味論が異なり、
既定名・旧名の対応を**置き換えず追加**します。既定名の時代とカスタム名の時代の
フォルダが混在していても、両方が同じ分類として扱われます。

### 判定の対応表

| 分類 | 既定のフォルダ名 | 旧名 |
|---|---|---|
| ComfyUI | `comfyui_img` | ― |
| WebUI | `webui_img` | `webui_image` |
| NovelAI | `NovelAI_img` | ― |
| SwarmUI | `SwarmUI_img` | ― |
| InvokeAI | `InvokeAI_img` | ― |

* フォルダ名の照合は大小文字を区別しません。
* 上表に対応付けできない `_img` / `_image` フォルダは「対応付けなし」として扱い、
  **メタデータなし（分類なし）のファイルだけ**を戻します。AI 由来と判定された
  ファイルは、正しい行き先か判断できないため残します。
* 上表に無い名前を使っている場合は、`-c` などのオプションで追加してください。

### 終了コード

| コード | 意味 |
|---|---|
| 0 | 正常終了（警告のみの場合は 0） |
| 1 | ファイル単位／フォルダ単位のエラー、または衝突スキップがあった |
| 2 | 実行しなかった（引数なし、オプションの誤り、対象フォルダが 0 件） |

### 既知の制限

* **壊れた画像・0 バイトのファイル**は「エラー」として数え、移動しません。そのフォルダは
  残留ありとして削除されません（無言で親フォルダへ戻すことはしません）。
* **画像以外のファイル**（同名の `.txt` / `.json` など）は戻しません。残るため、
  そのフォルダは削除されません。
* **AVIF** は解析エンジンが未対応のため常に「メタデータなし」と判定され、親フォルダへ
  戻ります（旧 sorter でも仕分け対象にならなかった経緯と整合します）。
* **入れ子の入力**（親と子の仕分けフォルダを同時に渡す）でも、戻しは 1 階層だけです。
  子から戻ったファイルが祖父フォルダまで上がることはありません。
* **大小文字を区別するファイルシステム**で同じフォルダに `A.png` と `a.png` が共存する
  場合、残留件数の表示が実際より少なくなることがあります（衝突判定は大小文字を区別
  しないため、Windows では発生しません）。
* **ジャンクション／シンボリックリンク**のフォルダは処理せず警告します。削除の対象にも
  しません。中間のパスがジャンクションである経路までは検出しません。
* フォルダ削除は、削除直前の再読込で完全に空と確認できた場合だけ行います
  （再帰削除は行いません）。`--keep-empty-folders` を指定すると削除しません。
* `--log` / `--map` は未実装です。ログが必要な場合は画面出力をリダイレクトしてください
  （リダイレクト時は UTF-8 で書き出されます）。

## フォルダ構成の例

実行前：
```text
C:\Images\
  ├── 001.png  (ComfyUI製)
  ├── 002.png  (WebUI製)
  ├── 003.jpg  (写真・メタデータなし)
```

実行後：
```text
C:\Images\
  ├── comfyui_img\
  │     └── 001.png
  ├── webui_img\
  │     └── 002.png
  ├── NovelAI_img\
  │     └── 004.png  (NovelAI製)
  ├── SwarmUI_img\
  │     └── 005.png  (SwarmUI製)
  ├── InvokeAI_img\
  │     └── 006.png  (InvokeAI製)
  ├── 003.jpg  (そのまま)
```

## ライセンス

[MIT License](LICENSE)

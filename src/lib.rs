//! sd_meta_sorter と sd_meta_cleanup が共有するモジュール（§7.1）。
//!
//! 分類（`classifier`）と移動（`transfer`）は 2 つのバイナリで同じ実装を共有する。
//! 本ツール側で分類条件を複製・再解釈してはならない（§0-2）。共通化にあたって
//! 本体の外部挙動（CLI・分類結果）は変えない。
//!
//! 動画・音声（AV）の分類経路は `ClassifierSink::with_av()` で明示的に有効化した
//! ときだけ働く。sd_meta_cleanup は `.avif` のファイルだけ AV 経路を有効化し、
//! それ以外は `ClassifierSink::default()`（AV 経路は無効）を使う。対象拡張子は画像 5 種の
//! ままで、画像の分類結果は両バイナリで同一（共有する分類器の修正は両方に効く）。

pub mod classifier;
pub mod common;
pub mod transfer;

//! sd_meta_sorter と sd_meta_cleanup が共有するモジュール（§7.1）。
//!
//! 分類（`classifier`）と移動（`transfer`）は 2 つのバイナリで文字通り同じ実装を使う。
//! 本ツール側で分類条件を複製・再解釈してはならない（§0-2）。共通化にあたって
//! 本体の外部挙動（CLI・分類結果）は変えない。

pub mod classifier;
pub mod common;
pub mod transfer;

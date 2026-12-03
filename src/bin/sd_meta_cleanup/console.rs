//! コンソール出力のコードページ（Windows）。
//!
//! Rust の標準出力は UTF-8 のバイト列をそのまま書く。コードページが 932 の
//! コンソール（cmd.exe の既定）では日本語のラベルが文字化けするため、レポートが
//! 読めなくなる。端末へ直接出すときだけコードページを UTF-8 へ切り替え、
//! 終了時に元へ戻す（戻さないと、同じウィンドウで動かす他のコマンドの表示が崩れる）。
//!
//! リダイレクトやパイプのときは何もしない（ファイルへは UTF-8 のまま書くのが正しい）。

/// 戻すための元のコードページ。Windows 以外では常に `None` が返る。
#[derive(Clone, Copy)]
pub struct PreviousCodePage {
    #[cfg_attr(not(windows), allow(dead_code))]
    code_page: u32,
}

#[cfg(windows)]
const UTF8_CODE_PAGE: u32 = 65001;

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetConsoleOutputCP() -> u32;
    fn SetConsoleOutputCP(code_page: u32) -> i32;
}

/// 出力が端末のときだけコードページを UTF-8 にする。
#[cfg(windows)]
pub fn use_utf8_output() -> Option<PreviousCodePage> {
    use std::io::IsTerminal;
    // 画面へ出す経路（標準出力・標準エラー）が無いなら何もしない。
    if !std::io::stdout().is_terminal() && !std::io::stderr().is_terminal() {
        return None;
    }
    // コンソールを持たない（0 が返る）場合や既に UTF-8 の場合は何もしない。
    let code_page = unsafe { GetConsoleOutputCP() };
    if code_page == 0 || code_page == UTF8_CODE_PAGE {
        return None;
    }
    if unsafe { SetConsoleOutputCP(UTF8_CODE_PAGE) } == 0 {
        return None;
    }
    Some(PreviousCodePage { code_page })
}

/// 出力が端末でない、または Windows 以外では何もしない。
#[cfg(not(windows))]
pub fn use_utf8_output() -> Option<PreviousCodePage> {
    None
}

/// 切り替える前のコードページへ戻す。
#[cfg(windows)]
pub fn restore(previous: Option<PreviousCodePage>) {
    if let Some(previous) = previous {
        unsafe { SetConsoleOutputCP(previous.code_page) };
    }
}

/// Windows 以外では何もしない。
#[cfg(not(windows))]
pub fn restore(previous: Option<PreviousCodePage>) {
    let _ = previous;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// テスト実行では標準出力がキャプチャされ端末ではないため、コードページを触らない。
    /// （端末へ直接出すときだけ切り替える、という門番の確認）
    #[test]
    fn leaves_the_code_page_alone_when_output_is_not_a_terminal() {
        assert!(use_utf8_output().is_none());
        restore(None);
    }
}

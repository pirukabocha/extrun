/*!
ファイル選択と、設定ファイルを開く

設定ファイルには書き戻さないので、作ったものはクリップボード経由で渡す
（置くのは本体と同じ `extrun::copy_to_clipboard`）。
*/

use std::path::Path;

use extrun::dialog::to_wide;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// 実行ファイルを選ばせる
///
/// 「コマンドラインに明るくない」への答えの半分がこれで、長いパスを手で
/// 打たずに済む。フォルダを選ぶ側（`:dir`）には付けていない —
/// あの欄には `$d` のようなプレースホルダーを書くことの方が多いため。
pub fn pick_executable(hwnd: HWND) -> Option<String> {
    pick(
        hwnd,
        "起動するアプリを選ぶ",
        "プログラム (*.exe;*.bat;*.cmd)\0*.exe;*.bat;*.cmd\0すべてのファイル\0*.*\0\0",
    )
}

/// 設定ファイルを、関連付けられたアプリで開く
///
/// **貼る先をその場で開けるようにするためのもの。** コピー → 開く → 貼る、
/// という流れがボタン 2 つで済む。
///
/// 開くだけなので `ShellExecuteW`（`:admin` の `ShellExecuteExW` とは別物）。
/// 失敗しても知らせない — 関連付けが無い環境では「プログラムから開く」の
/// 画面が出るのが Windows の作法で、こちらから言えることが無い。
pub fn open_config(hwnd: HWND, path: &Path) {
    let verb = to_wide("open");
    let file = to_wide(&path.to_string_lossy());

    unsafe {
        ShellExecuteW(
            hwnd,
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// アイコンの入ったファイルを選ばせる
pub fn pick_icon_source(hwnd: HWND) -> Option<String> {
    pick(
        hwnd,
        "アイコンの入ったファイルを選ぶ",
        "アイコンを持つファイル (*.ico;*.exe;*.dll)\0*.ico;*.exe;*.dll\0すべてのファイル\0*.*\0\0",
    )
}

/// 試す対象を選ばせる
///
/// **絞り込みを掛けない。** プレビューは「このファイルを選んだらどうなるか」を見る
/// ためのもので、種類を限る理由が無い。
pub fn pick_any(hwnd: HWND) -> Option<String> {
    pick(hwnd, "試す対象を選ぶ", "すべてのファイル\0*.*\0\0")
}

fn pick(hwnd: HWND, title: &str, filter: &str) -> Option<String> {
    // 絞り込みは NUL 区切りで、最後に NUL を 2 つ置く決まり
    let filter: Vec<u16> = filter.encode_utf16().collect();
    let title = to_wide(title);
    let mut file = vec![0u16; 1024];

    let mut options: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    options.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    options.hwndOwner = hwnd;
    options.lpstrFilter = filter.as_ptr();
    options.lpstrFile = file.as_mut_ptr();
    options.nMaxFile = file.len() as u32;
    options.lpstrTitle = title.as_ptr();
    options.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY;

    let picked = unsafe { GetOpenFileNameW(&mut options) };
    if picked == 0 {
        // 取り消したときも 0 が返る。理由を問わず「選ばなかった」でよい
        return None;
    }

    let end = file.iter().position(|c| *c == 0).unwrap_or(file.len());
    Some(String::from_utf16_lossy(&file[..end]))
}

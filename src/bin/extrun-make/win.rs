/*!
Win32 の細かいところ（欄の読み書きとメッセージ）

画面が 2 つに分かれているので、どちらからも使うものをここに置く。
*/

use extrun::dialog::{show_modal, to_wide};
use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// ダイアログの題名に使う、このツールの呼び名
pub const APP_NAME: &str = "ExtRun の設定";

const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F1;

/// メッセージを出して、押されたボタンを返す
///
/// **`owner` を渡す。** 渡さないと元の画面を触れるままになり、メッセージが
/// 裏に隠れる。
pub fn message(owner: HWND, text: &str, style: u32) -> i32 {
    let text = to_wide(text);
    let title = to_wide(APP_NAME);
    unsafe { MessageBoxW(owner, text.as_ptr(), title.as_ptr(), style) }
}

pub fn warn(owner: HWND, text: &str) {
    message(owner, text, MB_OK | MB_ICONWARNING);
}

/// ダイアログを出し、閉じるまで待つ
///
/// 組み立てを誤ると -1 が返るだけで理由が出ないので、黙って捨てない。
pub fn show_dialog(owner: HWND, template: &[u32], proc: DLGPROC, data: LPARAM) -> isize {
    let result = show_modal(template, owner, proc, data);
    if result == -1 {
        warn(
            owner,
            "画面を組み立てられませんでした。\nExtRun の作者に知らせてください。",
        );
    }
    result
}

pub unsafe fn get_text(hwnd: HWND, id: u16) -> String {
    unsafe {
        let control = GetDlgItem(hwnd, id as i32);
        let length = GetWindowTextLengthW(control);
        if length <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; length as usize + 1];
        let written = GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32);
        String::from_utf16_lossy(&buffer[..written as usize])
    }
}

pub unsafe fn set_text(hwnd: HWND, id: u16, text: &str) {
    unsafe {
        let wide = to_wide(text);
        SetDlgItemTextW(hwnd, id as i32, wide.as_ptr());
    }
}

pub unsafe fn checked(hwnd: HWND, id: u16) -> bool {
    unsafe { SendMessageW(GetDlgItem(hwnd, id as i32), BM_GETCHECK, 0, 0) == 1 }
}

pub unsafe fn check(hwnd: HWND, id: u16, on: bool) {
    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, id as i32),
            BM_SETCHECK,
            if on { 1 } else { 0 },
            0,
        );
    }
}

pub unsafe fn enable(hwnd: HWND, id: u16, on: bool) {
    unsafe {
        EnableWindow(GetDlgItem(hwnd, id as i32), if on { 1 } else { 0 });
    }
}

pub unsafe fn combo_fill(hwnd: HWND, id: u16, items: &[String]) {
    unsafe {
        let combo = GetDlgItem(hwnd, id as i32);
        SendMessageW(combo, CB_RESETCONTENT, 0, 0);
        for item in items {
            let wide = to_wide(item);
            SendMessageW(combo, CB_ADDSTRING, 0, wide.as_ptr() as LPARAM);
        }
        SendMessageW(combo, CB_SETCURSEL, 0, 0);
    }
}

pub unsafe fn combo_select(hwnd: HWND, id: u16, index: i32) {
    unsafe {
        SendMessageW(
            GetDlgItem(hwnd, id as i32),
            CB_SETCURSEL,
            index as WPARAM,
            0,
        );
    }
}

pub unsafe fn combo_selection(hwnd: HWND, id: u16) -> i32 {
    unsafe { SendMessageW(GetDlgItem(hwnd, id as i32), CB_GETCURSEL, 0, 0) as i32 }
}

/*!
小さなダイアログ 2 つ（1 つの欄に入れてもらう・一覧から選んでもらう）

見出しの拡張子、サブメニューの名前、別名、全体設定、移す先は、どれもこの
2 つの組み合わせで足りる。1 つずつ専用の画面を作らない。
*/

use extrun::dialog::*;
use windows_sys::Win32::Foundation::{HWND, LPARAM, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetDC, GetTextExtentPoint32W, ReleaseDC, SelectObject};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::edits;
use crate::win::*;

const ID_CHOICES: u16 = 100;
const ID_TEXT: u16 = 101;
const ID_LIST: u16 = 102;
/// 一覧の下に並べるボタン（左から順に +1）
const ID_BUTTON: u16 = 110;

const WIDTH: i16 = 340;
const LABEL_H: i16 = 9;
const EDIT_H: i16 = 14;
const LIST_H: i16 = 180;
const ATOM_LISTBOX: u16 = 0x0083;
const EM_SETSEL: u32 = 0x00B1;

/// 欄に入れてもらう内容
pub struct Ask<'a> {
    pub title: &'a str,
    /// 欄の上に出す説明（改行できる）
    pub label: &'a str,
    /// よく使う値（表示する文字と、欄に入る値）。空なら一覧を出さない
    pub choices: Vec<(String, String)>,
    pub initial: String,
    pub multiline: bool,
    /// 受け取れない値なら理由を返す
    pub check: &'a dyn Fn(&str) -> Result<(), String>,
}

struct AskState<'a> {
    ask: &'a Ask<'a>,
    answer: Option<String>,
}

pub fn ask(owner: HWND, ask: &Ask) -> Option<String> {
    let mut words = Vec::new();
    let inner = WIDTH - MARGIN * 2;
    let label_h = LABEL_H * ask.label.lines().count().max(1) as i16;
    let text_h = if ask.multiline { 90 } else { EDIT_H };
    let choices_h = if ask.choices.is_empty() {
        0
    } else {
        EDIT_H + 4
    };
    let height = MARGIN + label_h + 4 + choices_h + text_h + 8 + BUTTON_HEIGHT + MARGIN;

    push_header(&mut words, WIDTH, height, ask.title);
    let mut y = MARGIN;
    push_item(
        &mut words,
        STYLE_STATIC,
        MARGIN,
        y,
        inner,
        label_h,
        u16::MAX,
        ATOM_STATIC,
        ask.label,
    );
    y += label_h + 4;
    if !ask.choices.is_empty() {
        push_item(
            &mut words,
            STYLE_COMBOBOX,
            MARGIN,
            y,
            inner,
            EDIT_H + 12 * 10,
            ID_CHOICES,
            ATOM_COMBOBOX,
            "",
        );
        y += choices_h;
    }
    let style = if ask.multiline {
        STYLE_EDIT
            | WS_VSCROLL
            | WS_HSCROLL
            | (ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL) as u32
    } else {
        STYLE_EDIT
    };
    push_item(
        &mut words, style, MARGIN, y, inner, text_h, ID_TEXT, ATOM_EDIT, "",
    );
    y += text_h + 8;
    push_item(
        &mut words,
        STYLE_DEFAULT_BUTTON,
        WIDTH - MARGIN - BUTTON_WIDTH * 2 - 4,
        y,
        BUTTON_WIDTH,
        BUTTON_HEIGHT,
        IDOK as u16,
        ATOM_BUTTON,
        "OK",
    );
    push_item(
        &mut words,
        STYLE_BUTTON,
        WIDTH - MARGIN - BUTTON_WIDTH,
        y,
        BUTTON_WIDTH,
        BUTTON_HEIGHT,
        IDCANCEL as u16,
        ATOM_BUTTON,
        "キャンセル",
    );

    let mut state = AskState { ask, answer: None };
    show(
        owner,
        &words,
        Some(ask_proc),
        &mut state as *mut AskState as LPARAM,
    );
    state.answer
}

fn show(owner: HWND, words: &[u16], proc: DLGPROC, data: LPARAM) -> isize {
    let result = show_modal(&to_dword_buffer(words), owner, proc, data);
    if result == -1 {
        warn(
            owner,
            "画面を組み立てられませんでした。\nExtRun の作者に知らせてください。",
        );
    }
    result
}

unsafe extern "system" fn ask_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    unsafe {
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, lparam);
            let ask = (*(lparam as *const AskState)).ask;
            edits::enable_select_all(hwnd);
            if !ask.choices.is_empty() {
                // 先頭の行は「まだ選んでいない」。いまの値に合うものがあれば選んでおく
                let mut labels = vec!["よく使うものから選ぶ...".to_string()];
                labels.extend(ask.choices.iter().map(|(label, _)| label.clone()));
                combo_fill(hwnd, ID_CHOICES, &labels);
                let current = ask
                    .choices
                    .iter()
                    .position(|(_, value)| *value == ask.initial);
                combo_select(
                    hwnd,
                    ID_CHOICES,
                    current.map_or(0, |index| index as i32 + 1),
                );
            }
            set_text(hwnd, ID_TEXT, &ask.initial);
            let field = GetDlgItem(hwnd, ID_TEXT as i32);
            if !ask.multiline {
                SendMessageW(field, EM_SETSEL, 0, -1);
            }
            SetFocus(field);
            return 0;
        }
        if msg != WM_COMMAND {
            return 0;
        }

        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AskState;
        if state.is_null() {
            return 0;
        }
        let id = (wparam & 0xFFFF) as i32;
        let notify = ((wparam >> 16) & 0xFFFF) as u32;
        match id {
            IDOK => {
                let text = get_text(hwnd, ID_TEXT);
                match ((*state).ask.check)(&text) {
                    Ok(()) => {
                        (*state).answer = Some(text);
                        EndDialog(hwnd, 1);
                    }
                    Err(reason) => {
                        warn(hwnd, &reason);
                        SetFocus(GetDlgItem(hwnd, ID_TEXT as i32));
                    }
                }
                1
            }
            IDCANCEL => {
                EndDialog(hwnd, 0);
                1
            }
            _ if id == ID_CHOICES as i32 && notify == CBN_SELCHANGE => {
                let index = combo_selection(hwnd, ID_CHOICES) - 1;
                let ask = (*state).ask;
                // 先頭の行（-1）は「まだ選んでいない」
                if let Some((_, value)) = usize::try_from(index)
                    .ok()
                    .and_then(|index| ask.choices.get(index))
                {
                    set_text(hwnd, ID_TEXT, value);
                }
                1
            }
            _ => 0,
        }
    }
}

struct ListState<'a> {
    rows: &'a [String],
    /// 一覧で選ばれた行
    selected: Option<usize>,
}

/// 一覧から選んでもらう。戻り値は（押されたボタンの番号, 選ばれた行）
///
/// ダブルクリックと Enter は先頭のボタンと同じ。
pub fn list(
    owner: HWND,
    title: &str,
    label: &str,
    rows: &[String],
    selected: Option<usize>,
    buttons: &[&str],
) -> Option<(usize, Option<usize>)> {
    let mut words = Vec::new();
    let inner = WIDTH - MARGIN * 2;
    let label_h = LABEL_H * label.lines().count().max(1) as i16;
    let height = MARGIN + label_h + 4 + LIST_H + 8 + BUTTON_HEIGHT + MARGIN;

    push_header(&mut words, WIDTH, height, title);
    push_item(
        &mut words,
        STYLE_STATIC,
        MARGIN,
        MARGIN,
        inner,
        label_h,
        u16::MAX,
        ATOM_STATIC,
        label,
    );
    push_item(
        &mut words,
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_BORDER
            | WS_VSCROLL
            | WS_HSCROLL
            | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32,
        MARGIN,
        MARGIN + label_h + 4,
        inner,
        LIST_H,
        ID_LIST,
        ATOM_LISTBOX,
        "",
    );
    let y = height - MARGIN - BUTTON_HEIGHT;
    for (index, text) in buttons.iter().enumerate() {
        push_item(
            &mut words,
            if index == 0 {
                STYLE_DEFAULT_BUTTON
            } else {
                STYLE_BUTTON
            },
            MARGIN + index as i16 * (BUTTON_WIDTH + 4),
            y,
            BUTTON_WIDTH,
            BUTTON_HEIGHT,
            ID_BUTTON + index as u16,
            ATOM_BUTTON,
            text,
        );
    }
    push_item(
        &mut words,
        STYLE_BUTTON,
        WIDTH - MARGIN - BUTTON_WIDTH,
        y,
        BUTTON_WIDTH,
        BUTTON_HEIGHT,
        IDCANCEL as u16,
        ATOM_BUTTON,
        "閉じる",
    );

    let mut state = ListState { rows, selected };
    let result = show(
        owner,
        &words,
        Some(list_proc),
        &mut state as *mut ListState as LPARAM,
    );
    (result > 0).then(|| (result as usize - 1, state.selected))
}

/// いちばん長い行の幅（ピクセル。余白を含む）
unsafe fn widest(control: HWND, rows: &[String]) -> usize {
    unsafe {
        let dc = GetDC(control);
        let font = SendMessageW(control, WM_GETFONT, 0, 0);
        let old = SelectObject(dc, font as _);
        let width = rows
            .iter()
            .map(|row| {
                let wide = to_wide(row);
                let mut size: SIZE = std::mem::zeroed();
                GetTextExtentPoint32W(dc, wide.as_ptr(), wide.len() as i32 - 1, &mut size);
                size.cx
            })
            .max()
            .unwrap_or(0);
        SelectObject(dc, old);
        ReleaseDC(control, dc);
        width as usize + 8
    }
}

unsafe extern "system" fn list_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    unsafe {
        let control = GetDlgItem(hwnd, ID_LIST as i32);
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, lparam);
            let state = &*(lparam as *const ListState);
            for row in state.rows {
                let wide = to_wide(row);
                SendMessageW(control, LB_ADDSTRING, 0, wide.as_ptr() as LPARAM);
            }
            // 幅に入りきらない行は、横に送って読めるようにする
            SendMessageW(
                control,
                LB_SETHORIZONTALEXTENT,
                widest(control, state.rows),
                0,
            );
            SendMessageW(control, LB_SETCURSEL, state.selected.unwrap_or(0), 0);
            SetFocus(control);
            return 0;
        }
        if msg != WM_COMMAND {
            return 0;
        }
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ListState;
        if state.is_null() {
            return 0;
        }
        let id = (wparam & 0xFFFF) as u16;
        let notify = ((wparam >> 16) & 0xFFFF) as u32;
        if id == IDCANCEL as u16 {
            EndDialog(hwnd, 0);
            return 1;
        }
        let button = if id == ID_LIST && notify == LBN_DBLCLK {
            0
        } else if (ID_BUTTON..ID_BUTTON + 9).contains(&id) {
            (id - ID_BUTTON) as isize
        } else {
            return 0;
        };
        (*state).selected = usize::try_from(SendMessageW(control, LB_GETCURSEL, 0, 0)).ok();
        EndDialog(hwnd, button + 1);
        1
    }
}

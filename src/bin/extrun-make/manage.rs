/*!
一覧の画面（最初に開く）

設定ファイルの全体を木の形で見せ、並べ替え・移動・追加・削除をして保存する。

**本文が唯一の真実。** 操作のたびに `Document` から本文を組み立て、
`config::parse` に通した結果で木を作り直す。木の側に別の状態を持つと、
見えているものと保存されるものがずれる。

**エラーになる変更は受け付けない**（`change`）。使われている別名を消す、
といった操作はその場で理由を出して元に戻すので、書式の壊れた設定が
保存されることはない。
*/

use std::collections::{BTreeSet, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, Ordering};

use extrun::config::{self, MenuItem};
use extrun::dialog::*;
use extrun::text::escape_name;
use extrun::{Target, check, filter, menu};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{COLOR_WINDOW, GetSysColor, InvalidateRect};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, IsWindowEnabled, SetFocus, VK_CONTROL, VK_DELETE, VK_MENU,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::doc::{Block, Document, Kind};
use crate::existing;
use crate::form::Form;
use crate::small::{Ask, ask, list};
use crate::store::Store;
use crate::win::*;
use crate::{clip, item, live, presets};

// --- コントロール ID ---
const ID_VIEW: u16 = 100;
const ID_MULTI: u16 = 101;
const ID_TREE: u16 = 102;
const ID_DETAIL: u16 = 103;
const ID_STATUS: u16 = 104;
const ID_SHOW_MENU: u16 = 105;
const ID_WARNINGS: u16 = 106;

const ID_ADD_ITEM: u16 = 110;
const ID_ADD_SUBMENU: u16 = 111;
const ID_ADD_SEPARATOR: u16 = 112;
const ID_ADD_SECTION: u16 = 113;

/// 既定のボタンにするので `IDOK`（一覧で Enter を押すと編集が開く）
const ID_EDIT: u16 = IDOK as u16;
const ID_EDIT_TEXT: u16 = 120;
const ID_UP: u16 = 121;
const ID_DOWN: u16 = 122;
const ID_MOVE: u16 = 123;
const ID_DUPLICATE: u16 = 124;
const ID_DELETE: u16 = 125;

const ID_SETTINGS: u16 = 130;
const ID_ALIASES: u16 = 131;
const ID_OPEN: u16 = 132;
const ID_RELOAD: u16 = 133;
const ID_SAVE: u16 = 134;
const ID_UNDO: u16 = 135;
const ID_REDO: u16 = 136;

/// 木で選んでいるものが変わった（`WM_NOTIFY` から自分宛に投げ直す）
///
/// 木を作り直している最中にも通知が飛んでくるので、その場では処理しない。
const WM_SELECTED: u32 = WM_APP;
/// 「拡張子」の一覧から選ばれた
///
/// `CBN_SELCHANGE` の時点では欄の文字がまだ前のままなので、投げ直してから読む。
const WM_VIEW_PICKED: u32 = WM_APP + 1;

/// 「拡張子」の一覧の先頭（選ぶと欄を空にする）
const WHOLE: &str = "設定ファイル全体";

/// 注意のある項目の文字色（白地で読める濃さの赤茶。0x00BBGGRR）
const WARNING_COLOR: u32 = 0x0000_38C0;

// --- 寸法（ダイアログ単位）---
const TREE_W: i16 = 330;
const SIDE_W: i16 = 112;
const TREE_H: i16 = 214;
const DETAIL_H: i16 = 58;
const ROW: i16 = BUTTON_HEIGHT + 3;
const GROUP_TOP: i16 = 11;
const GROUP_BOTTOM: i16 = 4;
const WIDTH: i16 = MARGIN * 3 + TREE_W + SIDE_W;

/// ある時点の内容と、選んでいたもの
type Snapshot = (Document, Option<usize>);

struct App {
    store: Store,
    doc: Document,
    /// 保存されている本文（違っていれば未保存）
    saved: String,
    /// 書式が壊れていて一覧にできないときの理由
    broken: Option<String>,
    /// 項目の位置と注意（`--check` の警告）
    warnings: Vec<(usize, String)>,
    /// 木に並んでいるもの（項目の位置と、木の側の目印）
    nodes: Vec<(usize, HTREEITEM)>,
    /// 「元に戻す」と「やり直す」の行き先（新しいものほど後ろ。読み直すと消える）
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

impl App {
    fn load(store: Store, text: String) -> App {
        let errors: Vec<String> = config::parse(&text)
            .errors()
            .map(|diag| format!("{} 行目  {}", diag.line, diag.message))
            .collect();
        let doc = Document::parse(&text);
        App {
            // 読んだ文字列と比べると、最後の改行が無いだけで未保存に見える
            saved: if store.exists() {
                doc.render()
            } else {
                String::new()
            },
            store,
            doc,
            broken: (!errors.is_empty()).then(|| errors.join("\r\n")),
            warnings: Vec::new(),
            nodes: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// 新しい内容に替え、今の内容を「元に戻す」の行き先にする
    fn replace(&mut self, doc: Document, selected: Option<usize>) {
        // 何も変わらない操作で、押しても動かない「元に戻す」を作らない
        if doc.render() != self.doc.render() {
            self.undo.push((self.doc.clone(), selected));
            self.redo.clear();
        }
        self.doc = doc;
    }

    /// 1 つ戻す（`back`）か進める。`selected` は今選んでいるもの。
    /// 戻り値は選び直すもの。行き先が無ければ `None`
    fn travel(&mut self, back: bool, selected: Option<usize>) -> Option<Option<usize>> {
        let (from, to) = match back {
            true => (&mut self.undo, &mut self.redo),
            false => (&mut self.redo, &mut self.undo),
        };
        let (doc, wanted) = from.pop()?;
        to.push((std::mem::replace(&mut self.doc, doc), selected));
        Some(wanted)
    }

    fn dirty(&self) -> bool {
        self.broken.is_none() && self.doc.render() != self.saved
    }
}

// ---------------------------------------------------------------------------
// 開く
// ---------------------------------------------------------------------------

pub fn run() {
    let mut app = match open() {
        Ok(app) => app,
        Err(reason) => {
            warn(
                null_mut(),
                &format!("設定ファイルを開けませんでした。\n\n{}", reason),
            );
            return;
        }
    };

    // 木のクラスを登録しておかないと、画面そのものが開かない
    unsafe {
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TREEVIEW_CLASSES,
        });
    }

    // どのボタンにフォーカスがあっても Ctrl+Z / Ctrl+Y を拾う
    let hook = unsafe {
        SetWindowsHookExW(
            WH_MSGFILTER,
            Some(catch_shortcut),
            null_mut(),
            GetCurrentThreadId(),
        )
    };
    show_dialog(
        null_mut(),
        &template(),
        Some(dialog_proc),
        &mut app as *mut App as LPARAM,
    );
    unsafe { UnhookWindowsHookEx(hook) };
}

fn open() -> Result<App, String> {
    let (store, mut text) = Store::open_default()?;
    if !store.exists() {
        // 配布 zip では見本がこの名前で入っている
        let sample = store.path.with_file_name("extrun-config.sample.txt");
        if let Ok((_, content)) = Store::open(sample).map(|(s, c)| (s.exists(), c)) {
            if !content.is_empty()
                && message(
                    null_mut(),
                    "設定ファイル（extrun-config.txt）がまだありません。\n\n同梱の見本をもとに始めますか？\n「いいえ」を選ぶと、空の状態から始めます。",
                    MB_YESNO | MB_ICONQUESTION,
                ) == IDYES
            {
                text = content;
            }
        }
    }
    Ok(App::load(store, text))
}

// ---------------------------------------------------------------------------
// 画面の組み立て
// ---------------------------------------------------------------------------

/// 枠 1 つぶんのボタン（行ごとに、左から並べる ID と文字）
type ButtonRows = &'static [&'static [(u16, &'static str)]];

fn template() -> Vec<u32> {
    const STYLE_GROUP: u32 = WS_CHILD | WS_VISIBLE | BS_GROUPBOX as u32;
    const STYLE_CHECK: u32 = WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32;

    let mut words = Vec::new();
    let tree_y = MARGIN + BUTTON_HEIGHT + 4;
    let detail_y = tree_y + TREE_H + 4;
    let bottom = detail_y + DETAIL_H + 6;
    let height = bottom + BUTTON_HEIGHT + MARGIN;

    // アプリの本体になるので、タスクバーに出て最小化もできる必要がある
    push_header_with(
        &mut words,
        WS_MINIMIZEBOX,
        WS_EX_APPWINDOW,
        WIDTH,
        height,
        APP_NAME,
    );

    // **木を最初に書く。** 最初のタブストップは書いた順で決まる
    push_class_item(
        &mut words,
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_BORDER
            | TVS_HASBUTTONS
            | TVS_HASLINES
            | TVS_LINESATROOT
            | TVS_SHOWSELALWAYS,
        [MARGIN, tree_y, TREE_W, TREE_H],
        ID_TREE,
        "SysTreeView32",
        "",
    );
    let text = |words: &mut Vec<u16>, x, y, width, id, text: &str| {
        push_item(words, STYLE_STATIC, x, y, width, 9, id, ATOM_STATIC, text);
    };
    text(&mut words, MARGIN, MARGIN + 3, 28, u16::MAX, "拡張子");
    push_item(
        &mut words,
        // 打ち込めて、一覧からも選べる
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | (CBS_DROPDOWN | CBS_AUTOHSCROLL) as u32,
        MARGIN + 28,
        MARGIN,
        150,
        BUTTON_HEIGHT + 12 * 14,
        ID_VIEW,
        ATOM_COMBOBOX,
        "",
    );
    push_item(
        &mut words,
        STYLE_CHECK,
        MARGIN + 184,
        MARGIN + 2,
        76,
        10,
        ID_MULTI,
        ATOM_BUTTON,
        "2 つ以上選んだとき",
    );
    push_item(
        &mut words,
        STYLE_BUTTON,
        MARGIN + TREE_W - 66,
        MARGIN,
        66,
        BUTTON_HEIGHT,
        ID_SHOW_MENU,
        ATOM_BUTTON,
        "メニューを見る",
    );
    push_item(
        &mut words,
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_BORDER
            | WS_VSCROLL
            | (ES_MULTILINE | ES_READONLY) as u32,
        MARGIN,
        detail_y,
        TREE_W,
        DETAIL_H,
        ID_DETAIL,
        ATOM_EDIT,
        "",
    );

    // --- 右側のボタン ---
    let x = MARGIN * 2 + TREE_W;
    let mut y = MARGIN;
    let groups: [(&str, ButtonRows); 3] = [
        (
            "追加",
            &[
                &[(ID_ADD_ITEM, "項目...")],
                &[(ID_ADD_SUBMENU, "サブメニュー...")],
                &[(ID_ADD_SEPARATOR, "区切り線")],
                &[(ID_ADD_SECTION, "拡張子の見出し...")],
            ],
        ),
        (
            "選んでいるもの",
            &[
                &[(ID_EDIT, "編集...")],
                &[(ID_EDIT_TEXT, "文字のまま編集...")],
                &[(ID_UP, "↑ 上へ"), (ID_DOWN, "↓ 下へ")],
                &[(ID_MOVE, "別の場所へ移す...")],
                &[(ID_DUPLICATE, "複製"), (ID_DELETE, "削除")],
            ],
        ),
        (
            "設定ファイル全体",
            &[
                &[(ID_UNDO, "元に戻す"), (ID_REDO, "やり直す")],
                &[(ID_SETTINGS, "全体設定...")],
                &[(ID_ALIASES, "別名...")],
                &[(ID_OPEN, "テキストで開く"), (ID_RELOAD, "読み直す")],
            ],
        ),
    ];
    for (title, rows) in groups {
        let group_h = GROUP_TOP + ROW * rows.len() as i16 + GROUP_BOTTOM;
        push_item(
            &mut words,
            STYLE_GROUP,
            x,
            y,
            SIDE_W,
            group_h,
            u16::MAX,
            ATOM_BUTTON,
            title,
        );
        let inner = SIDE_W - 10;
        for (row, buttons) in rows.iter().enumerate() {
            let count = buttons.len() as i16;
            let width = (inner - 3 * (count - 1)) / count;
            for (column, (id, label)) in buttons.iter().enumerate() {
                push_item(
                    &mut words,
                    if *id == ID_EDIT {
                        STYLE_DEFAULT_BUTTON
                    } else {
                        STYLE_BUTTON
                    },
                    x + 5 + column as i16 * (width + 3),
                    y + GROUP_TOP + row as i16 * ROW,
                    width,
                    BUTTON_HEIGHT,
                    *id,
                    ATOM_BUTTON,
                    label,
                );
            }
        }
        y += group_h + 5;
    }

    // --- 下の帯 ---
    text(&mut words, MARGIN, bottom + 3, TREE_W - 70, ID_STATUS, "");
    push_item(
        &mut words,
        STYLE_BUTTON,
        MARGIN + TREE_W - 66,
        bottom,
        66,
        BUTTON_HEIGHT,
        ID_WARNINGS,
        ATOM_BUTTON,
        "注意を見る...",
    );
    for (index, (id, label)) in [(ID_SAVE, "保存"), (IDCANCEL as u16, "閉じる")]
        .into_iter()
        .enumerate()
    {
        push_item(
            &mut words,
            STYLE_BUTTON,
            WIDTH - MARGIN - BUTTON_WIDTH * 2 - 4 + index as i16 * (BUTTON_WIDTH + 4),
            bottom,
            BUTTON_WIDTH,
            BUTTON_HEIGHT,
            id,
            ATOM_BUTTON,
            label,
        );
    }

    to_dword_buffer(&words)
}

// ---------------------------------------------------------------------------
// ダイアログ手続き
// ---------------------------------------------------------------------------

/// 一覧の画面（`catch_shortcut` が、上に開いた画面と見分けるため）
static MAIN: AtomicIsize = AtomicIsize::new(0);

/// Ctrl+Z / Ctrl+Y を「元に戻す」「やり直す」に替える
///
/// 自前のメッセージループが無くアクセラレータを使えないので、ダイアログの
/// ループが配る前のメッセージを覗く。
unsafe extern "system" fn catch_shortcut(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code == MSGF_DIALOGBOX as i32 {
            let message = &*(lparam as *const MSG);
            let main = MAIN.load(Ordering::Relaxed) as HWND;
            let held = |key: u16| GetKeyState(key as i32) < 0;
            let id = shortcut(
                message.message,
                message.wParam,
                held(VK_CONTROL) && !held(VK_MENU),
            );
            // 「拡張子」の欄では、打った文字を戻す Windows 標準の働きのまま
            let ours = GetAncestor(message.hwnd, GA_ROOT) == main
                && GetParent(message.hwnd) != GetDlgItem(main, ID_VIEW as i32);
            if let Some(id) = id.filter(|_| ours) {
                PostMessageW(main, WM_COMMAND, id as WPARAM, 0);
                return 1;
            }
        }
        CallNextHookEx(null_mut(), code, wparam, lparam)
    }
}

fn shortcut(message: u32, key: WPARAM, ctrl: bool) -> Option<u16> {
    match key as u8 {
        b'Z' if message == WM_KEYDOWN && ctrl => Some(ID_UNDO),
        b'Y' if message == WM_KEYDOWN && ctrl => Some(ID_REDO),
        _ => None,
    }
}

unsafe extern "system" fn dialog_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    unsafe {
        match msg {
            WM_INITDIALOG => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, lparam);
                MAIN.store(hwnd as isize, Ordering::Relaxed);
                let app = &mut *(lparam as *mut App);
                let cue = to_wide("設定ファイル全体（.png などで絞り込み）");
                SendMessageW(
                    GetDlgItem(hwnd, ID_VIEW as i32),
                    CB_SETCUEBANNER,
                    0,
                    cue.as_ptr() as LPARAM,
                );
                show_all(hwnd, app, None);
                SetFocus(GetDlgItem(hwnd, ID_TREE as i32));
                0
            }

            // **ここでは `App` に触らない。** 木を作り直している最中にも届くので、
            // 自分宛に投げ直して、今の処理が終わってから扱う
            WM_NOTIFY => {
                let header = &*(lparam as *const NMHDR);
                if header.idFrom != ID_TREE as usize {
                    return 0;
                }
                match header.code {
                    TVN_SELCHANGEDW => {
                        PostMessageW(hwnd, WM_SELECTED, 0, 0);
                    }
                    NM_DBLCLK => {
                        PostMessageW(hwnd, WM_COMMAND, ID_EDIT as WPARAM, 0);
                        // 1 を返して、木が開閉するのを止める
                        SetWindowLongPtrW(hwnd, DWLP_MSGRESULT as i32, 1);
                        return 1;
                    }
                    NM_CUSTOMDRAW => {
                        let result = color_warning(&mut *(lparam as *mut NMTVCUSTOMDRAW));
                        SetWindowLongPtrW(hwnd, DWLP_MSGRESULT as i32, result as isize);
                        return 1;
                    }
                    TVN_KEYDOWN if (*(lparam as *const NMTVKEYDOWN)).wVKey == VK_DELETE => {
                        PostMessageW(hwnd, WM_COMMAND, ID_DELETE as WPARAM, 0);
                    }
                    _ => {}
                }
                0
            }

            WM_COMMAND | WM_SELECTED | WM_VIEW_PICKED => {
                let app = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
                if app.is_null() {
                    return 0;
                }
                let app = &mut *app;
                if msg == WM_SELECTED {
                    show_selection(hwnd, app);
                    return 1;
                }
                if msg == WM_VIEW_PICKED {
                    if get_text(hwnd, ID_VIEW) == WHOLE {
                        set_text(hwnd, ID_VIEW, "");
                    }
                    let selected = selection(hwnd, app);
                    show_tree(hwnd, app, selected);
                    return 1;
                }
                command(
                    hwnd,
                    app,
                    (wparam & 0xFFFF) as u16,
                    ((wparam >> 16) & 0xFFFF) as u32,
                );
                1
            }

            _ => 0,
        }
    }
}

/// 注意のある項目だけ文字色を変える（目印は `insert` が `lParam` に入れておく）
///
/// 選んでいる行と、背景が白でない配色（ハイコントラストなど）では変えない。
/// 決め打ちの色が背景に沈んで、かえって読めなくなる。
fn color_warning(draw: &mut NMTVCUSTOMDRAW) -> u32 {
    match draw.nmcd.dwDrawStage {
        CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW,
        CDDS_ITEMPREPAINT => {
            let selected = draw.nmcd.uItemState & CDIS_SELECTED != 0;
            let white = unsafe { GetSysColor(COLOR_WINDOW) } == 0x00FF_FFFF;
            if draw.nmcd.lItemlParam != 0 && !selected && white {
                draw.clrText = WARNING_COLOR;
            }
            CDRF_DODEFAULT
        }
        _ => CDRF_DODEFAULT,
    }
}

fn command(hwnd: HWND, app: &mut App, id: u16, notify: u32) {
    if id == ID_VIEW {
        match notify {
            CBN_SELCHANGE => {
                unsafe { PostMessageW(hwnd, WM_VIEW_PICKED, 0, 0) };
            }
            CBN_EDITCHANGE => {
                let selected = selection(hwnd, app);
                show_tree(hwnd, app, selected);
            }
            _ => {}
        }
        return;
    }
    // 拡張子を打って Enter を押したら、編集を開かずに一覧へ移る
    if id == ID_EDIT && unsafe { GetParent(GetFocus()) == GetDlgItem(hwnd, ID_VIEW as i32) } {
        unsafe { SetFocus(GetDlgItem(hwnd, ID_TREE as i32)) };
        return;
    }
    // ダブルクリックや Delete キーは、灰色のボタンの代わりにも飛んでくる
    if notify != BN_CLICKED || !is_enabled(hwnd, id) {
        return;
    }

    let selected = selection(hwnd, app);
    match id {
        ID_MULTI => show_tree(hwnd, app, selected),
        ID_SHOW_MENU => show_menu(hwnd, app),
        ID_ADD_ITEM => add_item(hwnd, app, selected),
        ID_ADD_SUBMENU => add_submenu(hwnd, app, selected),
        ID_ADD_SEPARATOR => add_block(hwnd, app, selected, "---"),
        ID_ADD_SECTION => {
            let mut spec = String::new();
            while let Some(answer) = ask_section(hwnd, app, "見出しを追加", &spec) {
                if change(hwnd, app, |doc| Some(doc.add_section(selected, &answer))) {
                    break;
                }
                spec = answer;
            }
        }
        ID_UNDO => travel(hwnd, app, true),
        ID_REDO => travel(hwnd, app, false),
        ID_SETTINGS => edit_settings(hwnd, app),
        ID_ALIASES => edit_aliases(hwnd, app, 0),
        ID_WARNINGS => show_warnings(hwnd, app),
        ID_OPEN => clip::open_config(hwnd, &app.store.path),
        ID_RELOAD => reload(hwnd, app),
        ID_SAVE => {
            save(hwnd, app);
        }
        _ if id == IDCANCEL as u16 => close(hwnd, app),
        _ => {
            if let Some(index) = selected {
                command_on(hwnd, app, id, index);
            }
        }
    }
}

/// 選んでいるものへの操作
fn command_on(hwnd: HWND, app: &mut App, id: u16, index: usize) {
    match id {
        ID_EDIT => edit(hwnd, app, index),
        ID_EDIT_TEXT => edit_text(hwnd, app, index, "書式のとおりに直してください。"),
        ID_UP => {
            change(hwnd, app, |doc| Some(doc.shift(index, false)));
        }
        ID_DOWN => {
            change(hwnd, app, |doc| Some(doc.shift(index, true)));
        }
        ID_DUPLICATE => duplicate(hwnd, app, index),
        ID_MOVE => move_elsewhere(hwnd, app, index),
        ID_DELETE => delete(hwnd, app, index),
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// 変更
// ---------------------------------------------------------------------------

/// 設定を変えて、画面に映す
///
/// `edit` は変えたあとに選んでおく位置を返す。**写しに対して行い、エラーに
/// なるなら捨てる**ので、途中まで変わった状態が残らない。捨てたら `false`
/// （入れてもらった内容のまま開き直せるように）。
fn change(hwnd: HWND, app: &mut App, edit: impl FnOnce(&mut Document) -> Option<usize>) -> bool {
    let mut doc = app.doc.clone();
    let selected = edit(&mut doc);
    let text = doc.render();

    let errors: Vec<String> = config::parse(&text)
        .errors()
        .take(5)
        .map(|diag| {
            let place = doc
                .at_line(diag.line)
                .map(|index| doc.blocks[index].text())
                .and_then(|text| text.lines().next().map(str::to_string))
                .unwrap_or_default();
            format!("{}\n　{}", diag.message, existing::head(&place, 60))
        })
        .collect();
    if !errors.is_empty() {
        warn(
            hwnd,
            &format!(
                "この変更をすると設定がエラーになるので、元のままにしました。\n\n{}",
                errors.join("\n\n")
            ),
        );
        return false;
    }

    // 畳んであるものは畳んだままにする
    let folded = folded(hwnd, app);
    // 文字のまま編集すると行の分け方が変わりうるので、読み直して揃える
    app.replace(Document::parse(&text), selection(hwnd, app));
    show_all(hwnd, app, selected);
    fold(hwnd, app, &folded);
    true
}

/// 元に戻す・やり直す
fn travel(hwnd: HWND, app: &mut App, back: bool) {
    /// 一覧に見えているもの
    fn visible(doc: &Document) -> Vec<String> {
        doc.blocks
            .iter()
            .filter(|block| matches!(block.kind, Kind::Section | Kind::Item(_)))
            .map(Block::text)
            .collect()
    }
    let before = visible(&app.doc);
    let folded = folded(hwnd, app);
    let Some(selected) = app.travel(back, selection(hwnd, app)) else {
        return;
    };
    show_all(hwnd, app, selected);
    fold(hwnd, app, &folded);
    // 一覧に出ないものが変わったときは、効いていないように見える
    if visible(&app.doc) == before {
        let done = if back {
            "元に戻しました"
        } else {
            "やり直しました"
        };
        unsafe {
            set_text(
                hwnd,
                ID_STATUS,
                &format!("{}（全体設定か別名の変更）", done),
            )
        };
    }
}

fn add_block(hwnd: HWND, app: &mut App, selected: Option<usize>, body: &str) {
    let Some((at, depth)) = app.doc.slot(selected) else {
        warn(
            hwnd,
            "先に「拡張子の見出し...」を追加してください。\n項目は、どの拡張子で表示するかを決める見出しの下に入ります。",
        );
        return;
    };
    let text = format!("{}{}", crate::doc::marker(depth), body);
    change(hwnd, app, |doc| {
        doc.insert(at, Block::new(Kind::Item(depth), &text));
        Some(at)
    });
}

fn add_submenu(hwnd: HWND, app: &mut App, selected: Option<usize>) {
    let name = ask(
        hwnd,
        &Ask {
            title: "サブメニューを追加",
            label: "サブメニューの名前",
            choices: Vec::new(),
            initial: String::new(),
            multiline: false,
            check: &|text| {
                if text.trim().is_empty() {
                    Err("名前を入れてください。".to_string())
                } else {
                    Ok(())
                }
            },
        },
    );
    if let Some(name) = name {
        add_block(hwnd, app, selected, &escape_name(name.trim()));
    }
}

fn add_item(hwnd: HWND, app: &mut App, selected: Option<usize>) {
    let Some((at, depth)) = app.doc.slot(selected) else {
        // 案内は `add_block` と同じ
        add_block(hwnd, app, selected, "");
        return;
    };
    // 仮の項目を入れておき、その前後の本文を編集画面に渡す
    let mut doc = app.doc.clone();
    doc.insert(at, Block::new(Kind::Item(depth), "x"));
    let form = Form {
        depth,
        ..Form::default()
    };
    if let Some(form) = item::edit(hwnd, form, context(&doc, at, false)) {
        change(hwnd, app, |doc| {
            doc.insert(at, Block::new(Kind::Item(depth), &form.to_config()));
            Some(at)
        });
    }
}

fn context(doc: &Document, index: usize, is_parent: bool) -> item::Context {
    let (before, after) = doc.around(index);
    item::Context {
        before,
        after,
        aliases: existing::collect_aliases(&doc.render()),
        target: sample_target(doc, index),
        is_parent,
    }
}

/// その項目が表示される対象の例（「試す対象」の最初の値）
///
/// 決め打ちの `file.txt` だと、画像やフォルダの項目を開くたびに
/// 「この対象では表示されません」から始まってしまう。
fn sample_target(doc: &Document, index: usize) -> String {
    fn find(items: &[MenuItem], line: u32) -> Option<&MenuItem> {
        items.iter().find_map(|item| match item.line == line {
            true => Some(item),
            false => find(&item.submenu, line),
        })
    }
    let parsed = config::parse(&doc.render());
    let kind = find(&parsed.config.apps, doc.lines_of(index).start)
        .and_then(|item| item.extensions.first().cloned());
    match kind.as_deref() {
        Some("folder") => {
            // フォルダかどうかは実物で見分けるので、必ずあるものを使う
            std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string())
        }
        Some(kind) if kind.starts_with('.') => format!(r"C:\folder\file{}", kind),
        _ => live::DEFAULT_TARGET.to_string(),
    }
}

fn edit(hwnd: HWND, app: &mut App, index: usize) {
    if let Some(mut spec) = app.doc.blocks[index].section().map(str::to_string) {
        while let Some(answer) = ask_section(hwnd, app, "見出しの編集", &spec) {
            if change(hwnd, app, |doc| {
                doc.replace(index, &format!("[{}]", answer.trim()));
                Some(index)
            }) {
                break;
            }
            spec = answer;
        }
        return;
    }
    if app.doc.is_separator(index) {
        edit_text(
            hwnd,
            app,
            index,
            "区切り線です。表示する拡張子を限るときは --- [.png .jpg] のように書きます。",
        );
        return;
    }

    let Some(form) = Form::from_item(&app.doc.blocks[index].text()) else {
        edit_text(
            hwnd,
            app,
            index,
            "この項目はフォームで表せない書き方をしているので、文字のまま直してください。",
        );
        return;
    };
    let before = form.to_config();
    let context = context(&app.doc, index, app.doc.is_parent(index));
    if let Some(form) = item::edit(hwnd, form, context) {
        let after = form.to_config();
        // 何も変えていなければ、行の並べ方やコメントもそのまま残す
        if after != before {
            change(hwnd, app, |doc| {
                doc.replace(index, &after);
                Some(index)
            });
        }
    }
}

fn edit_text(hwnd: HWND, app: &mut App, index: usize, label: &str) {
    let kind = app.doc.blocks[index].kind;
    let mut initial = app.doc.blocks[index].text();
    loop {
        let answer = ask(
            hwnd,
            &Ask {
                title: "文字のまま編集",
                label,
                choices: Vec::new(),
                initial,
                multiline: true,
                check: &|text| check_text(kind, text),
            },
        );
        let Some(text) = answer else {
            return;
        };
        if change(hwnd, app, |doc| {
            doc.replace(index, &text);
            Some(index)
        }) {
            return;
        }
        initial = text;
    }
}

/// 1 つのものを書き換える範囲に収まっているか
///
/// 階層や種類まで変えられると、下にある項目の親が入れ替わる。
fn check_text(kind: Kind, text: &str) -> Result<(), String> {
    match kind {
        Kind::Item(depth) => match config::read_item(text) {
            Some(item) if item.depth == depth => Ok(()),
            Some(_) => Err("行頭の > の数は変えられません。\n階層を変えるには「別の場所へ移す...」を使ってください。".into()),
            None => Err("1 つの項目として読めません。\n項目を増やすには、一覧の「追加」を使ってください。".into()),
        },
        _ => {
            let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
            match (lines.next().and_then(config::as_section), lines.next()) {
                (Some(spec), None)
                    if !spec.trim().eq_ignore_ascii_case(config::SETTINGS_SECTION) =>
                {
                    Ok(())
                }
                _ => Err("見出しは [.png .jpg] の形で、1 行で書いてください。".into()),
            }
        }
    }
}

fn ask_section(hwnd: HWND, app: &App, title: &str, initial: &str) -> Option<String> {
    let aliases = existing::collect_aliases(&app.doc.render());
    let mut choices: Vec<(String, String)> = existing::extension_aliases(&aliases)
        .into_iter()
        .map(|alias| {
            let value = format!("@{}", alias.name);
            (
                format!("{}   {}", value, existing::head(&alias.value, 40)),
                value,
            )
        })
        .collect();
    choices.extend(presets::PRESETS.iter().map(|preset| {
        (
            format!("{}   {}", preset.label, preset.extensions),
            preset.extensions.to_string(),
        )
    }));

    ask(
        hwnd,
        &Ask {
            title,
            label: "この見出しの下に入れる項目を、どの拡張子のときに表示しますか\n先頭のドットを付けて、空白で区切って並べます（file は全ファイル、folder はフォルダ）",
            choices,
            initial: initial.to_string(),
            multiline: false,
            check: &|text| {
                if text.trim().is_empty() {
                    return Err("拡張子を入れてください。".into());
                }
                check_text(Kind::Section, &format!("[{}]", text.trim()))
            },
        },
    )
}

fn delete(hwnd: HWND, app: &mut App, index: usize) {
    let inside = app.doc.inside(index);
    if inside > 0 {
        let is_section = app.doc.blocks[index].kind == Kind::Section;
        // 見出しを消すと中身の行き場が無くなるので、移す先を選んでもらう
        let places: Vec<usize> = (0..app.doc.blocks.len())
            .filter(|i| is_section && *i != index && app.doc.blocks[*i].kind == Kind::Section)
            .collect();
        let names = names(&app.doc);
        let mut rows = vec!["中の項目も一緒に削除する".to_string()];
        rows.extend(
            places
                .iter()
                .map(|i| format!("中の項目は残して、こちらへ移す → {}", names[*i])),
        );
        if !is_section {
            rows.push("中の項目は残して、1 つ外側に出す".to_string());
        }
        let picked = list(
            hwnd,
            "削除",
            &format!(
                "{}\n中に {} 件あります。どうするかを選んでください。\n残す項目の拡張子は、入る先に合わせて変わります（項目に自分の指定があるときを除く）。",
                existing::head(&names[index], 60),
                inside
            ),
            &rows,
            Some(0),
            &["削除"],
        );
        let Some((_, Some(row))) = picked else {
            return;
        };
        if row > 0 {
            change(hwnd, app, |doc| match places.get(row - 1) {
                Some(place) => Some(doc.merge_into(index, *place)),
                None => {
                    doc.unwrap_submenu(index);
                    Some(index)
                }
            });
            return;
        }
    }
    change(hwnd, app, |doc| {
        let parent = doc.parent(index);
        doc.remove(index);
        // 続けて消せるよう、同じ場所に来たものを選んでおく
        if doc
            .blocks
            .get(index)
            .is_some_and(|block| block.level().is_some())
        {
            Some(index)
        } else {
            parent
        }
    });
}

fn duplicate(hwnd: HWND, app: &mut App, index: usize) {
    let inside = app.doc.inside(index);
    let mut with_contents = false;
    if inside > 0 {
        let picked = list(
            hwnd,
            "複製",
            &format!(
                "{}\n中に {} 件あります。どこまで複製するかを選んでください。",
                existing::head(&names(&app.doc)[index], 60),
                inside
            ),
            &[
                "これだけを複製する（中は空）".to_string(),
                "中の項目も一緒に複製する".to_string(),
            ],
            Some(0),
            &["複製"],
        );
        let Some((_, Some(row))) = picked else {
            return;
        };
        with_contents = row == 1;
    }
    change(hwnd, app, |doc| Some(doc.duplicate(index, with_contents)));
}

fn move_elsewhere(hwnd: HWND, app: &mut App, index: usize) {
    let inside = app.doc.subtree(index);
    let current = app.doc.parent(index);
    let places: Vec<usize> = (0..app.doc.blocks.len())
        .filter(|i| !inside.contains(i) && app.doc.is_parent(*i))
        .collect();
    let names = names(&app.doc);
    let rows: Vec<String> = places
        .iter()
        .map(|i| {
            let level = app.doc.blocks[*i].level().unwrap_or(0);
            let here = if Some(*i) == current {
                "（いまの場所）"
            } else {
                ""
            };
            format!("{}{}{}", "　　".repeat(level), names[*i], here)
        })
        .collect();

    let picked = list(
        hwnd,
        "別の場所へ移す",
        "移す先を選んでください。その中のいちばん下に入ります。\n表示する拡張子は、移した先の見出しに合わせて変わります（項目に自分の指定があるときを除く）。",
        &rows,
        places.iter().position(|i| Some(*i) == current),
        &["ここへ移す"],
    );
    if let Some((_, Some(row))) = picked {
        let parent = places[row];
        change(hwnd, app, |doc| Some(doc.move_into(index, parent)));
    }
}

// ---------------------------------------------------------------------------
// 全体設定と別名
// ---------------------------------------------------------------------------

/// 全体設定 1 つぶん（名前・説明・選べる値）
type Setting = (
    &'static str,
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

const SETTINGS: &[Setting] = &[
    (
        "menu-position",
        "メニューを出す位置",
        "画面の座標で決めるときは 100,200 のように入れます。",
        &[
            ("マウスカーソルの位置（既定）", "cursor"),
            ("前面のウィンドウの中央", "window"),
            ("画面の中央", "screen"),
        ],
    ),
    (
        "select-first",
        "先頭の項目を選んだ状態で開く",
        "キーボードで選ぶときに、↓ を 1 回省けます。",
        &[("選ばない（既定）", "no"), ("選んでおく", "yes")],
    ),
    (
        "icons",
        "アイコンの表示",
        "auto は、アイコンを決めていない項目にもアプリのアイコンを出します。",
        &[
            ("決めた項目だけ出す（既定）", "specified"),
            ("すべての項目に出す", "auto"),
            ("出さない", "none"),
        ],
    ),
    (
        "delay",
        "起動の間隔",
        "複数選んだときに、1 つずつの起動のあいだを空けます（ミリ秒。10〜10000）。",
        &[
            ("空けない（既定）", "0"),
            ("0.3 秒", "300"),
            ("1 秒", "1000"),
        ],
    ),
    (
        "confirm-over",
        "確認を出す起動の数",
        "一度に起動する数がこれを超えると、実行の前に確認します。",
        &[
            ("20 を超えたら（既定）", "20"),
            ("10 を超えたら", "10"),
            ("5 を超えたら", "5"),
            ("確認しない", "off"),
        ],
    ),
];

fn edit_settings(hwnd: HWND, app: &mut App) {
    let mut row = 0;
    loop {
        let rows: Vec<String> = SETTINGS
            .iter()
            .map(|(key, name, _, choices)| {
                let shown = match app.doc.setting(key) {
                    None => choices[0].0.to_string(),
                    Some(value) => choices
                        .iter()
                        .find(|(_, choice)| choice.eq_ignore_ascii_case(&value))
                        .map_or(value, |(label, _)| label.to_string()),
                };
                format!("{}： {}", name, shown)
            })
            .collect();
        let picked = list(
            hwnd,
            "全体設定",
            "メニュー全体に効く設定です。",
            &rows,
            Some(row),
            &["変更..."],
        );
        let Some((_, Some(index))) = picked else {
            return;
        };
        row = index;

        let (key, name, help, choices) = SETTINGS[index];
        let value = ask(
            hwnd,
            &Ask {
                title: name,
                label: &format!("{}\n空にすると既定に戻ります。", help),
                choices: choices
                    .iter()
                    .map(|(label, value)| (label.to_string(), value.to_string()))
                    .collect(),
                initial: app.doc.setting(key).unwrap_or_default(),
                multiline: false,
                check: &|text| {
                    if text.trim().is_empty() {
                        return Ok(());
                    }
                    first_error(&format!("[extrun]\r\n{} = {}\r\n", key, text))
                },
            },
        );
        if let Some(value) = value {
            let selected = selected_line(hwnd, app);
            change(hwnd, app, |doc| {
                doc.set_setting(key, &value);
                reselect(doc, &selected)
            });
        }
    }
}

fn first_error(text: &str) -> Result<(), String> {
    match config::parse(text).errors().next() {
        Some(diag) => Err(diag.message.clone()),
        None => Ok(()),
    }
}

/// 注意の一覧を出し、選ばれたものの場所へ移る
fn show_warnings(hwnd: HWND, app: &mut App) {
    let names = names(&app.doc);
    let rows: Vec<String> = app
        .warnings
        .iter()
        .map(|(index, text)| {
            // 別名は一覧に並ばないので名前が空になる
            let name = match names[*index].as_str() {
                "" => app.doc.blocks[*index].text().trim().to_string(),
                name => name.to_string(),
            };
            format!("{}　→　{}", existing::head(&name, 40), text)
        })
        .collect();
    let picked = list(
        hwnd,
        "注意の一覧",
        "このままでも保存できますが、思ったとおりに動かないかもしれない所です。\n選んで「移動」を押すと、その項目へ移ります。",
        &rows,
        Some(0),
        &["移動"],
    );
    let Some((_, Some(row))) = picked else {
        return;
    };
    let index = app.warnings[row].0;

    if let Some(alias) = app.doc.alias_blocks().iter().position(|at| *at == index) {
        edit_aliases(hwnd, app, alias);
        return;
    }
    // 絞り込みで隠れているなら、全体の表示に戻す
    if !app.nodes.iter().any(|(at, _)| *at == index) {
        unsafe { set_text(hwnd, ID_VIEW, "") };
    }
    let folded = folded(hwnd, app);
    show_tree(hwnd, app, Some(index));
    fold(hwnd, app, &folded);
    unsafe { SetFocus(GetDlgItem(hwnd, ID_TREE as i32)) };
}

/// `row` は最初に選んでおく行
fn edit_aliases(hwnd: HWND, app: &mut App, mut row: usize) {
    loop {
        let blocks = app.doc.alias_blocks();
        let rows: Vec<String> = blocks
            .iter()
            .map(|index| app.doc.blocks[*index].text().trim().to_string())
            .collect();
        let picked = list(
            hwnd,
            "別名",
            "長いパスや拡張子の並びに付けた短い名前です。設定の中で @名前 と書くと、値に置き換わります。\n使われている別名は、削除や名前の変更ができません。",
            &rows,
            Some(row.min(rows.len().saturating_sub(1))),
            // 先頭はダブルクリックと Enter でも動く。別名が無ければ追加だけ
            if rows.is_empty() {
                &["追加..."]
            } else {
                &["編集...", "追加...", "削除"]
            },
        );
        let Some((button, picked)) = picked else {
            return;
        };
        let button = if rows.is_empty() { 1 } else { button };
        row = picked.unwrap_or(0);
        let target = picked.and_then(|row| blocks.get(row).copied());
        let selected = selected_line(hwnd, app);

        match (button, target) {
            (2, Some(index)) => {
                change(hwnd, app, |doc| {
                    doc.remove(index);
                    reselect(doc, &selected)
                });
            }
            (0, Some(index)) => {
                let mut text = rows[row].clone();
                while let Some(answer) = ask_alias(hwnd, "別名の編集", text) {
                    if change(hwnd, app, |doc| {
                        doc.replace(index, &answer);
                        reselect(doc, &selected)
                    }) {
                        break;
                    }
                    text = answer;
                }
            }
            (1, _) => {
                let mut text = "@".to_string();
                while let Some(answer) = ask_alias(hwnd, "別名を追加", text) {
                    if change(hwnd, app, |doc| {
                        doc.add_alias(&answer);
                        reselect(doc, &selected)
                    }) {
                        row = rows.len();
                        break;
                    }
                    text = answer;
                }
            }
            _ => {}
        }
    }
}

fn ask_alias(hwnd: HWND, title: &str, initial: String) -> Option<String> {
    ask(
        hwnd,
        &Ask {
            title,
            label: "@名前 = 値 の形で入れてください。\n例: @apps = C:\\Program Files　　@画像 = .png .jpg .gif",
            choices: Vec::new(),
            initial,
            multiline: false,
            check: &|text| match config::as_alias_def(text.trim()) {
                Some((_, value)) if !value.is_empty() => Ok(()),
                _ => Err("@名前 = 値 の形になっていません。\n名前に空白は使えません。".into()),
            },
        },
    )
    .map(|text| text.trim().to_string())
}

/// 選んでいるものの字面（位置がずれる変更のあとで選び直すため）
fn selected_line(hwnd: HWND, app: &App) -> Option<String> {
    selection(hwnd, app).map(|index| app.doc.blocks[index].text())
}

fn reselect(doc: &Document, text: &Option<String>) -> Option<usize> {
    let text = text.as_ref()?;
    doc.blocks.iter().position(|block| block.text() == *text)
}

// ---------------------------------------------------------------------------
// ファイル
// ---------------------------------------------------------------------------

fn save(hwnd: HWND, app: &mut App) -> bool {
    match app.store.changed_outside() {
        Ok(true) => {
            let answer = message(
                hwnd,
                "開いたあとに、設定ファイルがほかのアプリで書き換えられています。\n\nこの画面の内容で上書きしますか？（今のファイルの内容は .bak に残ります）",
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            );
            if answer != IDYES {
                return false;
            }
        }
        Ok(false) => {}
        // 読めないなら書けもしない。理由は下の保存で出る
        Err(_) => {}
    }

    let text = app.doc.render();
    match app.store.save(&text) {
        Ok(()) => {
            app.saved = text;
            show_status(hwnd, app);
            true
        }
        Err(error) => {
            warn(
                hwnd,
                &format!(
                    "保存できませんでした。\n{}\n\n{}",
                    app.store.path.display(),
                    error
                ),
            );
            false
        }
    }
}

/// 未保存の変更を捨ててよいか
fn may_discard(hwnd: HWND, app: &App) -> bool {
    !app.dirty()
        || message(
            hwnd,
            "保存していない変更があります。捨てて読み直しますか？",
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
}

fn reload(hwnd: HWND, app: &mut App) {
    if !may_discard(hwnd, app) {
        return;
    }
    let path: PathBuf = app.store.path.clone();
    match Store::open(path) {
        Ok((store, text)) => {
            *app = App::load(store, text);
            show_all(hwnd, app, None);
        }
        Err(reason) => warn(
            hwnd,
            &format!("設定ファイルを開けませんでした。\n\n{}", reason),
        ),
    }
}

fn close(hwnd: HWND, app: &mut App) {
    if app.dirty() {
        match message(
            hwnd,
            "変更を保存しますか？",
            MB_YESNOCANCEL | MB_ICONQUESTION,
        ) {
            IDYES if save(hwnd, app) => {}
            IDNO => {}
            _ => return,
        }
    }
    unsafe { EndDialog(hwnd, 0) };
}

// ---------------------------------------------------------------------------
// 一覧に映す
// ---------------------------------------------------------------------------

/// 「表示」の一覧から作り直す
fn show_all(hwnd: HWND, app: &mut App, selected: Option<usize>) {
    let parsed = config::parse(&app.doc.render());
    let typed = unsafe { get_text(hwnd, ID_VIEW) };
    let mut labels = vec![WHOLE.to_string()];
    labels.extend(
        kinds(&parsed.config.apps)
            .into_iter()
            .map(|kind| match kind.as_str() {
                "file" => "file（拡張子の無いファイル）".to_string(),
                "folder" => "folder（フォルダ）".to_string(),
                _ => kind,
            }),
    );
    unsafe {
        // 一覧を作り直すと欄も空になる
        combo_fill(hwnd, ID_VIEW, &labels);
        set_text(hwnd, ID_VIEW, &typed);
    }

    // `--check` と同じ警告を、項目に結び付けておく
    let mut diags = parsed.diags;
    check::collect_item_diags(&parsed.config.apps, &(0..u32::MAX), &mut diags);
    app.warnings = diags
        .into_iter()
        .filter_map(|diag| {
            let index = app.doc.at_line(diag.line)?;
            // 作ったばかりのサブメニュー。「パスがない」では何をすればよいか読めない
            let empty = diag.message.starts_with("実行するパスがありません");
            let message = if empty && app.doc.is_parent(index) {
                "まだ中に項目がありません。これを選んだまま「項目...」を押すと追加できます"
                    .to_string()
            } else {
                diag.message
            };
            Some((index, message))
        })
        .collect();

    show_tree(hwnd, app, selected);
}

/// 設定に出てくる対象の種類（「拡張子の無いファイル」と「フォルダ」は必ず並べる）
fn kinds(items: &[MenuItem]) -> Vec<String> {
    fn walk(items: &[MenuItem], found: &mut BTreeSet<String>) {
        for item in items {
            found.extend(item.extensions.iter().cloned());
            walk(&item.submenu, found);
        }
    }
    let mut found = BTreeSet::new();
    walk(items, &mut found);
    found.remove("file");
    found.remove("folder");
    found
        .into_iter()
        .chain(["file".to_string(), "folder".to_string()])
        .collect()
}

/// 木に並べる 1 行
struct Node {
    index: usize,
    children: Vec<Node>,
}

/// 設定ファイルの並びのまま
fn whole(doc: &Document) -> Vec<Node> {
    fn walk(doc: &Document, range: Range<usize>) -> Vec<Node> {
        let mut nodes = Vec::new();
        let mut index = range.start;
        while index < range.end {
            let inside = doc.subtree(index);
            // 別名と全体設定は専用のボタンから変える
            if matches!(doc.blocks[index].kind, Kind::Section | Kind::Item(_)) {
                nodes.push(Node {
                    index,
                    children: walk(doc, index + 1..inside.end),
                });
            }
            index = inside.end;
        }
        nodes
    }
    walk(doc, 0..doc.blocks.len())
}

/// その対象を選んだときに、実際に出るメニューの形
fn menu_for(doc: &Document, targets: &[Target]) -> Vec<Node> {
    fn convert(items: &[MenuItem], doc: &Document) -> Vec<Node> {
        items
            .iter()
            .filter_map(|item| {
                Some(Node {
                    index: doc.at_line(item.line)?,
                    children: convert(&item.submenu, doc),
                })
            })
            .collect()
    }
    let parsed = config::parse(&doc.render());
    convert(
        &filter::filter_menu_items(&parsed.config.apps, targets),
        doc,
    )
}

/// 項目の位置ごとの、一覧に出す名前
fn names(doc: &Document) -> Vec<String> {
    fn walk(items: &[MenuItem], doc: &Document, names: &mut [String]) {
        for item in items {
            if let Some(index) = doc.at_line(item.line) {
                names[index] = if item.is_separator() {
                    "────────".to_string()
                } else {
                    item.name.clone()
                };
                // 自分だけの拡張子を持つものは、それも見えるように
                if let Some(spec) = doc.blocks[index].item().and_then(|raw| raw.extensions) {
                    names[index].push_str(&format!("   [{}]", existing::head(&spec, 40)));
                }
            }
            walk(&item.submenu, doc, names);
        }
    }
    let mut names: Vec<String> = doc
        .blocks
        .iter()
        .map(|block| {
            block
                .section()
                .map(|spec| {
                    let label = presets::find(spec)
                        .map(|index| format!("   {}", presets::PRESETS[index].label))
                        .unwrap_or_default();
                    format!("[{}]{}", existing::head(spec.trim(), 60), label)
                })
                .unwrap_or_default()
        })
        .collect();
    walk(&config::parse(&doc.render()).config.apps, doc, &mut names);
    names
}

/// 「拡張子」の欄に書かれた種類（空なら設定ファイル全体）
fn view(hwnd: HWND) -> Vec<String> {
    parse_kinds(&unsafe { get_text(hwnd, ID_VIEW) })
}

/// 打ち込まれた文字を対象の種類に直す
///
/// `png` も `*.png` も `写真.PNG` も `.png` と読む。括弧から後ろは一覧に
/// 添えてある説明なので捨てる。
fn parse_kinds(text: &str) -> Vec<String> {
    let mut kinds: Vec<String> = Vec::new();
    for word in text.split([' ', '　', ',', ';', '、']) {
        let word = word.split('（').next().unwrap_or("").to_lowercase();
        let kind = match (word.as_str(), word.rsplit('.').next()) {
            ("file" | "folder", _) => word,
            (_, Some(ext)) if !ext.is_empty() => format!(".{}", ext),
            _ => continue,
        };
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    kinds
}

/// 種類ごとに 1 つずつ選んだことにする（`multi` なら 1 種類でも 2 つ）
fn targets_of(kinds: &[String], multi: bool) -> Vec<Target> {
    let mut targets: Vec<Target> = kinds
        .iter()
        .map(|kind| Target {
            file_type: kind.clone(),
            path: PathBuf::new(),
        })
        .collect();
    if multi && targets.len() == 1 {
        targets.push(targets[0].clone());
    }
    targets
}

/// 今の内容（未保存のものも含む）で、実際のメニューを出す
fn show_menu(hwnd: HWND, app: &App) {
    let targets = targets_of(&view(hwnd), unsafe { checked(hwnd, ID_MULTI) });
    if targets.is_empty() {
        warn(
            hwnd,
            "どの拡張子のメニューを見るかを、左の「拡張子」に入れてください。\n例: .png　　.png .jpg（種類の違うものを一緒に選んだとき）",
        );
        unsafe { SetFocus(GetDlgItem(hwnd, ID_VIEW as i32)) };
        return;
    }
    let config = config::parse(&app.doc.render()).config;
    if filter::filter_menu_items(&config.apps, &targets).is_empty() {
        warn(hwnd, &filter::empty_menu_message(&targets));
        return;
    }
    menu::show_menu_only(&config, &targets);
    // メニューは見えないウィンドウが前面に出て開くので、戻ってくる
    unsafe { SetForegroundWindow(hwnd) };
}

fn show_tree(hwnd: HWND, app: &mut App, selected: Option<usize>) {
    let kinds = view(hwnd);
    let roots = if app.broken.is_some() {
        Vec::new()
    } else if kinds.is_empty() {
        whole(&app.doc)
    } else {
        let multi = unsafe { checked(hwnd, ID_MULTI) };
        menu_for(&app.doc, &targets_of(&kinds, multi))
    };
    let names = names(&app.doc);
    let warned: HashSet<usize> = app.warnings.iter().map(|(index, _)| *index).collect();

    unsafe {
        let tree = GetDlgItem(hwnd, ID_TREE as i32);
        SendMessageW(tree, WM_SETREDRAW, 0, 0);
        SendMessageW(tree, TVM_DELETEITEM, 0, TVI_ROOT);
        app.nodes.clear();
        insert(tree, TVI_ROOT, &roots, &names, &warned, &mut app.nodes);
        for (_, handle) in &app.nodes {
            SendMessageW(tree, TVM_EXPAND, TVE_EXPAND as WPARAM, *handle as LPARAM);
        }

        let target = app
            .nodes
            .iter()
            .find(|(index, _)| Some(*index) == selected)
            .or(app.nodes.first());
        if let Some((_, handle)) = target {
            SendMessageW(
                tree,
                TVM_SELECTITEM,
                TVGN_CARET as WPARAM,
                *handle as LPARAM,
            );
        }
        SendMessageW(tree, WM_SETREDRAW, 1, 0);
        InvalidateRect(tree, null_mut(), 1);
        if let Some((_, handle)) = target {
            SendMessageW(tree, TVM_ENSUREVISIBLE, 0, *handle as LPARAM);
        }
        // 2 種類以上なら、もともと 2 つ以上選んでいる
        enable(hwnd, ID_MULTI, kinds.len() == 1);
    }
    show_selection(hwnd, app);
    show_status(hwnd, app);
}

unsafe fn insert(
    tree: HWND,
    parent: HTREEITEM,
    nodes: &[Node],
    names: &[String],
    warned: &HashSet<usize>,
    found: &mut Vec<(usize, HTREEITEM)>,
) {
    for node in nodes {
        let is_warned = warned.contains(&node.index);
        let mark = if is_warned { "⚠ " } else { "" };
        let mut text = to_wide(&format!("{}{}", mark, names[node.index]));
        unsafe {
            let mut data: TVINSERTSTRUCTW = std::mem::zeroed();
            data.hParent = parent;
            data.hInsertAfter = TVI_LAST;
            data.Anonymous.item.mask = TVIF_TEXT | TVIF_PARAM;
            data.Anonymous.item.lParam = is_warned as LPARAM;
            data.Anonymous.item.pszText = text.as_mut_ptr();
            let handle = SendMessageW(tree, TVM_INSERTITEMW, 0, &data as *const _ as LPARAM);
            found.push((node.index, handle));
            insert(tree, handle, &node.children, names, warned, found);
        }
    }
}

/// 木で選んでいるものの位置
fn selection(hwnd: HWND, app: &App) -> Option<usize> {
    let handle = unsafe {
        SendMessageW(
            GetDlgItem(hwnd, ID_TREE as i32),
            TVM_GETNEXTITEM,
            TVGN_CARET as WPARAM,
            0,
        )
    };
    app.nodes
        .iter()
        .find(|(_, other)| handle != 0 && *other == handle)
        .map(|(index, _)| *index)
}

/// 畳んであるものの字面
fn folded(hwnd: HWND, app: &App) -> HashSet<String> {
    let tree = unsafe { GetDlgItem(hwnd, ID_TREE as i32) };
    app.nodes
        .iter()
        .filter(|(index, handle)| {
            let state = unsafe {
                SendMessageW(
                    tree,
                    TVM_GETITEMSTATE,
                    *handle as WPARAM,
                    TVIS_EXPANDED as LPARAM,
                )
            };
            app.doc.subtree(*index).len() > 1 && state as u32 & TVIS_EXPANDED == 0
        })
        .map(|(index, _)| app.doc.blocks[*index].text())
        .collect()
}

/// 畳み直す（選んでいるものが隠れるなら開いたままにする）
fn fold(hwnd: HWND, app: &App, folded: &HashSet<String>) {
    let mut keep = Vec::new();
    let mut current = selection(hwnd, app);
    while let Some(index) = current {
        current = app.doc.parent(index);
        keep.extend(current);
    }
    let tree = unsafe { GetDlgItem(hwnd, ID_TREE as i32) };
    for (index, handle) in &app.nodes {
        if !keep.contains(index) && folded.contains(&app.doc.blocks[*index].text()) {
            unsafe {
                SendMessageW(tree, TVM_EXPAND, TVE_COLLAPSE as WPARAM, *handle as LPARAM);
            }
        }
    }
}

/// 選んでいるものの中身と、押せるボタン
fn show_selection(hwnd: HWND, app: &App) {
    let selected = selection(hwnd, app);
    let usable = app.broken.is_none();
    // 絞り込んだ表示では、隣に見えているものが設定ファイルの上では離れている
    let kinds = view(hwnd);
    let whole = kinds.is_empty();

    let detail = match (&app.broken, selected) {
        (Some(errors), _) => format!(
            "設定ファイルの書き方に問題があるので、一覧にできません。\r\n「テキストで開く」で直してから「読み直す」を押してください。\r\n\r\n{}",
            errors
        ),
        (None, Some(index)) => {
            let mut out = String::new();
            for (_, text) in app.warnings.iter().filter(|(at, _)| *at == index) {
                out.push_str(&format!("注意　{}\r\n", text));
            }
            out.push_str(&app.doc.blocks[index].text());
            out
        }
        (None, None) if !whole => {
            filter::empty_menu_message(&targets_of(&kinds, false)).replace('\n', "\r\n")
        }
        (None, None) => {
            "まだ何もありません。「拡張子の見出し...」で、どの拡張子のメニューを作るかを決めてください。"
                .to_string()
        }
    };

    let is_item = selected.is_some_and(|index| matches!(app.doc.blocks[index].kind, Kind::Item(_)));
    unsafe {
        set_text(hwnd, ID_DETAIL, &detail);
        for id in [
            ID_ADD_ITEM,
            ID_ADD_SUBMENU,
            ID_ADD_SEPARATOR,
            ID_ADD_SECTION,
            ID_SETTINGS,
            ID_ALIASES,
            ID_VIEW,
            ID_SHOW_MENU,
        ] {
            enable(hwnd, id, usable);
        }
        for id in [ID_EDIT, ID_EDIT_TEXT, ID_DUPLICATE, ID_DELETE] {
            enable(hwnd, id, usable && selected.is_some());
        }
        enable(hwnd, ID_MOVE, usable && is_item);
        for (id, down) in [(ID_UP, false), (ID_DOWN, true)] {
            let movable = selected.is_some_and(|index| app.doc.can_move(index, down));
            enable(hwnd, id, usable && whole && movable);
        }
        enable(hwnd, ID_OPEN, app.store.exists());
        enable(hwnd, ID_UNDO, !app.undo.is_empty());
        enable(hwnd, ID_REDO, !app.redo.is_empty());

        // 押したボタンが灰色になると、キーボードの行き先が無くなる
        let focus = GetFocus();
        if focus.is_null() || IsWindowEnabled(focus) == 0 {
            SetFocus(GetDlgItem(hwnd, ID_TREE as i32));
        }
    }
}

fn is_enabled(hwnd: HWND, id: u16) -> bool {
    unsafe { IsWindowEnabled(GetDlgItem(hwnd, id as i32)) != 0 }
}

/// 題名と下の帯
fn show_status(hwnd: HWND, app: &App) {
    let dirty = app.dirty();
    let mut status = if dirty {
        "未保存の変更があります".to_string()
    } else {
        "保存済み".to_string()
    };
    if app.broken.is_some() {
        status = "書き方に問題があります".to_string();
    } else if !app.warnings.is_empty() {
        status.push_str(&format!("　／　⚠ 注意 {} 件", app.warnings.len()));
    }
    let title = to_wide(&format!("{}{}", if dirty { "* " } else { "" }, APP_NAME));
    unsafe {
        set_text(hwnd, ID_STATUS, &status);
        SetWindowTextW(hwnd, title.as_ptr());
        enable(hwnd, ID_SAVE, dirty);
        enable(
            hwnd,
            ID_WARNINGS,
            app.broken.is_none() && !app.warnings.is_empty(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const 見本: &str = "[extrun]\r\nicons = auto\r\n\
        [.png .jpg]\r\n開く | a.exe\r\n変換\r\n> PNG に [-.png] | b.exe\r\n\
        ---\r\nまとめて | c.exe\r\n :when multi\r\n\
        [file]\r\nメモ | d.exe\r\n";

    fn 形(doc: &Document, nodes: &[Node]) -> String {
        let names = names(doc);
        fn 辿る(nodes: &[Node], names: &[String]) -> String {
            nodes
                .iter()
                .map(|node| {
                    let 中 = 辿る(&node.children, names);
                    if 中.is_empty() {
                        names[node.index].clone()
                    } else {
                        format!("{}({})", names[node.index], 中)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        }
        辿る(nodes, &names)
    }

    #[test]
    fn 全体の表示は設定ファイルの並びのまま() {
        let doc = Document::parse(見本);
        assert_eq!(
            形(&doc, &whole(&doc)),
            "[.png .jpg](開く, 変換(PNG に   [-.png]), ────────, まとめて), [file]   すべてのファイル(メモ)"
        );
    }

    #[test]
    fn 拡張子は打ちやすい書き方でも読める() {
        assert_eq!(parse_kinds("png"), [".png"]);
        assert_eq!(
            parse_kinds("*.PNG, .jpg　写真.png folder（フォルダ） file"),
            [".png", ".jpg", "folder", "file"]
        );
        assert!(parse_kinds("").is_empty());
        assert!(parse_kinds(" . ").is_empty());
    }

    /// メニューに出るものと同じ絞り込みを通す
    #[test]
    fn 対象を選ぶと実際のメニューの形になる() {
        fn メニュー(doc: &Document, text: &str, multi: bool) -> Vec<Node> {
            menu_for(doc, &targets_of(&parse_kinds(text), multi))
        }
        let doc = Document::parse(見本);
        assert_eq!(
            形(&doc, &メニュー(&doc, ".jpg", false)),
            "開く, 変換(PNG に   [-.png]), ────────, メモ"
        );
        assert!(形(&doc, &メニュー(&doc, ".jpg", true)).contains("まとめて"));
        assert_eq!(形(&doc, &メニュー(&doc, ".txt", false)), "メモ");
        // 種類を混ぜると、すべてに当てはまるものだけ。2 つ以上なので :when multi も出る
        assert_eq!(
            形(&doc, &メニュー(&doc, ".png .jpg", false)),
            "開く, ────────, まとめて, メモ"
        );
        assert_eq!(形(&doc, &メニュー(&doc, ".png .txt", false)), "メモ");
    }

    #[test]
    fn 試す対象は項目に合うものから始める() {
        let doc = Document::parse(見本);
        let 位置 = |名前: &str| {
            doc.blocks
                .iter()
                .position(|b| b.text().contains(名前))
                .unwrap()
        };
        assert_eq!(sample_target(&doc, 位置("開く")), r"C:\folder\file.png");
        assert_eq!(sample_target(&doc, 位置("PNG に")), r"C:\folder\file.jpg");
        assert_eq!(sample_target(&doc, 位置("メモ")), live::DEFAULT_TARGET);
    }

    #[test]
    fn 開いただけでは未保存にならない() {
        let path = std::env::temp_dir().join(format!("extrun-make-dirty-{}", std::process::id()));
        for 本文 in [
            "[.png]\r\nX | a.exe\r\n",
            "[.png]\r\nX | a.exe",
            "[.png]\nX | a.exe\r\nY | b.exe\n",
        ] {
            std::fs::write(&path, 本文).unwrap();
            let (store, text) = Store::open(path.clone()).unwrap();
            let mut app = App::load(store, text);
            assert!(!app.dirty(), "{:?}", 本文);
            app.doc.remove(1);
            assert!(app.dirty(), "{:?}", 本文);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn 元に戻してやり直せる() {
        let path = std::env::temp_dir().join(format!("extrun-make-undo-{}", std::process::id()));
        std::fs::write(&path, 見本).unwrap();
        let (store, text) = Store::open(path.clone()).unwrap();
        std::fs::remove_file(path).unwrap();
        let mut app = App::load(store, text);
        assert_eq!(app.travel(true, None), None);

        let mut 後 = app.doc.clone();
        後.remove(2);
        app.replace(後.clone(), Some(2));
        // 何も変わらない操作は数えない
        app.replace(後.clone(), Some(5));

        assert_eq!(app.travel(true, Some(3)), Some(Some(2)));
        assert_eq!(app.doc.render(), 見本);
        assert!(!app.dirty());
        assert_eq!(app.travel(true, None), None);
        assert_eq!(app.travel(false, None), Some(Some(3)));
        assert_eq!(app.doc, 後);

        // 戻してから別の変更をすると、やり直す先は無くなる
        app.travel(true, None);
        app.replace(Document::parse("[.a]\r\n"), None);
        assert_eq!(app.travel(false, None), None);
    }

    #[test]
    fn 元に戻すキー() {
        assert_eq!(shortcut(WM_KEYDOWN, b'Z' as usize, true), Some(ID_UNDO));
        assert_eq!(shortcut(WM_KEYDOWN, b'Y' as usize, true), Some(ID_REDO));
        assert_eq!(shortcut(WM_KEYDOWN, b'Z' as usize, false), None);
        assert_eq!(shortcut(WM_KEYUP, b'Z' as usize, true), None);
    }

    #[test]
    fn 対象の種類を集める() {
        let parsed = config::parse(見本);
        assert_eq!(
            kinds(&parsed.config.apps),
            [".jpg", ".png", "file", "folder"]
        );
    }

    #[test]
    fn 文字のまま編集で階層と種類は変えられない() {
        let 項目 = Kind::Item(1);
        assert!(check_text(項目, "> X | a.exe\r\n :admin").is_ok());
        assert!(check_text(項目, "X | a.exe").is_err());
        assert!(check_text(項目, "> X | a.exe\r\n> Y | b.exe").is_err());
        assert!(check_text(項目, "").is_err());
        assert!(check_text(Kind::Section, "[.png]").is_ok());
        assert!(check_text(Kind::Section, "[extrun]").is_err());
        assert!(check_text(Kind::Section, "X | a.exe").is_err());
    }

    /// 選べる値は、どれも本体のパーサが受け付ける
    #[test]
    fn 全体設定の選択肢は書ける値だけ() {
        for (key, _, _, choices) in SETTINGS {
            for (_, value) in *choices {
                let text = format!("[extrun]\r\n{} = {}\r\n", key, value);
                assert_eq!(first_error(&text), Ok(()), "{}", text);
            }
        }
    }
}

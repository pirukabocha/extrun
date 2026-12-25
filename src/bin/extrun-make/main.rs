/*!
ExtRun の設定（`extrun-make.exe`）

設定ファイル全体を一覧で管理し、項目をフォームで編集する道具。

**ExtRun 本体とは独立している。** これが無くても設定は手で書ける、という
関係を保つ。書き込むのは「保存」を押したときの設定ファイルだけ。

- `manage.rs` — 一覧の画面（最初に開く）と保存
- `doc.rs` — 設定ファイルを書かれた行のまま持つ入れ物
- `item.rs` / `layout.rs` — 項目 1 つを編集する画面
- `form.rs` — フォームと設定ファイルの行き来
- `small.rs` — 小さなダイアログ
*/

mod clip;
mod doc;
mod edits;
mod existing;
mod form;
mod iconpick;
mod item;
mod layout;
mod live;
mod manage;
mod presets;
mod small;
mod store;
mod tips;
mod win;

use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

fn main() {
    // ウィンドウを作る前に宣言する（`extrun` 本体と同じ理由）
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    manage::run();
}

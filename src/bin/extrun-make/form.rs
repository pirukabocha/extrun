/*!
フォームの中身と、設定ファイルの項目との行き来（組み立てと読み戻し）

**このファイルがこのツールの中身**で、画面（`layout.rs` / `item.rs`）は
`Form` を埋めてここを呼ぶだけの入れ物にしてある。組み立てを画面の側に書くと
テストから触れなくなり、そのまま「動かしてみないと分からない」ものになる。

組み立てた文字列は、そのまま **`config::parse` に通せる**ことがテストで
確かめてある。エスケープの掛け方が正しいかどうかを字面で議論しても仕方が
ないので、**実際のパーサを通して名前が元に戻るか**で判定する。
*/

use extrun::config;
use extrun::text::{escape_name, escape_path, unescape, unescape_name};

use crate::doc::marker;

/// 拡張子の書き方
///
/// 下の 2 つは、入っている見出し（サブメニューの中なら親）からの**差分**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtStyle {
    /// 見出しと同じ（何も書かない）
    Inherit,
    /// この項目だけの拡張子を書く（`名前 [.png .jpg] | …`）
    PerItem,
    /// 見出しに足す（`名前 [+.svg]`）
    Add,
    /// 見出しから引く（`名前 [-.jpg]`）
    Remove,
}

impl ExtStyle {
    /// 各要素に付ける符号
    fn sign(self) -> &'static str {
        match self {
            ExtStyle::Add => "+",
            ExtStyle::Remove => "-",
            _ => "",
        }
    }
}

/// 読み戻した欄の、画面に出した姿と元の字面
///
/// **触っていない欄は元の字面のまま書き戻す。** 名前の `&PNG` や `@別名` は
/// 画面の姿から組み立て直すと別の書き方になるので、変えていないのに
/// 書き換わる、ということが起きないようにする。
#[derive(Debug, Clone, Default)]
pub struct Source {
    name: String,
    key: String,
    raw_name: String,
    app: String,
    raw_app: String,
}

/// `:when` の値
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenKind {
    Always,
    Single,
    Multi,
}

impl WhenKind {
    fn keyword(self) -> Option<&'static str> {
        match self {
            WhenKind::Always => None,
            WhenKind::Single => Some("single"),
            WhenKind::Multi => Some("multi"),
        }
    }
}

/// 画面に入力されている内容
///
/// **文字列はどれも「人が打ったそのまま」**で、エスケープは `to_config` が
/// 掛ける。ここで掛けてしまうと、画面に出す値と設定ファイルに書く値が
/// 混ざって、どちらを表示しているのか分からなくなる。
#[derive(Debug, Clone)]
pub struct Form {
    /// 階層（一覧の側で決まる。画面には出さない）
    pub depth: usize,
    /// 読み戻した元の字面（新しい項目なら `None`）
    pub source: Option<Source>,

    // --- ① どんな項目にするか ---
    pub name: String,
    /// アクセスキー（半角英数字 1 文字。空なら付けない）
    pub key: String,
    pub app: String,
    pub args: String,
    /// 引数を渡さない（行末を `|` で終える）
    ///
    /// 引数欄を空にするのと欄ごと省くのは仕様で意味が違う（前者は引数なし、
    /// 後者は `$p` が渡る）ので、チェックで区別できるようにしてある。
    pub no_args: bool,
    /// 複数選んだら 1 回でまとめて渡す（`+`）
    pub all_mode: bool,

    // --- ② どのファイルで表示するか ---
    pub extensions: String,
    pub ext_style: ExtStyle,

    // --- 詳細設定 ---
    pub confirm: bool,
    pub confirm_message: String,
    pub admin: bool,
    pub wait: bool,
    pub delay: bool,
    pub delay_ms: String,
    pub when: WhenKind,
    pub dir: String,
    pub icon: String,
}

impl Default for Form {
    fn default() -> Self {
        Form {
            depth: 0,
            source: None,
            name: String::new(),
            key: String::new(),
            app: String::new(),
            args: String::new(),
            no_args: false,
            all_mode: false,
            extensions: String::new(),
            ext_style: ExtStyle::Inherit,
            confirm: false,
            confirm_message: String::new(),
            admin: false,
            wait: false,
            delay: false,
            delay_ms: "300".to_string(),
            when: WhenKind::Always,
            dir: String::new(),
            icon: String::new(),
        }
    }
}

impl Form {
    /// 設定ファイルの項目を読み戻す（`to_config` の逆）
    ///
    /// **画面で表せない書き方なら `None`。** 組み立て直したものを同じ関数で
    /// 読み、欄がすべて一致したときだけ通す。表せない書き方を数え上げるやり方だと、
    /// 漏れた 1 つが「開いて OK を押しただけで壊れる」になる。
    pub fn from_item(text: &str) -> Option<Form> {
        let raw = config::read_item(text)?;

        let (name, position) = unescape_name(&raw.name);
        let letter = position.and_then(|at| name[at..].chars().next());
        // `名前 (&O)` は名前とキーに分ける。`&PNG` のように名前の中の文字に
        // 付いているときは名前を削らない
        let suffix = letter
            .map(|letter| format!("({letter})"))
            .unwrap_or_default();
        let shown = match name.strip_suffix(&suffix) {
            Some(rest) if !suffix.is_empty() && position == Some(name.len() - 2) => rest.trim_end(),
            _ => &name,
        };
        let source = Source {
            name: shown.to_string(),
            key: letter.map(String::from).unwrap_or_default(),
            app: raw.path.as_deref().map(unescape).unwrap_or_default(),
            raw_app: raw.path.clone().unwrap_or_default(),
            raw_name: raw.name.clone(),
        };

        let tokens: Vec<&str> = raw
            .extensions
            .iter()
            .flat_map(|spec| spec.split_whitespace())
            .collect();
        let ext_style = match tokens.first() {
            None => ExtStyle::Inherit,
            Some(token) if token.starts_with('+') => ExtStyle::Add,
            Some(token) if token.starts_with('-') => ExtStyle::Remove,
            Some(_) => ExtStyle::PerItem,
        };

        let form = Form {
            depth: raw.depth,
            name: source.name.clone(),
            key: source.key.clone(),
            app: source.app.clone(),
            args: raw.args.clone().unwrap_or_default(),
            no_args: raw.args.as_deref() == Some(""),
            all_mode: raw.all_mode,
            extensions: tokens
                .iter()
                .map(|token| token.strip_prefix(ext_style.sign()).unwrap_or(token))
                .collect::<Vec<_>>()
                .join(" "),
            ext_style,
            confirm: raw.confirm.is_some(),
            confirm_message: raw.confirm.clone().unwrap_or_default(),
            admin: raw.admin,
            wait: raw.wait,
            delay: raw.delay.is_some(),
            delay_ms: raw.delay.clone().unwrap_or_else(|| "300".to_string()),
            when: match raw.when.as_deref() {
                Some("single") => WhenKind::Single,
                Some("multi") => WhenKind::Multi,
                _ => WhenKind::Always,
            },
            dir: raw.dir.clone().unwrap_or_default(),
            icon: raw.icon.clone().unwrap_or_default(),
            source: Some(source),
        };

        (config::read_item(&form.to_config()) == Some(raw)).then_some(form)
    }

    /// 詳細設定の欄を使っているか
    pub fn uses_details(&self) -> bool {
        self.confirm
            || self.admin
            || self.wait
            || self.delay
            || !self.dir.is_empty()
            || !self.icon.is_empty()
    }

    /// 設定ファイルに書く数行を組み立てる
    pub fn to_config(&self) -> String {
        let mut out = marker(self.depth);

        // --- 項目の行 ---
        if self.all_mode {
            out.push_str("+ ");
        }
        match &self.source {
            Some(source) if source.name == self.name && source.key == self.key => {
                out.push_str(&source.raw_name);
            }
            _ => {
                out.push_str(&escape_name(self.name.trim()));
                out.push_str(&accesskey(&self.key));
            }
        }
        out.push_str(&self.extension_suffix());

        if !self.app.trim().is_empty() {
            out.push_str(" | ");
            match &self.source {
                Some(source) if source.app == self.app => out.push_str(&source.raw_app),
                _ => out.push_str(&escape_path(self.app.trim())),
            }

            // 欄を空にする（行末を `|` で終える）のと、欄ごと省くのは意味が違う。
            // 前者は引数なし、後者は `$p` が渡る
            if self.no_args {
                out.push_str(" |");
            } else if !self.args.trim().is_empty() {
                out.push_str(" | ");
                // 貼り付けた改行をそのまま書くと、続きが別の項目になり、
                // 下の `:confirm` や `:admin` がそちらに付いてしまう
                let lines: Vec<&str> = self.args.trim().lines().map(str::trim).collect();
                out.push_str(&lines.join(" "));
            }
        }
        out.push_str("\r\n");

        // --- 名前付きフィールド ---
        //
        // 行頭に置く決まりなので、1 行 1 つ。並びは仕様書の表に合わせてある
        for line in self.named_fields() {
            out.push_str(" :");
            out.push_str(&line);
            out.push_str("\r\n");
        }

        out
    }

    /// `[.png .jpg]` や `[+.svg]` の形（項目の行に書くとき）
    ///
    /// **符号は各要素に付ける。** 別名は展開されてから空白で区切られるので、
    /// `[+@画像]` は `[+.png .jpg]` になり符号ありと符号なしの混在エラーになる
    /// （仕様どおり）。ここでは各要素に付けるだけにして、別名を差分に使った
    /// ときはプレビューがそのエラーを見せる — 黙って通すより気づける。
    fn extension_suffix(&self) -> String {
        let extensions = self.extensions.trim();
        if extensions.is_empty() || self.ext_style == ExtStyle::Inherit {
            return String::new();
        }

        let sign = self.ext_style.sign();
        if sign.is_empty() {
            return format!(" [{}]", extensions);
        }

        let signed: Vec<String> = extensions
            .split_whitespace()
            .map(|token| format!("{}{}", sign, token))
            .collect();
        format!(" [{}]", signed.join(" "))
    }

    /// 書き出す名前付きフィールドを順に返す
    fn named_fields(&self) -> Vec<String> {
        let mut fields = Vec::new();

        if !self.dir.trim().is_empty() {
            fields.push(format!("dir {}", self.dir.trim()));
        }
        if self.confirm {
            let message = self.confirm_message.trim();
            if message.is_empty() {
                fields.push("confirm".to_string());
            } else {
                fields.push(format!("confirm {}", message));
            }
        }
        if !self.icon.trim().is_empty() {
            fields.push(format!("icon {}", self.icon.trim()));
        }
        if self.admin {
            fields.push("admin".to_string());
        }
        if self.delay {
            fields.push(format!("delay {}", self.delay_ms.trim()));
        }
        if self.wait {
            fields.push("wait".to_string());
        }
        if let Some(keyword) = self.when.keyword() {
            fields.push(format!("when {}", keyword));
        }

        fields
    }
}

/// ` (&X)` の形にする。空なら何も付けない
///
/// 日本語の名前には後ろに足す書き方が読みやすい、というのが仕様書の勧め。
/// 名前の中の文字に直接付ける書き方はツールでは扱わない（どの文字に付けるかを
/// 選ばせる UI が要るわりに、`(&O)` で困らない）。
fn accesskey(key: &str) -> String {
    let key = key.trim();
    match key.chars().next() {
        Some(ch) if ch.is_ascii_alphanumeric() => format!(" (&{})", ch),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// よくある形をひととおり埋めたフォーム
    fn 見本() -> Form {
        Form {
            name: "ZIP にまとめる".to_string(),
            key: "Z".to_string(),
            app: r"%SystemRoot%\System32\tar.exe".to_string(),
            args: r"-a -c -f $d\images.zip $p".to_string(),
            all_mode: true,
            extensions: ".png .jpg .jpeg".to_string(),
            ext_style: ExtStyle::PerItem,
            ..Form::default()
        }
    }

    /// 組み立てた文字列を実際のパーサに通す
    ///
    /// **エスケープが正しいかを字面で議論しない。** パーサを通して元に戻るか
    /// どうかだけを見る。ここが通っていれば、`text::escape_name` の対象を
    /// 増やしても減らしても事故は起きない
    fn 通す(form: &Form) -> config::Parsed {
        config::parse(&format!("[folder]\r\n{}", form.to_config()))
    }

    fn 診断(parsed: &config::Parsed) -> String {
        parsed
            .diags
            .iter()
            .map(|d| format!("{}行目 {}", d.line, d.message))
            .collect::<Vec<_>>()
            .join(" / ")
    }

    #[test]
    fn 見本はこの形になる() {
        assert_eq!(
            見本().to_config(),
            "+ ZIP にまとめる (&Z) [.png .jpg .jpeg] | %SystemRoot%\\System32\\tar.exe | -a -c -f $d\\images.zip $p\r\n"
        );
    }

    #[test]
    fn 見本はパーサを通る() {
        let parsed = 通す(&見本());
        assert!(!parsed.has_error(), "{}", 診断(&parsed));
        assert_eq!(parsed.config.apps.len(), 1);
        // 表示名にはキーの丸括弧が残る（消えるのは `&` だけ）
        assert_eq!(parsed.config.apps[0].name, "ZIP にまとめる (Z)");
        assert!(parsed.config.apps[0].all_mode);
    }

    #[test]
    fn アクセスキーは名前の後ろに足す() {
        let parsed = 通す(&見本());
        let item = &parsed.config.apps[0];
        // 表示名にはキーの `&` も丸括弧の中身も残る（`&` だけが消える）
        assert_eq!(item.name, "ZIP にまとめる (Z)");
        assert!(item.accesskey.is_some());
    }

    #[test]
    fn キーが空なら付けない() {
        let form = Form {
            key: String::new(),
            ..見本()
        };
        assert!(!form.to_config().contains('&'));
    }

    /// 記号を含む名前が、パーサを通して元に戻ること
    #[test]
    fn 記号を含む名前が元に戻る() {
        let 名前 = [
            "Q&A を開く",
            "C++ で開く",
            "PNG - JPEG",
            "注意: 上書きする",
            "> 開く",
            "--- 区切り",
            "# タグを付ける",
            "a|b を比べる",
            "^ を含む",
            "[1] 番目",
            "mail@例 に送る",
        ];

        for text in 名前 {
            let form = Form {
                name: text.to_string(),
                key: String::new(),
                ..見本()
            };
            let parsed = 通す(&form);
            assert!(!parsed.has_error(), "{}: {}", text, 診断(&parsed));
            assert_eq!(parsed.config.apps.len(), 1, "{}", text);
            assert_eq!(parsed.config.apps[0].name, text);
        }
    }

    /// パスの中の記号も同じように元に戻る
    #[test]
    fn 記号を含むパスが元に戻る() {
        let パス = [
            r"C:\Program Files (x86)\a&b\x.exe",
            r"C:\dir-1\+new\x.exe",
            r"C:\a^b\x.exe",
            r"C:\[1]\x.exe",
        ];

        for text in パス {
            let form = Form {
                app: text.to_string(),
                ..見本()
            };
            let parsed = 通す(&form);
            assert!(!parsed.has_error(), "{}: {}", text, 診断(&parsed));
            assert_eq!(parsed.config.apps[0].path, text);
        }
    }

    /// パス欄は別名を書く欄なので、`@` はそのまま設定へ流す
    #[test]
    fn パスに別名を書ける() {
        let form = Form {
            app: r"@sys\tar.exe".to_string(),
            ..見本()
        };
        let 設定 = format!(
            "@sys = C:\\Windows\\System32\r\n[file]\r\n{}",
            form.to_config()
        );
        let parsed = config::parse(&設定);
        assert!(!parsed.has_error(), "{}", 診断(&parsed));
        assert_eq!(parsed.config.apps[0].path, r"C:\Windows\System32\tar.exe");
    }

    /// 符号なしなので、入っている `[folder]` を無視して置き換わる
    #[test]
    fn 項目の行に書いた拡張子が効く() {
        let parsed = 通す(&見本());
        assert_eq!(parsed.config.apps[0].extensions, [".png", ".jpg", ".jpeg"]);
    }

    /// 符号は各要素に付ける（別名は展開後に空白で区切られるため）
    #[test]
    fn 書き方ごとの姿() {
        let 姿 = |style: ExtStyle| {
            Form {
                ext_style: style,
                extensions: ".svg .eps".to_string(),
                ..見本()
            }
            .to_config()
        };
        assert!(姿(ExtStyle::PerItem).contains(" [.svg .eps] |"));
        assert!(姿(ExtStyle::Add).contains(" [+.svg +.eps] |"));
        assert!(姿(ExtStyle::Remove).contains(" [-.svg -.eps] |"));
        assert!(!姿(ExtStyle::Inherit).contains('['));
    }

    #[test]
    fn 階層のぶんだけマーカーが付く() {
        let form = Form {
            depth: 2, ..見本()
        };
        assert!(form.to_config().starts_with(">> + ZIP"));
    }

    /// 開いて何も変えなければ、書いてある内容は変わらない
    #[test]
    fn 読み戻して同じ内容になる() {
        for 行 in [
            "既定のアプリで開く | @win\\explorer.exe | $p",
            "開く | @win\\notepad.exe",
            "コマンド | cmd.exe |\r\n :dir $p",
            ">> + &PNG に変換 [+.svg  +.eps] | a.exe | \"a b\" $p\r\n :delay off\r\n :wait",
            "開く (&O) [-.jpg] | C:\\a^^b.exe\r\n | $p\r\n # 途中\r\n :confirm",
            "Q^&A @名 | x^@y.exe\r\n :icon @a\\b.dll,3\r\n :admin\r\n :when multi",
            "圧縮 (&A)",
            "--- [folder @画像]",
        ] {
            let form = Form::from_item(行).unwrap_or_else(|| panic!("読めない: {}", 行));
            assert_eq!(
                config::read_item(&form.to_config()),
                config::read_item(行),
                "{}",
                行
            );
        }
    }

    #[test]
    fn 名前とアクセスキーを分けて読む() {
        let 後ろ = Form::from_item("開く (&O) | a.exe").unwrap();
        assert_eq!((後ろ.name.as_str(), 後ろ.key.as_str()), ("開く", "O"));
        let 中 = Form::from_item("&PNG に | a.exe").unwrap();
        assert_eq!((中.name.as_str(), 中.key.as_str()), ("PNG に", "P"));
    }

    /// 名前を変えたら、キーは後ろに付け直す
    #[test]
    fn 読み戻した名前を変えられる() {
        let mut form = Form::from_item("開く (&O) | @a\\b.exe").unwrap();
        form.name = "見る".to_string();
        assert_eq!(form.to_config(), "見る (&O) | @a\\b.exe\r\n");
    }

    /// 画面で表せない書き方は開かない（文字のまま直してもらう）
    #[test]
    fn 表せない書き方は読まない() {
        assert!(Form::from_item("X [+.a -.b] | a.exe").is_none());
        assert!(Form::from_item("X [] | a.exe").is_none());
        assert!(Form::from_item("X | | $p").is_none());
        assert!(Form::from_item("A | a.exe\r\nB | b.exe").is_none());
    }

    /// フィクスチャは書式をひととおり使っている。読めたものは必ず同じ内容に戻る
    #[test]
    fn フィクスチャの項目を読み戻せる() {
        let doc =
            crate::doc::Document::parse(include_str!("../../../tests/fixtures/full-config.txt"));
        let mut 読めない = Vec::new();
        for block in &doc.blocks {
            if block.item().is_some() && Form::from_item(&block.text()).is_none() {
                読めない.push(block.text());
            }
        }
        assert!(読めない.is_empty(), "{:#?}", 読めない);
    }

    #[test]
    fn 引数を省くと_p_が渡る() {
        let form = Form {
            args: String::new(),
            ..見本()
        };
        let parsed = 通す(&form);
        assert_eq!(parsed.config.apps[0].args, ["$p"]);
    }

    /// 続きが別の項目になると、確認や管理者権限がそちらへ移ってしまう
    #[test]
    fn 引数の改行は空白にする() {
        let form = Form {
            args: "-a\r\n-b $p\r\n".to_string(),
            confirm: true,
            admin: true,
            ..見本()
        };
        let parsed = 通す(&form);
        assert_eq!(parsed.config.apps.len(), 1);
        let item = &parsed.config.apps[0];
        assert_eq!(item.args, ["-a", "-b", "$p"]);
        assert!(item.confirm.is_some() && item.admin);
    }

    /// 欄を空にする（行末を `|` で終える）のは、欄ごと省くのとは別の意味
    #[test]
    fn 引数を渡さないと空になる() {
        let form = Form {
            no_args: true,
            ..見本()
        };
        assert!(
            form.to_config().contains("tar.exe |\r\n"),
            "{}",
            form.to_config()
        );
        let parsed = 通す(&form);
        assert!(parsed.config.apps[0].args.is_empty());
    }

    #[test]
    fn 名前付きフィールドを書き出す() {
        let form = Form {
            dir: "$d".to_string(),
            confirm: true,
            confirm_message: "$c 個をまとめます".to_string(),
            icon: r"%SystemRoot%\System32\imageres.dll,165".to_string(),
            admin: true,
            delay: true,
            delay_ms: "300".to_string(),
            wait: true,
            when: WhenKind::Multi,
            all_mode: false,
            ..見本()
        };
        let text = form.to_config().replace("\r\n", "\n");

        assert!(text.contains(" :dir $d\n"), "{}", text);
        assert!(text.contains(" :confirm $c 個をまとめます\n"), "{}", text);
        assert!(
            text.contains(r" :icon %SystemRoot%\System32\imageres.dll,165"),
            "{}",
            text
        );
        assert!(text.contains(" :admin\n"), "{}", text);
        assert!(text.contains(" :delay 300\n"), "{}", text);
        assert!(text.contains(" :wait\n"), "{}", text);
        assert!(text.contains(" :when multi\n"), "{}", text);

        let parsed = 通す(&form);
        assert!(!parsed.has_error(), "{}", 診断(&parsed));
        let item = &parsed.config.apps[0];
        assert!(item.admin);
        assert!(item.wait);
        assert_eq!(item.delay, Some(300));
        assert!(item.confirm.is_some());
        assert!(item.icon.is_some());
    }

    /// 値を書かない `:confirm` は仕様として認められている
    #[test]
    fn メッセージの無い確認も書ける() {
        let form = Form {
            confirm: true,
            confirm_message: String::new(),
            ..見本()
        };
        assert!(form.to_config().contains(" :confirm\r\n"));
        let parsed = 通す(&form);
        assert_eq!(parsed.config.apps[0].confirm.as_deref(), Some(""));
    }

    #[test]
    fn いつも表示するなら_when_を書かない() {
        assert!(!見本().to_config().contains(":when"));
    }
}

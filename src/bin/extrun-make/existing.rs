/*!
設定ファイルに書かれている別名

項目の編集画面で `@apps\7-Zip\7z.exe` のように挿し込んだり、「対象の種類」に
`@画像` を並べたりするために集める。
*/

use extrun::config;

/// 別名 1 つぶん
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alias {
    pub name: String,
    /// 書かれたままの値（他の別名を含むことがある）
    pub value: String,
}

/// 「対象の種類」に並べられる別名（値が拡張子の並びに見えるもの）
///
/// レシピ集を全部写した人で別名は 30 種類あまりあるが、拡張子の並びはそのうち
/// 5 種類（`@画像` `@音声` `@動画` `@書庫` `@テキスト`）。
/// パスの別名を混ぜると一覧が読めなくなる。
pub fn extension_aliases(aliases: &[Alias]) -> Vec<&Alias> {
    aliases
        .iter()
        .filter(|alias| looks_like_extensions(&alias.value))
        .collect()
}

/// `@名前 = 値` の行を書かれた順に集める
///
/// **見分け方は `config::as_alias_def` に任せる。** 自前で `=` を探すと、
/// `@a b = c` のような書き方を片方だけが通す事故になる。
pub fn collect_aliases(text: &str) -> Vec<Alias> {
    let mut aliases = Vec::new();

    for line in text.lines() {
        let trimmed = line.trim();
        // コメントは行ごと読み飛ばす
        if trimmed.starts_with('#') {
            continue;
        }
        if let Some((name, value)) = config::as_alias_def(trimmed) {
            aliases.push(Alias {
                name: name.to_string(),
                value: value.to_string(),
            });
        }
    }

    aliases
}

/// 値が拡張子の並びに見えるか
///
/// 空白で区切った要素がすべて `.` で始まるか、`file` / `folder` のとき。
/// **大文字小文字は区別しない**（設定ファイル側もそうなっている）。
fn looks_like_extensions(value: &str) -> bool {
    let mut any = false;
    for token in value.split_whitespace() {
        any = true;
        let lower = token.to_lowercase();
        if !lower.starts_with('.') && lower != "file" && lower != "folder" {
            return false;
        }
    }
    any
}

/// 長い値を後ろ側だけ残して詰める（パス向け）
///
/// パスは**末尾のファイル名が識別に効く**ので、前を削る。
pub fn tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let skip = count - max + 1;
    format!("…{}", text.chars().skip(skip).collect::<String>())
}

/// 長い値を前側だけ残して詰める（拡張子の並び向け）
///
/// 拡張子の並びは**先頭のいくつかで見当が付く**ので、後ろを削る。
pub fn head(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    format!("{}…", text.chars().take(max - 1).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 別名の定義を書かれた順に集める() {
        let 本文 =
            "@win = %SystemRoot%\r\n@sys = @win\\System32\r\n\r\n[.txt]\r\nX | @sys\\a.exe\r\n";
        let 別名 = collect_aliases(本文);
        assert_eq!(別名.len(), 2);
        assert_eq!(別名[0].name, "win");
        assert_eq!(別名[1].value, "@win\\System32");
    }

    #[test]
    fn コメントの中の別名は拾わない() {
        assert!(collect_aliases("# @win = C:\\\r\n").is_empty());
    }

    /// 見分け方はパーサと同じ（`@a b = c` は別名ではない）
    #[test]
    fn 名前に空白があれば別名ではない() {
        assert!(collect_aliases("@a b = c\r\n").is_empty());
    }

    #[test]
    fn 拡張子の並びだけを選び出す() {
        let aliases = vec![
            Alias {
                name: "画像".into(),
                value: ".png .jpg".into(),
            },
            Alias {
                name: "apps".into(),
                value: "C:\\Program Files".into(),
            },
            Alias {
                name: "全部".into(),
                value: "file folder".into(),
            },
            Alias {
                name: "大文字".into(),
                value: "FILE".into(),
            },
        ];
        let 拡張子 = extension_aliases(&aliases);
        assert_eq!(拡張子.len(), 3);
        assert_eq!(拡張子[0].name, "画像");
        assert_eq!(拡張子[1].name, "全部");
        assert_eq!(拡張子[2].name, "大文字");
    }

    #[test]
    fn 空の値は拡張子の並びではない() {
        assert!(!looks_like_extensions(""));
        assert!(!looks_like_extensions("   "));
    }

    /// パスは末尾のファイル名が識別に効く
    #[test]
    fn パスは前を削る() {
        let 詰めた = tail("C:\\Program Files\\Microsoft VS Code\\Code.exe", 20);
        assert_eq!(詰めた.chars().count(), 20);
        assert!(詰めた.starts_with('…'), "{}", 詰めた);
        assert!(詰めた.ends_with("\\Code.exe"), "{}", 詰めた);

        assert_eq!(tail("短い", 20), "短い");
    }

    /// 拡張子の並びは先頭で見当が付く
    #[test]
    fn 拡張子の並びは後ろを削る() {
        assert_eq!(head(".png .jpg .jpeg .gif .bmp", 12), ".png .jpg .…");
        assert_eq!(head(".png", 12), ".png");
    }
}

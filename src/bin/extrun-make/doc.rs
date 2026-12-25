/*!
設定ファイル全体を、**書かれた行のまま**持つ

一覧の画面（`manage.rs`）が並べ替え・移動・削除をするための入れ物。
読み取った結果（`config::Config`）から書き戻さないのは、別名も環境変数も
展開済みで `@win\notepad.exe` が `C:\Windows\notepad.exe` に化けるため。
**触っていない項目は 1 文字も変わらない**ので、コメントもほとんど残る。

ファイルを「項目 1 つぶんの行の束」（`Block`）の並びとして持つ。木にしないのは、
設定ファイル自身が「並び + 階層の数」で書かれていて、そのほうが往復で
ずれる余地が無いから。項目の上のコメントは、その項目に付いて動く。

**意味の解釈はしない。** 見出し・別名・行頭マーカーの見分けは `config` の関数に
任せ、名前や対象の拡張子は `render` した本文を `config::parse` に通して見る。
*/

use std::ops::Range;

use extrun::config;

/// 設定ファイルが無いときの改行
const DEFAULT_EOL: &str = "\r\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 拡張子の見出し（`[.png .jpg]`）
    Section,
    /// `[extrun]` の見出し
    Settings,
    /// 項目・サブメニューの親・区切り線。数は `>` の個数
    Item(usize),
    /// 別名の定義と `[extrun]` の中身（一覧には出さない）
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    /// 上に付いているコメントと空行
    lead: Vec<String>,
    /// 中身の行（続きの行と、そのあいだのコメントを含む）
    body: Vec<String>,
}

impl Block {
    pub fn new(kind: Kind, text: &str) -> Block {
        Block {
            kind,
            lead: Vec::new(),
            body: text.lines().map(str::to_string).collect(),
        }
    }

    /// 一覧での深さ（一覧に出さないものは `None`）
    pub fn level(&self) -> Option<usize> {
        match self.kind {
            Kind::Section | Kind::Settings => Some(0),
            Kind::Item(depth) => Some(depth + 1),
            Kind::Other => None,
        }
    }

    pub fn text(&self) -> String {
        self.body.join("\r\n")
    }

    /// 書かれたままの欄（項目でなければ `None`）
    pub fn item(&self) -> Option<config::RawItem> {
        matches!(self.kind, Kind::Item(_))
            .then(|| config::read_item(&self.text()))
            .flatten()
    }

    /// 見出しの中身（`.png .jpg`）
    pub fn section(&self) -> Option<&str> {
        config::as_section(self.body.first()?.trim())
    }

    /// 階層を変える。変わらないなら行に触らない
    fn set_depth(&mut self, depth: usize) {
        if self.kind == Kind::Item(depth) {
            return;
        }
        self.kind = Kind::Item(depth);
        if let Some(first) = self.body.first_mut() {
            let (_, all_mode, rest) = config::parse_markers(first.trim());
            let plus = if all_mode { "+ " } else { "" };
            *first = format!("{}{}{}", marker(depth), plus, rest);
        }
    }
}

/// 行頭の階層マーカー
pub fn marker(depth: usize) -> String {
    if depth == 0 {
        String::new()
    } else {
        format!("{} ", ">".repeat(depth))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// ファイルの冒頭の説明（どの項目を動かしても、ここは動かない）
    head: Vec<String>,
    pub blocks: Vec<Block>,
    /// 最後の項目より後ろのコメント
    tail: Vec<String>,
    eol: &'static str,
}

impl Document {
    pub fn parse(text: &str) -> Document {
        let mut head = Vec::new();
        let mut blocks: Vec<Block> = Vec::new();
        let mut pending: Vec<String> = Vec::new();
        let mut in_settings = false;

        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                // 冒頭のひとかたまりのコメントは、ファイル全体の説明とみなす。
                // 最初の項目に付けると、それを動かしたときに一緒に動いてしまう
                let ends_head = trimmed.is_empty()
                    && blocks.is_empty()
                    && head.is_empty()
                    && pending.iter().any(|line| !line.trim().is_empty());
                pending.push(line.to_string());
                if ends_head {
                    head = std::mem::take(&mut pending);
                }
                continue;
            }

            // 続きの行（`|` と `:`）は、あいだのコメントごと直前の項目のもの
            if trimmed.starts_with(['|', ':']) {
                if let Some(block) = blocks.last_mut() {
                    block.body.append(&mut pending);
                    block.body.push(line.to_string());
                    continue;
                }
            }

            let kind = if config::as_alias_def(trimmed).is_some() {
                Kind::Other
            } else if let Some(spec) = config::as_section(trimmed) {
                in_settings = spec.trim().eq_ignore_ascii_case(config::SETTINGS_SECTION);
                if in_settings {
                    Kind::Settings
                } else {
                    Kind::Section
                }
            } else if in_settings {
                Kind::Other
            } else {
                Kind::Item(config::parse_markers(trimmed).0)
            };
            blocks.push(Block {
                kind,
                lead: std::mem::take(&mut pending),
                body: vec![line.to_string()],
            });
        }

        Document {
            head,
            blocks,
            tail: pending,
            eol: if text.contains('\n') && !text.contains("\r\n") {
                "\n"
            } else {
                DEFAULT_EOL
            },
        }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        let lines = self
            .head
            .iter()
            .chain(
                self.blocks
                    .iter()
                    .flat_map(|block| block.lead.iter().chain(&block.body)),
            )
            .chain(&self.tail);
        for line in lines {
            out.push_str(line);
            out.push_str(self.eol);
        }
        out
    }

    /// `index` の中身が、`render` した本文の何行目にあるか（1 始まり）
    pub fn lines_of(&self, index: usize) -> Range<u32> {
        let before = self.head.len()
            + self.blocks[..index]
                .iter()
                .map(|block| block.lead.len() + block.body.len())
                .sum::<usize>()
            + self.blocks[index].lead.len();
        let start = before as u32 + 1;
        start..start + self.blocks[index].body.len() as u32
    }

    /// その行を持っている項目
    pub fn at_line(&self, line: u32) -> Option<usize> {
        (0..self.blocks.len()).find(|index| self.lines_of(*index).contains(&line))
    }

    /// `index` と、その中身すべて
    ///
    /// 後ろに続く別名の定義は含めない（次の見出しの前に書かれたものなので、
    /// 一緒に消したり動かしたりしない）。
    pub fn subtree(&self, index: usize) -> Range<usize> {
        let Some(level) = self.blocks[index].level() else {
            return index..index + 1;
        };
        let mut end = index + 1;
        for (offset, block) in self.blocks[index + 1..].iter().enumerate() {
            match block.level() {
                Some(other) if other <= level => break,
                Some(_) => end = index + 1 + offset + 1,
                None if self.blocks[index].kind == Kind::Settings => {
                    end = index + 1 + offset + 1;
                }
                None => {}
            }
        }
        index..end
    }

    pub fn parent(&self, index: usize) -> Option<usize> {
        let level = self.blocks[index].level()?;
        (0..index)
            .rev()
            .find(|i| self.blocks[*i].level().is_some_and(|other| other < level))
    }

    /// 同じ階層で、`step` の向きに隣り合うもの（`[extrun]` は飛ばす）
    fn neighbour(&self, index: usize, down: bool) -> Option<usize> {
        let level = self.blocks[index].level()?;
        let mut candidates: Box<dyn Iterator<Item = usize>> = if down {
            Box::new(self.subtree(index).end..self.blocks.len())
        } else {
            Box::new((0..index).rev())
        };
        candidates
            .find(|i| {
                self.blocks[*i].kind != Kind::Settings
                    && self.blocks[*i].level().is_some_and(|other| other <= level)
            })
            .filter(|i| self.blocks[*i].level() == Some(level))
    }

    pub fn can_move(&self, index: usize, down: bool) -> bool {
        self.neighbour(index, down).is_some()
    }

    /// 同じ階層の中で 1 つ動かす。戻り値は動いた先
    pub fn shift(&mut self, index: usize, down: bool) -> usize {
        let Some(other) = self.neighbour(index, down) else {
            return index;
        };
        let to = if down { self.subtree(other).end } else { other };
        self.relocate(index, to)
    }

    /// 中身ごと取り出して、`to`（取り出す前の位置）の前に入れる
    fn relocate(&mut self, index: usize, to: usize) -> usize {
        let range = self.subtree(index);
        let count = range.len();
        let moved: Vec<Block> = self.blocks.drain(range).collect();
        let to = if to > index { to - count } else { to };
        self.blocks.splice(to..to, moved);
        to
    }

    /// 別の見出しやサブメニューの最後へ、中身ごと移す
    pub fn move_into(&mut self, index: usize, parent: usize) -> usize {
        let Some(depth) = self.blocks[parent].level() else {
            return index;
        };
        // 自分の中へは移せない
        if self.subtree(index).contains(&parent) {
            return index;
        }
        let range = self.subtree(index);
        let to = self.subtree(parent).end;
        let Kind::Item(current) = self.blocks[index].kind else {
            return index;
        };

        // **抜き出してから階層を変える。** 置いたまま変えると、浅くしたときに
        // 後ろの兄弟が自分の中身に見えて、一緒に連れて行ってしまう
        let count = range.len();
        let mut moved: Vec<Block> = self.blocks.drain(range).collect();
        for block in &mut moved {
            if let Kind::Item(d) = block.kind {
                block.set_depth(d - current + depth);
            }
        }
        let to = if to > index { to - count } else { to };
        self.blocks.splice(to..to, moved);
        to
    }

    /// 中身ごと消す。あいだに書かれた別名は残す（ほかで使われていることがある）
    pub fn remove(&mut self, index: usize) {
        let range = self.subtree(index);
        let kept: Vec<Block> = self
            .blocks
            .drain(range)
            .skip(1)
            .filter(|block| block.kind == Kind::Other)
            .collect();
        self.blocks.splice(index..index, kept);
    }

    /// 中にある項目の数（別名は数えない）
    pub fn inside(&self, index: usize) -> usize {
        self.subtree(index)
            .skip(1)
            .filter(|i| self.blocks[*i].level().is_some())
            .count()
    }

    /// 見出しだけを消して、中身を別の見出しの最後へ移す。戻り値は移した先の見出し
    pub fn merge_into(&mut self, index: usize, target: usize) -> usize {
        let range = self.subtree(index);
        let count = range.len();
        let to = self.subtree(target).end;
        let moved: Vec<Block> = self.blocks.drain(range).skip(1).collect();
        let shifted = |at: usize| if at > index { at - count } else { at };
        let (to, target) = (shifted(to), shifted(target));
        self.blocks.splice(to..to, moved);
        target
    }

    /// サブメニューの親だけを消して、中身を 1 つ外側に出す
    pub fn unwrap_submenu(&mut self, index: usize) {
        for i in self.subtree(index).skip(1) {
            if let Kind::Item(depth) = self.blocks[i].kind {
                self.blocks[i].set_depth(depth - 1);
            }
        }
        self.blocks.remove(index);
    }

    /// 写しを作り、すぐ後ろに置く。戻り値は写しの位置
    pub fn duplicate(&mut self, index: usize, with_contents: bool) -> usize {
        let range = self.subtree(index);
        let end = range.end;
        // 別名まで写すと、重複した定義になる
        let mut copy: Vec<Block> = self.blocks[range]
            .iter()
            .filter(|block| block.kind != Kind::Other)
            .cloned()
            .collect();
        if !with_contents {
            copy.truncate(1);
        }
        // 上の説明まで 2 つ並べない
        copy[0].lead.retain(|line| line.trim().is_empty());
        self.blocks.splice(end..end, copy);
        end
    }

    /// 新しい項目を入れる場所と階層
    ///
    /// 見出しとサブメニューを選んでいれば**その中の最後**、項目を選んでいれば
    /// **そのすぐ下**。何も選んでいなければ最後の見出しの中。
    pub fn slot(&self, selected: Option<usize>) -> Option<(usize, usize)> {
        let selected = selected.or_else(|| {
            self.blocks
                .iter()
                .rposition(|block| block.kind == Kind::Section)
        })?;
        let end = self.subtree(selected).end;
        match self.blocks[selected].kind {
            Kind::Section => Some((end, 0)),
            Kind::Item(depth) if self.is_parent(selected) => Some((end, depth + 1)),
            Kind::Item(depth) => Some((end, depth)),
            Kind::Settings | Kind::Other => None,
        }
    }

    pub fn insert(&mut self, at: usize, block: Block) {
        self.blocks.insert(at, block);
    }

    /// 見出しを、選んでいる見出しのまとまりの後ろ（無ければ末尾）に足す
    pub fn add_section(&mut self, selected: Option<usize>, spec: &str) -> usize {
        let at = selected
            .and_then(|mut index| {
                while let Some(parent) = self.parent(index) {
                    index = parent;
                }
                (self.blocks[index].kind == Kind::Section).then(|| self.subtree(index).end)
            })
            .unwrap_or(self.blocks.len());
        let mut block = Block::new(Kind::Section, &format!("[{}]", spec.trim()));
        block.lead.push(String::new());
        self.blocks.insert(at, block);
        at
    }

    /// `index` の中身より前と後ろの本文（あいだに書き込む内容を挟んで使う）
    pub fn around(&self, index: usize) -> (String, String) {
        let range = self.lines_of(index);
        let text = self.render();
        let join = |lines: &mut dyn Iterator<Item = &str>| {
            lines.map(|line| format!("{line}\r\n")).collect::<String>()
        };
        (
            join(&mut text.lines().take(range.start as usize - 1)),
            join(&mut text.lines().skip(range.end as usize - 1)),
        )
    }

    /// `[extrun]` に書かれている値
    pub fn setting(&self, key: &str) -> Option<String> {
        self.setting_at(key).map(|(_, value)| value)
    }

    fn setting_at(&self, key: &str) -> Option<(usize, String)> {
        let header = self.settings_header()?;
        self.subtree(header).skip(1).find_map(|index| {
            let text = self.blocks[index].text();
            let (name, value) = text.split_once('=')?;
            (config::as_alias_def(text.trim()).is_none() && name.trim().eq_ignore_ascii_case(key))
                .then(|| (index, value.trim().to_string()))
        })
    }

    fn settings_header(&self) -> Option<usize> {
        self.blocks
            .iter()
            .position(|block| block.kind == Kind::Settings)
    }

    /// `[extrun]` の値を書く。空なら行ごと消す（既定に戻す）
    pub fn set_setting(&mut self, key: &str, value: &str) {
        let value = value.trim();
        let line = format!("{} = {}", key, value);
        match self.setting_at(key) {
            Some((index, _)) if value.is_empty() => {
                self.blocks.remove(index);
            }
            Some((index, _)) => self.replace(index, &line),
            None if value.is_empty() => {}
            None => {
                let header = self.settings_header().unwrap_or_else(|| {
                    let at = self
                        .blocks
                        .iter()
                        .position(|block| block.kind == Kind::Section)
                        .unwrap_or(self.blocks.len());
                    let mut block =
                        Block::new(Kind::Settings, &format!("[{}]", config::SETTINGS_SECTION));
                    block.lead.push(String::new());
                    self.blocks.insert(at, block);
                    at
                });
                self.blocks
                    .insert(header + 1, Block::new(Kind::Other, &line));
            }
        }
    }

    /// 別名の定義がある位置（書かれた順）
    pub fn alias_blocks(&self) -> Vec<usize> {
        (0..self.blocks.len())
            .filter(|index| {
                self.blocks[*index].kind == Kind::Other
                    && config::as_alias_def(self.blocks[*index].text().trim()).is_some()
            })
            .collect()
    }

    /// 別名を、今ある別名の後ろ（無ければ先頭）に足す
    pub fn add_alias(&mut self, text: &str) {
        let at = self.alias_blocks().last().map_or(0, |index| index + 1);
        self.blocks.insert(at, Block::new(Kind::Other, text));
    }

    /// 中身の行だけを差し替える（上のコメントと階層はそのまま）
    pub fn replace(&mut self, index: usize, text: &str) {
        self.blocks[index].body = text.lines().map(str::to_string).collect();
    }

    /// 項目を入れられるもの（子がいるか、起動するアプリを書いていない項目）
    pub fn is_parent(&self, index: usize) -> bool {
        match self.blocks[index].kind {
            Kind::Section => true,
            Kind::Item(_) => {
                self.subtree(index).len() > 1
                    || self.blocks[index].item().is_some_and(|item| {
                        item.name != "---" && item.path.is_none_or(|path| path.is_empty())
                    })
            }
            _ => false,
        }
    }

    pub fn is_separator(&self, index: usize) -> bool {
        self.blocks[index]
            .item()
            .is_some_and(|item| item.name == "---")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const 見本: &str = "# 全体の説明\r\n\r\n@a = C:\\x\r\n\r\n\
        # 画像\r\n[.png]\r\n\
        開く | @a\\1.exe\r\n\
        # 変換の説明\r\n\
        変換\r\n\
        > + JPEG に | @a\\2.exe | $p\r\n # 途中\r\n :confirm よい?\r\n\
        > ---\r\n\
        > 縮小\r\n\
        >> 半分 | @a\\3.exe\r\n\
        \r\n@b = C:\\y\r\n\
        [extrun]\r\nicons = auto\r\n\r\n\
        [folder]\r\n中を見る | @b\\4.exe\r\n# 終わり\r\n";

    fn 位置(doc: &Document, 名前: &str) -> usize {
        doc.blocks
            .iter()
            .position(|b| b.text().contains(名前))
            .unwrap_or_else(|| panic!("{} が無い", 名前))
    }

    fn 名前(doc: &Document) -> Vec<String> {
        fn 辿る(items: &[config::MenuItem], 深さ: usize, out: &mut Vec<String>) {
            for item in items {
                out.push(format!("{}{}", ">".repeat(深さ), item.name));
                辿る(&item.submenu, 深さ + 1, out);
            }
        }
        let parsed = config::parse(&doc.render());
        assert!(!parsed.has_error(), "{}", doc.render());
        let mut out = Vec::new();
        辿る(&parsed.config.apps, 0, &mut out);
        out
    }

    /// 触っていなければ 1 文字も変わらない
    #[test]
    fn そのまま書き戻すと元どおり() {
        for 本文 in [
            見本,
            &見本.replace("\r\n", "\n"),
            "",
            "# 説明だけ\r\n",
            include_str!("../../../extrun-config.txt"),
            include_str!("../../../tests/fixtures/full-config.txt"),
        ] {
            assert_eq!(Document::parse(本文).render(), 本文);
        }
    }

    /// 項目の行番号がパーサの言う行と一致する（一覧はこれで結び付ける）
    #[test]
    fn 項目の行がパーサと一致する() {
        fn 数える(items: &[config::MenuItem], doc: &Document) -> usize {
            items
                .iter()
                .map(|item| {
                    let index = doc.at_line(item.line).expect("行が見つかる");
                    assert_eq!(doc.lines_of(index).start, item.line);
                    1 + 数える(&item.submenu, doc)
                })
                .sum()
        }
        for 本文 in [
            見本,
            include_str!("../../../tests/fixtures/full-config.txt"),
        ] {
            let doc = Document::parse(本文);
            let 項目 = doc
                .blocks
                .iter()
                .filter(|b| matches!(b.kind, Kind::Item(_)))
                .count();
            assert_eq!(数える(&config::parse(本文).config.apps, &doc), 項目);
        }
    }

    #[test]
    fn 項目はコメントと続きの行ごと動く() {
        let mut doc = Document::parse(見本);
        let 変換 = 位置(&doc, "変換");
        assert_eq!(doc.shift(変換, false), 位置(&doc, "変換"));
        assert_eq!(
            名前(&doc),
            [
                "変換",
                ">JPEG に",
                ">---",
                ">縮小",
                ">>半分",
                "開く",
                "中を見る"
            ]
        );
        assert!(doc.render().contains("# 変換の説明\r\n変換\r\n"));
        // 端ではそれ以上動かない
        assert!(!doc.can_move(位置(&doc, "変換"), false));
        assert!(!doc.can_move(位置(&doc, "半分"), true));
        // 下へ動かすと元に戻る
        doc.shift(位置(&doc, "変換"), true);
        assert_eq!(doc.render(), 見本);
    }

    /// `[extrun]` と別名は、見出しを動かしても壊れない
    #[test]
    fn 見出しを入れ替えても全体設定は残る() {
        let mut doc = Document::parse(見本);
        doc.shift(位置(&doc, "[folder]"), false);
        assert_eq!(名前(&doc)[0], "中を見る");
        let parsed = config::parse(&doc.render());
        assert_eq!(parsed.config.settings.icons, config::IconMode::Auto);
        assert!(doc.render().starts_with("# 全体の説明"));

        doc.shift(位置(&doc, "[folder]"), true);
        assert_eq!(名前(&doc)[0], "開く");
        let parsed = config::parse(&doc.render());
        assert_eq!(parsed.config.settings.icons, config::IconMode::Auto);
    }

    #[test]
    fn 別の場所へ移すと階層が付け替わる() {
        let mut doc = Document::parse(見本);
        let 縮小 = 位置(&doc, "縮小");
        let 先 = 位置(&doc, "[folder]");
        doc.move_into(縮小, 先);
        assert_eq!(
            名前(&doc),
            [
                "開く",
                "変換",
                ">JPEG に",
                ">---",
                "中を見る",
                "縮小",
                ">半分"
            ]
        );

        // 前にある親へ。`+` も残る
        let jpeg = 位置(&doc, "JPEG");
        let 縮小 = 位置(&doc, "縮小");
        let 後 = doc.move_into(jpeg, 縮小);
        assert_eq!(
            doc.blocks[後].text().lines().next(),
            Some("> + JPEG に | @a\\2.exe | $p")
        );
        assert_eq!(
            名前(&doc),
            [
                "開く",
                "変換",
                ">---",
                "中を見る",
                "縮小",
                ">半分",
                ">JPEG に"
            ]
        );
    }

    /// 浅い階層へ移すとき、後ろの兄弟を連れて行かない
    #[test]
    fn 後ろの兄弟は残る() {
        let mut doc = Document::parse(見本);
        doc.move_into(位置(&doc, "JPEG"), 位置(&doc, "[folder]"));
        assert_eq!(
            名前(&doc),
            [
                "開く",
                "変換",
                ">---",
                ">縮小",
                ">>半分",
                "中を見る",
                "JPEG に"
            ]
        );
    }

    #[test]
    fn 自分の中へは移せない() {
        let mut doc = Document::parse(見本);
        doc.move_into(位置(&doc, "変換"), 位置(&doc, "縮小"));
        assert_eq!(doc.render(), 見本);
    }

    #[test]
    fn 削除しても後ろの別名は残る() {
        let mut doc = Document::parse(見本);
        doc.remove(位置(&doc, "[.png]"));
        assert_eq!(名前(&doc), ["中を見る"]);
        assert!(doc.render().contains("@b = "));
        assert!(!doc.render().contains("変換"));
    }

    #[test]
    fn 項目のあいだの別名は巻き添えにしない() {
        let 本文 = "[.png]\r\nA | a.exe\r\n@b = C:\\y\r\nB | b.exe\r\n\
            [.txt]\r\nC | @b\\c.exe\r\n";
        let mut doc = Document::parse(本文);
        doc.remove(0);
        assert_eq!(doc.render(), "@b = C:\\y\r\n[.txt]\r\nC | @b\\c.exe\r\n");
        // 別名そのものは消せる
        doc.remove(0);
        assert!(doc.alias_blocks().is_empty());

        let mut doc = Document::parse(本文);
        doc.duplicate(0, true);
        assert_eq!(名前(&doc), ["A", "B", "A", "B", "C"]);
    }

    #[test]
    fn 複製は中身ごとすぐ後ろに入る() {
        let mut doc = Document::parse(見本);
        doc.duplicate(位置(&doc, "縮小"), true);
        assert_eq!(
            名前(&doc)[3..],
            [">---", ">縮小", ">>半分", ">縮小", ">>半分", "中を見る"]
        );
    }

    /// 見出しだけの写しは、元の中身の後ろに空で入る
    #[test]
    fn 見出しだけを複製できる() {
        let mut doc = Document::parse("[.png]\r\nA | a.exe\r\n[.txt]\r\nB | b.exe\r\n");
        assert_eq!(doc.duplicate(0, false), 2);
        assert_eq!(
            doc.render(),
            "[.png]\r\nA | a.exe\r\n[.png]\r\n[.txt]\r\nB | b.exe\r\n"
        );
    }

    #[test]
    fn 見出しだけを消して中身を別の見出しへ移せる() {
        // 後ろへ。`[extrun]` を越えても、中身が設定として読まれない
        let mut doc = Document::parse(見本);
        let 先 = doc.merge_into(位置(&doc, "[.png]"), 位置(&doc, "[folder]"));
        assert_eq!(先, 位置(&doc, "[folder]"));
        let 後 = [
            "中を見る",
            "開く",
            "変換",
            ">JPEG に",
            ">---",
            ">縮小",
            ">>半分",
        ];
        assert_eq!(名前(&doc), 後);
        assert!(!doc.render().contains("[.png]"));

        // 前へ
        let mut doc = Document::parse(見本);
        let 先 = doc.merge_into(位置(&doc, "[folder]"), 位置(&doc, "[.png]"));
        assert_eq!(先, 位置(&doc, "[.png]"));
        assert_eq!(名前(&doc).last().unwrap(), "中を見る");
        assert!(!doc.render().contains("[folder]"));
    }

    #[test]
    fn サブメニューの親だけを消すと中身が外に出る() {
        let mut doc = Document::parse(見本);
        doc.unwrap_submenu(位置(&doc, "変換"));
        assert_eq!(
            名前(&doc),
            ["開く", "JPEG に", "---", "縮小", ">半分", "中を見る"]
        );
    }

    #[test]
    fn 新しい項目の入る場所() {
        let doc = Document::parse(見本);
        let 変換 = 位置(&doc, "変換");
        let 終わり = doc.subtree(変換).end;
        assert_eq!(doc.slot(Some(変換)), Some((終わり, 1)));
        assert_eq!(doc.slot(Some(位置(&doc, "[.png]"))), Some((終わり, 0)));
        let 開く = 位置(&doc, "開く");
        assert_eq!(doc.slot(Some(開く)), Some((開く + 1, 0)));
        assert_eq!(doc.slot(None), Some((doc.blocks.len(), 0)));
        assert_eq!(Document::parse("").slot(None), None);
    }

    #[test]
    fn 前後の本文に挟むと元どおり() {
        let doc = Document::parse(見本);
        for index in 0..doc.blocks.len() {
            let (前, 後) = doc.around(index);
            assert_eq!(
                format!("{}{}\r\n{}", 前, doc.blocks[index].text(), 後),
                見本
            );
        }
    }

    #[test]
    fn 全体設定を書き換える() {
        let mut doc = Document::parse(見本);
        assert_eq!(doc.setting("icons").as_deref(), Some("auto"));
        doc.set_setting("icons", "none");
        doc.set_setting("delay", "300");
        let 設定 = config::parse(&doc.render()).config.settings;
        assert_eq!((設定.icons, 設定.delay), (config::IconMode::None, 300));

        // 空にすると行ごと消えて既定に戻る
        doc.set_setting("icons", "");
        assert_eq!(doc.setting("icons"), None);

        // `[extrun]` がまだ無ければ作る。項目には影響しない
        let mut doc = Document::parse("@a = b\r\n\r\n[.png]\r\nX | a.exe\r\n");
        doc.set_setting("select-first", "yes");
        let parsed = config::parse(&doc.render());
        assert!(!parsed.has_error() && parsed.config.settings.select_first);
        assert_eq!(parsed.config.apps.len(), 1);
    }

    #[test]
    fn 別名を足せる() {
        let mut doc = Document::parse(見本);
        doc.add_alias("@c = C:\\z");
        assert_eq!(doc.alias_blocks().len(), 3);
        assert!(!config::parse(&doc.render()).has_error());
        let mut doc = Document::parse("# 説明\r\n\r\n[.png]\r\n");
        doc.add_alias("@c = C:\\z");
        assert_eq!(doc.render(), "# 説明\r\n\r\n@c = C:\\z\r\n[.png]\r\n");
    }

    #[test]
    fn 見出しを足せる() {
        let mut doc = Document::parse("");
        doc.add_section(None, ".txt");
        assert_eq!(doc.render(), "\r\n[.txt]\r\n");
        let mut doc = Document::parse(見本);
        let at = doc.add_section(Some(位置(&doc, "半分")), ".txt");
        doc.insert(at + 1, Block::new(Kind::Item(0), "X | a.exe"));
        assert_eq!(名前(&doc)[6..], ["X", "中を見る"]);
    }
}

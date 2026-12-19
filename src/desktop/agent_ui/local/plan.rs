//! Parse the whole request before dispatch. Quoted arguments are opaque.
use super::*;

fn clauses(input: &str) -> Result<Vec<&str>, &'static str> {
    let mut parts = Vec::new();
    let mut quote = None;
    let mut start = 0;
    let text = input.trim_end_matches(['。', '！', '!', '？', '?']);
    for (i, ch) in text.char_indices() {
        if i < start {
            continue;
        }
        if let Some(end) = quote {
            if ch == end {
                quote = None;
            }
            continue;
        }
        quote = match ch {
            '「' => Some('」'),
            '『' => Some('』'),
            '"' => Some('"'),
            '“' => Some('”'),
            _ => None,
        };
        let before = text[start..i].trim();
        let rest = &text[i..];
        let conjunctive = before.ends_with(['て', 'で']);
        let separator = [
            "。",
            "\n",
            "；",
            ";",
            "それから",
            "続いて",
            "そのあと",
            "その後",
            "そして",
        ]
        .into_iter()
        .find(|s| rest.starts_with(s))
        .or_else(|| (conjunctive && rest.starts_with("次に")).then_some("次に"))
        .or_else(|| {
            conjunctive
                .then(|| {
                    ["から", "、", ","]
                        .into_iter()
                        .find(|s| rest.starts_with(s))
                })
                .flatten()
        });
        if separator.is_none()
            && conjunctive
            && [
                "右から",
                "左から",
                "倍率を",
                "文字を",
                "ページの一番",
                "このタブを",
                "タブを",
                "設定を",
                "今のタブを",
                "次のタブ",
                "前のタブ",
            ]
            .iter()
            .any(|s| rest.starts_with(s))
            && language::exact(before, None).is_some_and(|c| c.text.is_empty())
        {
            parts.push(before);
            start = i;
        }
        if let Some(sep) = separator {
            if !before.is_empty() {
                parts.push(before);
            }
            start = i + sep.len();
            start = text.len() - text[start..].trim_start_matches(['、', ',', ' ']).len();
        }
    }
    if quote.is_some() {
        return Err("引用符の終わりを確認してください。");
    }
    if start < text.len() {
        parts.push(text[start..].trim())
    }
    if parts.len() > 6 {
        return Err("一度に指定できる操作は6件までです。");
    }
    Ok(parts)
}

pub(super) fn parse_all(text: &str, last: Option<Intent>) -> Result<Vec<Command>, String> {
    // Keeping one tab and closing the rest describe one reviewed operation.
    static EXCEPT_CURRENT: OnceLock<regex::Regex> = OnceLock::new();
    let except_current=EXCEPT_CURRENT.get_or_init(||regex::Regex::new(
        r"^(?:今の|この|今開いてる|今見ている|今見てる|表示中の)(?:タブ|やつ)(?:だけ)?(?:を)?残して(?:残り|ほか|他)(?:のタブ)?(?:を|は)?(?:全部|まとめて)?(?:閉じて|閉じちゃって|消して)$"
    ).unwrap());
    if except_current.is_match(&language::clean(text)) {
        return Ok(vec![Command {
            kind: Others,
            count: None,
            text: String::new(),
        }]);
    }
    // A leading verb followed by a comma may introduce its object.
    if [
        "見せて",
        "開いて",
        "出して",
        "表示して",
        "ひらいて",
        "作って",
        "拡大して",
        "縮小して",
        "固定して",
        "複製して",
        "更新して",
    ]
    .iter()
    .any(|verb| text.starts_with(verb))
        && text.contains(['、', ',', '，'])
        && let Some(c) = language::exact(text, last)
        && c.text.is_empty()
        && matches!(
            c.kind,
            Downloads
                | History
                | Bookmarks
                | Settings
                | Reload
                | In
                | Out
                | Open
                | Window
                | Duplicate
                | Pin
        )
    {
        return Ok(vec![c]);
    }
    let parts = clauses(text)?;
    if parts.len() < 2 {
        return Ok(language::understand(text, last).into_iter().collect());
    }
    let mut previous = last;
    let mut steps = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let Some(cmd) = language::exact(part, previous) else {
            return Err(format!(
                "{}件目の「{part}」を解釈できませんでした。まだ操作していません。",
                i + 1
            ));
        };
        // No implicit continuation after a confirmation, navigation or dialog.
        if i + 1 < parts.len()
            && !matches!(
                cmd.kind,
                Select
                    | Next
                    | Prev
                    | Named
                    | FromEnd
                    | List
                    | DuplicateList
                    | Inventory
                    | Pinned
                    | Groups
                    | SameSite
                    | FilterTabs
                    | Clock
                    | ZoomInfo
                    | Open
                    | In
                    | Out
                    | Reset
                    | Zoom
                    | Up
                    | Down
                    | Top
                    | Bottom
                    | Find
                    | FindNext
                    | FindPrev
                    | Bookmark
                    | Pin
                    | Unpin
                    | Group
            )
        {
            return Err(format!(
                "「{part}」は最後の操作にするか、単独で指定してください。まだ操作していません。"
            ));
        }
        previous = Some(cmd.kind);
        steps.push(cmd)
    }
    Ok(steps)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sequences() {
        assert_eq!(
            parse_all("タブを2つ開いて文字を大きくして", None)
                .unwrap()
                .len(),
            2
        );
        let plan = parse_all(
            "右から2番目のタブへ移動してから、倍率を125%にして、ページの一番下へ",
            None,
        )
        .unwrap();
        assert_eq!(
            plan.iter().map(|c| c.kind).collect::<Vec<_>>(),
            [FromEnd, Zoom, Bottom]
        );
        let plan = parse_all(
            "ページ内で「開いてから、閉じて」を検索。そして次の検索結果へ",
            None,
        )
        .unwrap();
        assert_eq!(plan[0].text, "開いてから、閉じて");
        assert_eq!(plan[1].kind, FindNext);
        for text in [
            "タブを開いてから閉じないで",
            "タブを閉じてから設定を開いて",
            "タブを開いてから意味不明",
            "「タブを開いて",
            "タブ一覧。タブ一覧。タブ一覧。タブ一覧。タブ一覧。タブ一覧。タブ一覧",
        ] {
            assert!(parse_all(text, None).is_err(), "{text}");
        }
    }
}

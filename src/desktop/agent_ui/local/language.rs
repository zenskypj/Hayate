//! Compose an action, direction and quantity. Never execute from a keyword alone.
use super::*;
use regex::Regex;
use std::sync::LazyLock;
macro_rules! captures {
    ($pattern:literal, $s:expr) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
        RE.captures($s)
    }};
}

fn command(kind: Intent, count: Option<usize>) -> Command {
    Command {
        kind,
        count,
        text: String::new(),
    }
}

fn clean(input: &str) -> String {
    let mut s =
        folded(input.trim_end_matches(['。', '？', '?', '！', '!', '〜', '～', 'ー', '…', '.']));
    for (from, to) in [
        ("たぶ", "タブ"),
        ("みぎ", "右"),
        ("ひだり", "左"),
        ("ぜんぶ", "全部"),
        ("すべて", "全部"),
        ("いちばん", "一番"),
        ("ウインドウ", "ウィンドウ"),
        ("うぃんどう", "ウィンドウ"),
        ("ぶらうざ", "ブラウザ"),
        ("ブラウザー", "ブラウザ"),
        ("ふぁぼ", "お気に入り"),
        ("おきにいり", "お気に入り"),
        ("お気にいり", "お気に入り"),
        ("ブクマ", "ブックマーク"),
        ("とじ", "閉じ"),
        ("ひらい", "開い"),
        ("あけて", "開けて"),
        ("けして", "消して"),
        ("ふやして", "増やして"),
        ("つくって", "作って"),
        ("こめ", "個目"),
    ] {
        s = s.replace(from, to)
    }
    let mut text = s.as_str();
    for _ in 0..5 {
        let old = text;
        for prefix in [
            "ねえ",
            "ねぇ",
            "ちょっと",
            "お願いなんだけど",
            "お願い",
            "悪いけど",
            "ごめん",
            "できれば",
            "できたら",
            "すみません",
            "じゃあ",
            "じゃ",
            "それじゃ",
            "次は",
            "今度は",
            "とりあえず",
            "hayateさん",
            "hayate",
            "はやて",
        ] {
            if let Some(rest) = text.strip_prefix(prefix) {
                text = rest;
                break;
            }
        }
        for suffix in [
            "いただけないでしょうか",
            "もらえないかな",
            "くれないかな",
            "くれませんか",
            "いただけますか",
            "もらえますか",
            "もらってもいい",
            "もらえるかな",
            "もらえる",
            "くださいませ",
            "ください",
            "下さい",
            "くれるかな",
            "くれる",
            "ほしいな",
            "ほしい",
            "欲しい",
            "ちょうだい",
            "くれ",
            "お願いできますか",
            "お願いします",
            "お願い",
            "頼む",
            "できる",
            "ね",
            "よ",
            "なぁ",
            "かな",
            "ってば",
        ] {
            if let Some(rest) = text.strip_suffix(suffix) {
                text = rest;
                break;
            }
        }
        if text == old {
            break;
        }
    }
    text.into()
}

fn quantity(s: &str) -> Option<usize> {
    number(s).or_else(|| match s {
        "ふたつ" => Some(2),
        "みっつ" => Some(3),
        "よっつ" => Some(4),
        "なな" => Some(7),
        "やっ" => Some(8),
        "ここの" => Some(9),
        "とお" => Some(10),
        _ => None,
    })
}

fn parse_tabs(s: &str) -> Option<Command> {
    if let Some(c) = captures!(
        r"^(?:タブの)?(一番左|一番右|左端|右端|先頭|最初|最後|末尾|いちばん右|いちばん左)(?:にある|の)?(?:タブ)?(?:を|へ|に)?(閉じて|消して|閉じる|移動して|移動|切り替えて|見せて|開いて|表示して|選んで|飛んで|行って)?$",
        s
    ) {
        let right = matches!(&c[1], "一番右" | "右端" | "最後" | "末尾" | "いちばん右");
        let close = matches!(
            c.get(2).map(|m| m.as_str()),
            Some("閉じて" | "消して" | "閉じる")
        );
        return Some(position(right, close, 1));
    }
    if let Some(c) = captures!(
        r"^(?:タブの?)?(?:(右|左|後ろ|前|最後|先頭)(?:端)?から(?:数えて)?)?(.{1,8}?)(?:番目|番め|番|つ目|個目|枚目)(?:にある|の)?(?:タブ)?(?:を|へ|に)?(閉じて|消して|閉じる|移動して|移動|切り替えて|切替|見せて|開いて|表示して|選んで|飛んで|行って)?$",
        s
    ) {
        let right = matches!(c.get(1).map(|m| m.as_str()), Some("右" | "後ろ" | "最後"));
        let close = matches!(
            c.get(3).map(|m| m.as_str()),
            Some("閉じて" | "消して" | "閉じる")
        );
        return Some(position(right, close, quantity(&c[2])?));
    }
    if let Some(c) = captures!(
        r"^(?:今のタブから|ここから)?(?:(.{1,7}?)(?:つ|個|枚|こ)(?:先の|分|だけ)?)?(右|左)(?:側|隣|となり)?(?:にある|の|へ|に)?(?:タブ)?(?:を|に|へ)?(?:(.{1,7}?)(?:つ|個|枚|こ)(?:分|だけ)?)?(?:のタブ)?(?:へ|に)?(?:移動して|移動|切り替えて|見せて|開いて|表示して|選んで|飛んで|行って|進んで|ずれて|戻って)?$",
        s
    ) {
        if c.get(1).is_some() && c.get(3).is_some() {
            return None;
        }
        let n = match c.get(1).or_else(|| c.get(3)) {
            Some(m) => quantity(m.as_str())?,
            None => 1,
        };
        return Some(command(if &c[2] == "右" { Next } else { Prev }, Some(n)));
    }
    let c = captures!(
        r"^(.+?)(開いて|開けて|開く|追加して|追加|作って|作成して|作成|増やして|出して|増やす|用意して|閉じて|閉じる|消して|閉めて|削除して|減らして|片付けて|終了して|閉じたい|開きたい)$",
        s
    )?;
    let closing = matches!(
        &c[2],
        "閉じて"
            | "閉じる"
            | "消して"
            | "閉めて"
            | "削除して"
            | "減らして"
            | "片付けて"
            | "終了して"
            | "閉じたい"
    );
    let mut body = c[1].to_string();
    let mut count = None;
    if let Some(m) = captures!(
        r"(?:あと|もう|合計で|さらに)?([0-9一二三四五六七八九十]+|ひと|ふた|みっ|よっ|いつ|むっ|なな|やっ|ここの|いち|に|さん|よん|ご|ろく|はち|きゅう)(?:つ|個|枚|こ|本|件)(?:分|だけ)?(?:の)?",
        &body
    ) {
        count = Some(quantity(&m[1])?);
        let range = m.get(0)?.range();
        body.replace_range(range, "");
    }
    let all = body.contains("全部") || body.contains("まとめて");
    if count.is_some() && all {
        return None;
    }
    body = body.replace("全部", "").replace("まとめて", "");
    let subject = body.trim_end_matches(['を', 'は', 'が']);
    let kind = match subject {
        "タブ" | "タブだけ" if !closing && !all => Open,
        "新しいタブ" | "新規タブ" | "タブを新しく" | "新しくタブ" if !closing && !all => {
            Open
        }
        "タブ" | "今のタブ" | "このタブ" | "現在のタブ" if closing && !all => Close,
        "右のタブ"
        | "右側のタブ"
        | "右にあるタブ"
        | "右隣のタブ"
        | "右"
        | "右側"
        | "右側にあるタブ"
            if closing =>
        {
            Right
        }
        "左のタブ"
        | "左側のタブ"
        | "左にあるタブ"
        | "左隣のタブ"
        | "左"
        | "左側"
        | "左側にあるタブ"
            if closing =>
        {
            Left
        }
        "他のタブ" | "ほかのタブ" | "これ以外のタブ" | "このタブ以外" | "今のタブ以外"
            if closing && count.is_none() =>
        {
            Others
        }
        _ => return None,
    };
    if !all && matches!(kind, Left | Right) {
        count.get_or_insert(1);
    }
    Some(command(kind, count))
}

fn position(right: bool, close: bool, n: usize) -> Command {
    command(
        match (right, close) {
            (true, true) => CloseFromEnd,
            (false, true) => CloseAt,
            (true, false) => FromEnd,
            _ => Select,
        },
        Some(n),
    )
}

pub(super) fn understand(input: &str, last: Option<Intent>) -> Option<Command> {
    let direct = parse(input);
    if direct.as_ref().is_some_and(|c| c.text.is_empty()) {
        return direct;
    }
    let s = clean(input);
    // Only reuse actions that don't delete, transmit or access saved data.
    if let Some(kind @ (Open | Next | Prev | In | Out)) = last {
        if matches!(
            s.as_str(),
            "もう一度" | "もう一回" | "もういっかい" | "もう少し" | "もっと" | "もうちょい"
        ) {
            return Some(command(kind, Some(1)));
        }
        if let Some(c) = captures!(
            r"^(?:あと|もう|さらに)(.{1,7}?)(?:つ|個|こ|枚|段階|回)(?:だけ|追加|追加して)?$",
            &s
        ) {
            return Some(command(kind, Some(quantity(&c[1])?)));
        }
    }
    if let Some(cmd) = parse_tabs(&s) {
        return Some(cmd);
    }
    let kind = match s.as_str() {
        "今何時" | "何時" | "今日の日付" | "今日は何日" => Clock,
        "今のタブは何番目"
        | "タブ何個"
        | "タブ何枚"
        | "タブ何個ある"
        | "タブいくつ"
        | "今タブ何個開いてる"
        | "タブはいくつ開いてる"
        | "今何個タブ開いてる"
        | "タブの数を教えて"
        | "タブ一覧"
        | "タブを一覧で見せて"
        | "開いてるタブを教えて"
        | "今開いてるタブを見せて" => List,
        "文字が小さい"
        | "文字が小さすぎる"
        | "もっと大きく"
        | "大きくして"
        | "文字を大きく"
        | "文字を大きくして"
        | "もう少し大きくして"
        | "画面を大きくして"
        | "ズームイン" => In,
        "文字が大きい"
        | "文字を小さく"
        | "小さくして"
        | "文字を小さくして"
        | "もう少し小さくして"
        | "画面を小さくして"
        | "ズームアウト" => Out,
        "元の大きさに戻して" | "倍率を戻して" | "ズームを元に戻して" => {
            Reset
        }
        "これを保存"
        | "ここをお気に入りに"
        | "これをお気に入りに入れて"
        | "このサイトを保存して"
        | "あとで読みたい"
        | "後で読みたい"
        | "ここをブックマーク"
        | "お気に入りにして"
        | "ブックマーク"
        | "ブックマークしといて" => Bookmark,
        "さっき閉じたやつを戻して"
        | "さっきのタブを戻して"
        | "閉じちゃったタブを戻して"
        | "間違えてタブ閉じた"
        | "タブを戻して"
        | "閉じたタブを開き直して" => Restore,
        "更新" | "更新して" | "読み込み直して" | "このページを更新して" | "リロード" => {
            Reload
        }
        "ひとつ戻って" | "一つ戻って" | "さっきのページに戻って" | "前のページ" | "戻る" => {
            Back
        }
        "進む" | "次のページ" => Forward,
        "履歴" | "履歴見せて" | "履歴を見たい" => History,
        "ダウンロード" | "ダウンロード見せて" => Downloads,
        "設定" | "設定見せて" | "設定を見たい" => Settings,
        "新規タブ" | "新しいタブ" | "新規タブで" => Open,
        "新しいウィンドウ" | "別窓を開いて" | "新しい窓を開いて" => Window,
        "シークレットモード" | "シークレットを開いて" | "プライベートモード" => {
            Private
        }
        "ブラウザ閉じて" | "ブラウザを落として" | "アプリ閉じて" => Quit,
        "ウィンドウ閉じて" | "この窓を閉じて" => CloseWindow,
        _ => return match_rules(&s).filter(|c| c.text.is_empty()).or(direct),
    };
    Some(command(kind, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conversational() {
        for (text, k, n) in [
            ("ねえ、たぶをあと３枚だけ開いてくれないかな", Open, 3),
            ("ふたつのタブを作ってほしい", Open, 2),
            ("右から数えて二番目のタブを見せて", FromEnd, 2),
            ("いちばん右のタブをとじて", CloseFromEnd, 1),
            ("左から3つ目を消して", CloseAt, 3),
            ("ここから右に２つ移動して", Next, 2),
            ("右のタブを二つ閉じて", Right, 2),
            ("みぎのタブをみっつだけとじて", Right, 3),
            ("今タブ何個開いてる？", List, 1),
            ("文字が小さい", In, 1),
            ("さっき閉じたやつを戻して", Restore, 1),
            ("ちょっと、ブクマしといて", Bookmark, 1),
        ] {
            assert_eq!(
                understand(text, None).map(|cmd| (cmd.kind, cmd.count.unwrap_or(1))),
                Some((k, n)),
                "{text}"
            );
        }
        assert_eq!(
            understand("あと二つ", Some(Open)),
            Some(command(Open, Some(2)))
        );
        for text in [
            "ブラウザ閉じないで",
            "ブラウザを閉じていいか教えて",
            "タブを2個開いてから閉じて",
            "あと二つ",
            "もう一度",
            "タブを0枚だけ閉じて",
            "タブを全部閉じないで",
        ] {
            assert!(understand(text, Some(Close)).is_none(), "{text}");
        }
    }
}

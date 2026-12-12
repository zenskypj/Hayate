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
    let mut s = folded(input.trim_end_matches(['。', '？', '?', '！', '!', '〜', '～', '…', '.']));
    for (from, to) in [
        ("たぶ", "タブ"),
        ("ぺーじ", "ページ"),
        ("すくろーる", "スクロール"),
        ("さいご", "最後"),
        ("いちばん下", "一番下"),
        ("いちばん上", "一番上"),
        ("ずーむ", "ズーム"),
        ("りれき", "履歴"),
        ("せってい", "設定"),
        ("しといて", "して"),
        ("しておいて", "して"),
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
            "あのさ",
            "あのね",
            "お手数ですが",
            "もしよければ",
            "申し訳ないけど",
            "ちょいと",
            "ちょい",
            "念のため",
            "できるなら",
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
            "もらってもいいですか",
            "もらえませんか",
            "いただけませんか",
            "もらえると助かる",
            "くれないか",
            "くれますか",
            "くんない",
            "くれへん",
            "もらえん",
            "ほしいんだけど",
            "もらいたい",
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
    if let Some(kind @ (Open | Next | Prev | In | Out | Up | Down)) = last {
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
    if let Some(c) = captures!(
        r"^(?:(?:この|今の)?(?:ページ|サイト|画面|表示)の?)?(?:ズーム倍率|ズーム|倍率|表示サイズ|拡大率)?(?:を|は)?([0-9]{1,3})(?:%|パーセント)(?:に|まで)?(?:変えて|変更して|設定して|拡大して|縮小して|して|戻して)?$",
        &s
    ) {
        return Some(command(Zoom, Some(number(&c[1])?)));
    }
    if let Some(c) = captures!(
        r"^(?:(?:この)?(?:ページ|画面)を?)?(上|下)(?:方向)?(?:に|へ)?(?:(.{1,5}?)(?:画面|ページ|回|つ)(?:分)?)?(?:だけ)?(?:スクロール(?:して)?|動かして|送って|ずらして|進んで|移動して)$",
        &s
    ) {
        let count = if let Some(m) = c.get(2) {
            Some(quantity(m.as_str())?)
        } else {
            None
        };
        return Some(command(if &c[1] == "上" { Up } else { Down }, count));
    }
    if let Some(c) = captures!(
        r"^(?:この|今の)?(?:ページ|画面|サイト|記事|本文)?(?:を|の)?(一番上|一番下|先頭|末尾|最上部|最下部|トップ|一番上の方|一番下の方|最後)(?:まで|に|へ)?(?:スクロールして|スクロール|飛んで|戻って|移動して|行って|見せて|表示して)?$",
        &s
    ) {
        return Some(command(
            if matches!(
                &c[1],
                "一番上" | "先頭" | "最上部" | "トップ" | "一番上の方"
            ) {
                Top
            } else {
                Bottom
            },
            None,
        ));
    }
    let kind = match s.as_str() {
        "今の倍率" | "今の倍率を教えて" | "今何%" | "今のズーム倍率" | "表示倍率は" | "倍率は" => {
            ZoomInfo
        }
        "このページのurlをコピー"
        | "このページのアドレスをコピーして"
        | "リンクをコピーして"
        | "urlをコピー"
        | "urlをコピーして"
        | "アドレスをコピー"
        | "このサイトのurlをコピーして" => CopyUrl,
        "サイト情報" | "サイト情報を見せて" | "このサイトの情報" | "サイトの権限を見せて" => {
            SiteInfo
        }
        "ページのソースを表示"
        | "ソースを見せて"
        | "ソースを表示して"
        | "ページのソースを見せて" => Source,
        "印刷" | "印刷して" | "ページを印刷" | "このページを印刷して" | "印刷画面を開いて" => {
            Print
        }
        "タブの重複を調べて"
        | "重複タブ"
        | "同じタブを探して"
        | "重複したタブを見せて"
        | "同じページを開いてるタブは"
        | "重複しているタブを教えて" => DuplicateList,
        "次の検索結果へ" | "次の一致" | "次の候補へ" => FindNext,
        "前の検索結果へ" | "前の一致" | "前の候補へ" => FindPrev,
        "開いてるタブっていくつ"
        | "今いくつタブ開いてる"
        | "タブを全部見せて"
        | "タブ一覧を出して"
        | "タブを確認したい" => List,
        "字がでかい" | "文字がでかすぎる" | "表示が大きすぎる" | "画面がでかい" | "少し縮めて" => {
            Out
        }
        "字が小さくて読めない" | "文字が小さくて読めない" | "もうちょっと大きくして" => {
            In
        }
        "ひとつ前に戻って" | "一個前に戻って" | "ひとつ前のページへ" => {
            Back
        }
        "うっかりタブを閉じた" | "閉じたのを元に戻して" | "さっき消したタブを復活させて" => {
            Restore
        }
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
        _ => {
            return match_rules(&s)
                .filter(|c| c.text.is_empty())
                .or(direct)
                .or_else(|| nearest(&s).map(|k| command(k, None)));
        }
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

// Nearest-neighbour classification is deliberately limited to viewing and
// scrolling. A close match cannot send data, change preferences or close tabs.
fn nearest(s: &str) -> Option<Intent> {
    static EXAMPLES: LazyLock<Vec<(Intent, Vec<char>)>> = LazyLock::new(|| {
        let mut samples: Vec<_> = rules()
            .iter()
            .filter(|r| {
                r.slot.is_none()
                    && matches!(r.kind, Settings | Tabs | Downloads | Bookmarks | History)
            })
            .map(|r| (r.kind, r.start.chars().collect()))
            .collect();
        for (k, example) in [
            (List, "今開いているタブを一覧で見せて"),
            (List, "開いてるタブを全部教えて"),
            (List, "今タブは何個開いてる"),
            (List, "タブの一覧を表示して"),
            (Settings, "ブラウザの設定画面を開いて"),
            (Settings, "設定画面を表示して"),
            (Tabs, "タブの検索画面を開いて"),
            (Downloads, "ダウンロード一覧を見せて"),
            (Bookmarks, "ブックマークの一覧を開いて"),
            (History, "閲覧履歴を見せて"),
            (Top, "ページの一番上に戻って"),
            (Bottom, "ページの一番下までスクロールして"),
            (ZoomInfo, "現在のズーム倍率を教えて"),
            (DuplicateList, "重複しているタブを探して"),
        ] {
            samples.push((k, example.chars().collect()));
        }
        samples
    });
    let input: Vec<_> = s.chars().collect();
    if !(6..=48).contains(&input.len())
        || input.iter().any(|c| c.is_numeric() && *c != '一')
        || [
            "ない",
            "なく",
            "禁止",
            "やめ",
            "だめ",
            "キャンセル",
            "閉じ",
            "消し",
            "するな",
            "教えず",
            "から次",
            "せず",
            "方法",
            "不要",
            "しな",
            "せない",
            "開か",
            "見せな",
            "以外",
            "ないで",
            "るな",
            "しちゃ",
            "ずに",
            "とじ",
        ]
        .iter()
        .any(|x| s.contains(x))
    {
        return None;
    }
    let limit = (input.len() / 6).min(2);
    let mut best = limit + 1;
    let mut label = None;
    for (k, example) in EXAMPLES.iter() {
        if example.len().abs_diff(input.len()) > limit
            || ['上', '下', '右', '左']
                .iter()
                .any(|c| example.contains(c) != input.contains(c))
        {
            continue;
        }
        let mut row: Vec<usize> = (0..=example.len()).collect();
        for (i, a) in input.iter().enumerate() {
            let mut diagonal = row[0];
            row[0] = i + 1;
            for (j, b) in example.iter().enumerate() {
                let next = (diagonal + usize::from(a != b)).min(1 + row[j].min(row[j + 1]));
                diagonal = row[j + 1];
                row[j + 1] = next;
            }
        }
        let d = row[example.len()];
        if d < best {
            best = d;
            label = Some(*k)
        } else if d == best && label != Some(*k) {
            label = None
        }
    }
    label
}

#[test]
fn flexible_commands_and_ambiguity() {
    for (input, kind, count) in [
        (
            "お手数ですが、ページの一番下までスクロールしてもらえませんか",
            Bottom,
            1,
        ),
        ("上に２画面分スクロールして", Up, 2),
        ("表示倍率を１２５％に変えて", Zoom, 125),
        ("今開いているタブを一覧で見して", List, 1),
        ("重複しているタブを教えて", DuplicateList, 1),
        ("設定画面を表時して", Settings, 1),
        ("あのね、文字がでかすぎる", Out, 1),
        ("このページのURLをコピー", CopyUrl, 1),
    ] {
        assert_eq!(
            understand(input, None).map(|c| (c.kind, c.count.unwrap_or(1))),
            Some((kind, count)),
            "{input}"
        );
    }
    for input in [
        "タブを閉じなぃで",
        "設定画面を開かないで",
        "タブを閉じてから設定を開いて",
        "上に0画面スクロールして",
        "印刷しないで",
    ] {
        assert!(understand(input, None).is_none(), "{input}");
    }
}

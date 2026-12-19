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

pub(super) fn clean(input: &str) -> String {
    let mut s = folded(input.trim_end_matches(['。', '？', '?', '！', '!', '〜', '～', '…', '.']));
    for (from, to) in [
        ("たぶ", "タブ"),
        ("ういんどう", "ウィンドウ"),
        ("うぃんどー", "ウィンドウ"),
        ("ウィンドー", "ウィンドウ"),
        ("ぶっくまーく", "ブックマーク"),
        ("ぴんどめ", "ピン留め"),
        ("ピン止め", "ピン留め"),
        ("こてい", "固定"),
        ("かいじょ", "解除"),
        ("こうしん", "更新"),
        ("りろーど", "リロード"),
        ("ふくせい", "複製"),
        ("もどって", "戻って"),
        ("すすんで", "進んで"),
        ("かくだい", "拡大"),
        ("しゅくしょう", "縮小"),
        ("ばいりつ", "倍率"),
        ("ぱーせんと", "パーセント"),
        ("いまの", "今の"),
        ("いま見ている", "今の"),
        ("今見ている", "今の"),
        ("今見てる", "今の"),
        ("いま見てる", "今の"),
        ("あたらしい", "新しい"),
        ("まえの", "前の"),
        ("つぎの", "次の"),
        ("ひとつめ", "一つ目"),
        ("ばんめ", "番目"),
        ("ふたつめ", "二つ目"),
        ("みっつめ", "三つ目"),
        ("もうちょいだけ", "もう少し"),
        ("もうちょっとだけ", "もう少し"),
        ("もうちょっと", "もう少し"),
        ("おっきく", "大きく"),
        ("おおきく", "大きく"),
        ("ちっちゃく", "小さく"),
        ("ちいさく", "小さく"),
        ("みせて", "見せて"),
        ("おしえて", "教えて"),
        ("ひょうじ", "表示"),
        ("きりかえて", "切り替えて"),
        ("切りかえて", "切り替えて"),
        ("切替えて", "切り替えて"),
        ("移動させて", "移動して"),
        ("ひらく", "開く"),
        ("ひらきたい", "開きたい"),
        ("開いといて", "開いて"),
        ("開いておいて", "開いて"),
        ("閉じといて", "閉じて"),
        ("閉じておいて", "閉じて"),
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
            "恐れ入りますが",
            "お忙しいところすみませんが",
            "すみませんが",
            "お願いがあるんだけど",
            "よかったら",
            "可能であれば",
            "もし可能なら",
            "できることなら",
            "悪いんだけど",
            "ごめんだけど",
            "よろしく",
            "えーっと",
            "えっと",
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
            "もらってもいいでしょうか",
            "もらえるとうれしいです",
            "もらえると嬉しいです",
            "いただけると助かります",
            "もらえると助かります",
            "もらえないでしょうか",
            "もらえたりする",
            "いただけるかな",
            "くれたら助かる",
            "くれたら嬉しい",
            "ほしいんですが",
            "欲しいんだけど",
            "ほしいです",
            "欲しいです",
            "くれないですか",
            "くれますでしょうか",
            "くださいませんか",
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
    interpret(input, last, true)
}

pub(super) fn exact(input: &str, last: Option<Intent>) -> Option<Command> {
    interpret(input, last, false)
}

// Remove conversational framing before extracting a named target. Only
// strip a salutation when delimited, so "Hayate Browser" remains searchable.
fn literal_request(input: &str) -> &str {
    let mut request = input
        .trim()
        .trim_end_matches(['。', '？', '?', '！', '!', '〜', '～', '…', '.']);
    if let Some((prefix, rest)) = request.split_once(['、', ',', '，'])
        && matches!(
            prefix.trim(),
            "ねえ"
                | "ねぇ"
                | "お願い"
                | "すみません"
                | "すみませんが"
                | "お手数ですが"
                | "悪いけど"
                | "ちょっと"
                | "あのさ"
                | "はやて"
                | "ハヤテ"
                | "Hayate"
        )
    {
        request = rest.trim_start();
    }
    for suffix in [
        "もらってもいいですか",
        "いただけないでしょうか",
        "もらえると助かります",
        "もらえると助かる",
        "くれないかな",
        "くれませんか",
        "いただけませんか",
        "もらえませんか",
        "もらえるかな",
        "もらえる",
        "くれるかな",
        "くれますか",
        "ほしいんだけど",
        "ほしいです",
        "欲しいです",
    ] {
        if let Some(stem) = request.strip_suffix(suffix)
            && stem.ends_with(['て', 'で'])
        {
            return stem;
        }
    }
    request
}

fn interpret(input: &str, last: Option<Intent>, fuzzy: bool) -> Option<Command> {
    if input.chars().count() > 512 || input.chars().any(char::is_control) {
        return None;
    }
    let direct = parse(literal_request(input));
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
    if let Some(c) = captures!(
        r"^(?:(?:この|今の)?(?:ページ|画面|表示倍率|文字サイズ|表示|文字|字|ズーム|倍率)を?)?(?:あと|もう|さらに)?(.{1,6}?)(?:段階|段|回|つ)(?:分|だけ)?(拡大|縮小|ズームイン|ズームアウト|大きく|小さく|上げて|下げて)(?:して|する)?$",
        &s
    ) {
        let kind = match &c[2] {
            "拡大" | "大きく" | "ズームイン" | "上げて" => In,
            _ => Out,
        };
        return Some(command(kind, Some(quantity(&c[1])?)));
    }
    if let Some(c) = captures!(
        r"^(?:(?:この|今の)?(?:ページ|画面)を?)?(.{1,6}?)(?:画面|ページ|回)(?:分|だけ)?(上|下)(?:に|へ)?(?:スクロールして|スクロール|進んで|移動して|動かして|ずらして)$",
        &s
    ) {
        return Some(command(
            if &c[2] == "上" { Up } else { Down },
            Some(quantity(&c[1])?),
        ));
    }
    if let Some(c) = captures!(
        r"^(?:今の|この|現在の)?タブ(?:の位置)?を(左|右)(?:側)?(?:に|へ)(?:(.{1,6}?)(?:つ|個|枚|枠)(?:分|だけ)?)?(?:移して|ずらして|動かして|移動して|寄せて)$",
        &s
    ) {
        let n = match c.get(2) {
            Some(m) => quantity(m.as_str())?,
            None => 1,
        };
        return Some(command(
            if &c[1] == "左" { MoveLeft } else { MoveRight },
            Some(n),
        ));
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
        "今何倍"
        | "表示倍率を教えて"
        | "どれくらい拡大してる"
        | "ズームは何%"
        | "今の倍率は"
        | "今の倍率"
        | "今の倍率を教えて"
        | "今何%"
        | "今のズーム倍率"
        | "表示倍率は"
        | "倍率は" => ZoomInfo,
        "このページのurlをコピーして"
        | "今のページのurlをコピーして"
        | "今のurlをコピーして"
        | "このページのリンクをコピーして"
        | "このページのアドレスをコピー"
        | "ここのリンクをコピーして"
        | "このページのurlをクリップボードに入れて"
        | "このページのurlをコピー"
        | "このページのアドレスをコピーして"
        | "リンクをコピーして"
        | "urlをコピー"
        | "urlをコピーして"
        | "アドレスをコピー"
        | "このサイトのurlをコピーして" => CopyUrl,
        "このサイトの権限を確認したい"
        | "サイトの情報を表示して"
        | "このページの権限を見せて"
        | "サイト情報"
        | "サイト情報を見せて"
        | "このサイトの情報"
        | "サイトの権限を見せて" => SiteInfo,
        "このページのhtmlを見せて"
        | "ソースコードを表示して"
        | "ページソースを開いて"
        | "ページのソースを表示"
        | "ソースを見せて"
        | "ソースを表示して"
        | "ページのソースを見せて" => Source,
        "印刷" | "印刷して" | "ページを印刷" | "このページを印刷して" | "印刷画面を開いて" => {
            Print
        }
        "同じページを二重に開いてる"
        | "重複してるタブはある"
        | "同じurlのタブを探して"
        | "ダブってるタブを教えて"
        | "タブの重複を調べて"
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
        "今日って何日"
        | "今の日時を教えて"
        | "今日の日付を教えて"
        | "時間を教えて"
        | "今何時ですか"
        | "今何時"
        | "何時"
        | "今日の日付"
        | "今日は何日" => Clock,
        "今どのタブにいる"
        | "タブをリストアップして"
        | "開いているタブを教えて"
        | "タブの一覧が見たい"
        | "タブは全部でいくつ"
        | "何枚タブを開いてる"
        | "今のタブは何番目"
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
                .or_else(|| framed(&s).map(|kind| command(kind, None)))
                .or_else(|| {
                    if fuzzy {
                        nearest(&s).map(|k| command(k, None))
                    } else {
                        None
                    }
                });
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
            "整理したい",
            "困って",
            "どうしたら",
            "コツ",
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

#[test]
fn exact_requests_preserve_targets_and_refuse_guesses() {
    for (request, kind, n) in [
        (
            "すみませんが、たぶをふたつひらいていただけると助かります",
            Open,
            2,
        ),
        ("表示倍率を二段階上げてほしいです", In, 2),
        ("今のタブを右に３枠ずらしてくれるかな", MoveRight, 3),
        ("二画面分下へすくろーるして", Down, 2),
        ("もうちょっとだけおっきくして", In, 1),
        ("さっき閉じたページをもう一度開いて", Restore, 1),
    ] {
        assert_eq!(
            exact(request, None).map(|cmd| (cmd.kind, cmd.count.unwrap_or(1))),
            Some((kind, n)),
            "{request}"
        );
    }
    for (request, kind, text) in [
        (
            "ねえ、このページの中で「Rust GTK」を探してもらえませんか？",
            Find,
            "Rust GTK",
        ),
        ("Hayate Browser をネットで調べて", Web, "Hayate Browser"),
        (
            "すみませんが、今のタブを「資料 ABC」というグループに入れてほしいです",
            Group,
            "資料 ABC",
        ),
    ] {
        let cmd = exact(request, None).unwrap();
        assert_eq!((cmd.kind, cmd.text.as_str()), (kind, text), "{request}");
    }
    for request in [
        "設定画面を表時して",
        "タブを閉じたくない",
        "拡大しないでください",
        "二段階下げないで",
        "タブを右に0枠ずらして",
    ] {
        assert!(exact(request, None).is_none(), "{request}");
    }
}

// A reason, a noun phrase and a request ending can vary independently.
// Only anchored, unambiguous forms qualify. Never infer a destructive request.
fn framed(s: &str) -> Option<Intent> {
    // These rewrites apply only to local, non-destructive frames. They never
    // feed the free-text, close/quit, web search or approval parsers.
    let s = s.trim_end_matches(['ー', 'ぁ', 'あ']);
    let s = [
        "もらえますでしょうか",
        "いただいてもよろしいでしょうか",
        "いただいてもいいですか",
        "もらっても構いませんか",
        "もらってもいいですか",
        "もらいたいんですけど",
        "くれたら助かります",
        "くれると助かります",
        "もらえると嬉しい",
        "ほしいんです",
        "ほしいんですけど",
        "ほしいのですが",
        "欲しいのですが",
        "いただきたいです",
        "頂けますか",
        "頂けませんか",
        "もらえない",
        "くれない",
        "いただけない",
        "くれたら助かる",
        "もらえるとうれしい",
    ]
    .into_iter()
    .find_map(|suffix| {
        s.strip_suffix(suffix)
            .filter(|body| body.ends_with(['て', 'で']))
    })
    .unwrap_or(s);
    if s.contains(['「', '」', '"', '『', '』'])
        || [
            "ない",
            "なく",
            "ません",
            "なぃ",
            "ダメ",
            "しなく",
            "しない",
            "取り消",
            "キャンセル",
            "不要",
            "見送",
            "べき",
            "しようか迷",
            "なかった",
            "はずが",
            "やり方",
            "どうすれば",
            "せず",
            "禁止",
            "だめ",
            "代わり",
            "しな",
            "方法",
            "閉じて",
            "せない",
            "いらな",
            "実行せず",
            "ずに",
            "するな",
            "るな",
            "したら",
            "なら",
            "ときは",
        ]
        .iter()
        .any(|v| s.contains(v))
    {
        return None;
    }
    if s.contains("やめ")
        && captures!(
            r"^(?:この|今の|現在の|表示中の)?タブ(?:の)?(?:固定|ピン留め|ピン)(?:を)?(?:やめて|やめたい|やめる)$",
            s
        ).is_none()
    {
        return None;
    }
    let mut body = s;
    for prefix in [
        "お忙しい中恐縮ですが",
        "恐れ入るけど",
        "お願いしたいんだけど",
        "ちょっとだけ",
        "あのー",
        "あの",
        "ねー",
        "ハヤテさん",
        "ハヤテ",
    ] {
        if let Some(stem) = body.strip_prefix(prefix) {
            body = stem;
            break;
        }
    }
    for end in [
        "もらっていいですか",
        "もらってもいいかな",
        "もらっていい",
        "もらっても良い",
        "もらっても",
        "もいい",
        "くれると助かる",
        "くれると嬉しい",
        "ほしいんだけど",
        "ほしいんだ",
        "ほしいな",
        "ほしい",
        "です",
        "んですけど",
        "んですが",
        "んだけど",
        "んだ",
        "かな",
        "な",
    ] {
        if let Some(stem) = body.strip_suffix(end) {
            body = stem;
            break;
        }
    }
    for marker in ["なので", "ので", "だから", "たいから", "たから", "用に"] {
        if let Some((reason, action)) = body.rsplit_once(marker)
            && !reason.is_empty()
            && reason.chars().count() <= 28
            && !reason.contains(['。', '！', '？'])
            && !action.is_empty()
        {
            body = action;
            break;
        }
    }
    // In casual Japanese the object can follow the imperative. Keep the
    // verb and the complete object, then require an anchored frame below.
    let mut body = if let Some(m) = captures!(
        r"^(見せて|開いて|出して|表示して|ひらいて|作って|拡大して|縮小して|固定して|複製して|更新して)(.{1,24}?)(?:を|のほうを|の方を)?$",
        body
    ) {
        format!("{}を{}", &m[2], &m[1])
    } else {
        body.to_owned()
    };
    for (from, to) in [
        ("いま", "今"),
        ("あたらしく", "新しく"),
        ("ういんどー", "ウィンドウ"),
        ("しんき", "新規"),
        ("まど", "窓"),
        ("がめん", "画面"),
        ("もじ", "文字"),
        ("いちらん", "一覧"),
        ("だうんろーど", "ダウンロード"),
        ("ぶくま", "ブックマーク"),
        ("ぴん留め", "ピン留め"),
        ("ぴんどめ", "ピン留め"),
        ("となり", "隣"),
        ("えらんで", "選んで"),
        ("うつって", "移って"),
        ("うごかして", "動かして"),
        ("もどして", "戻して"),
        ("ひらいて", "開いて"),
        ("だして", "出して"),
        ("さがして", "探して"),
        ("さいよみこみ", "再読み込み"),
        ("よみなおして", "読み直して"),
        ("いれといて", "入れて"),
        ("ついかして", "追加して"),
        ("開いといて", "開いて"),
        ("作っといて", "作って"),
        ("戻しといて", "戻して"),
        ("今表示している", "今の"),
        ("開いているこの", "この"),
        ("今開いてる", "今の"),
        ("今開いている", "今の"),
        ("今いる", "今の"),
        ("入れといて", "入れて"),
        ("追加しといて", "追加して"),
        ("登録しておいて", "登録して"),
        ("今読んでいる", "今の"),
        ("今のこの", "この"),
        ("今読んでる", "今の"),
        ("読んでいる", "今の"),
        ("今表示してる", "今の"),
        ("表示中の", "今の"),
        ("開いてるこの", "この"),
        ("タブ自体", "タブ"),
        ("タブの場所", "タブの位置"),
        ("タブの順番", "タブの位置"),
        ("タブの並び", "タブの位置"),
        ("今のすぐ", "今のタブの"),
        ("タブのコピーを作って", "タブを複製して"),
        ("タブをコピーしておいて", "タブを複製して"),
        ("隣のタブと", "隣と"),
        ("動かしたい", "移動して"),
        ("ずらしたい", "移動して"),
        ("立ち上げて", "開いて"),
        ("起動して", "開いて"),
        ("移って", "切り替えて"),
        ("閉じてしまった", "閉じた"),
        ("消してしまった", "消した"),
        ("たった今", "今"),
        ("開き直して", "復元して"),
        ("ブラウザの進むを押して", "次のページへ進んで"),
        ("ブラウザの戻るを押して", "前のページへ戻って"),
        ("進むボタンで先のページに行って", "次のページへ進んで"),
        ("どこまで進んだか", "の進捗を"),
        ("ダウンロードしたもの", "ダウンロード"),
        ("ダウンロードしたファイル", "ダウンロード"),
        ("タブを探すための", "タブ"),
        ("タブを探せる", "タブ"),
        ("タブを絞り込む", "タブ"),
        ("検索ボックス", "検索欄"),
        ("検索バー", "検索欄"),
        ("検索欄", "検索"),
        ("見たページの履歴", "閲覧履歴"),
        ("訪問したサイトの履歴", "閲覧履歴"),
        ("ブラウザ設定", "設定"),
        ("設定ページ", "設定画面"),
        ("に行きたい", "に移動して"),
        ("大きくできる", "大きくして"),
        ("小さくできる", "小さくして"),
        ("に加えて", "に追加して"),
        ("にピンを付けておいて", "を固定して"),
        ("にピンを付けて", "を固定して"),
        ("にピンをつけて", "を固定して"),
        ("一覧って", "一覧を"),
        ("まで案内して", "に移動して"),
        ("表示サイズ", "表示"),
        ("大きめに", "大きく"),
        ("小さめに", "小さく"),
        ("プライベートモードで", "プライベートの"),
        ("直前に開いてた", "前の"),
        ("閲覧したページの履歴", "閲覧履歴"),
        ("お気に入りに入れたページ", "お気に入り"),
        ("一覧で開いて", "一覧を開いて"),
        ("一覧で出して", "一覧を開いて"),
        ("履歴一覧", "履歴の一覧"),
        ("今使ってる", "今の"),
        ("今見てる", "今の"),
        ("別窓", "別のウィンドウ"),
        ("別の窓", "別のウィンドウ"),
        ("シークレット", "プライベート"),
        ("ピン留め", "固定"),
        ("すぐ右", "右"),
        ("すぐ左", "左"),
        ("一つ前の", "前の"),
        ("環境設定", "設定"),
        ("フルスクリーン", "全画面"),
        ("さっきまで見てた", "前の"),
        ("見せて", "表示して"),
        ("開きたい", "開いて"),
        ("開けて", "開いて"),
        ("出してみて", "出して"),
        ("連れてって", "移動して"),
        ("出して", "開いて"),
    ] {
        body = body.replace(from, to);
    }
    let body = body.as_str();
    let body = if body.starts_with("の設定") {
        &body["の".len()..]
    } else {
        body
    };
    if captures!(
        r"^(?:この|今の|現在の|表示中の)?タブ(?:を|は|の)?(?:固定|ピン)(?:で|にして|に変更して)$",
        body
    )
    .is_some()
    {
        return Some(Pin);
    }
    if captures!(r"^(?:この|今の|現在の|表示中の)?タブ(?:の)?(?:固定|ピン)(?:を)?(?:やめて|やめたい|やめる|外して)$",body).is_some(){return Some(Unpin)}
    if captures!(
        r"^(?:次の|先の)(?:ページ|画面)(?:に|へ)?(?:進んで|移動して|行って|進みたい)$",
        body
    )
    .is_some()
    {
        return Some(Forward);
    }
    if let Some(m) = captures!(
        r"^(次|前)の?タブ(?:へ|に|を)?(?:切り替えて|表示して|移動して|行きたい|選んで|行って)$",
        body
    ) {
        return Some(if &m[1] == "次" { Next } else { Prev });
    }
    if captures!(
        r"^(?:同じ|今の|この)ページを(?:別の?|新しい)タブ(?:に|で)も?(?:表示して|開いて)$",
        body
    )
    .is_some()
    {
        return Some(Duplicate);
    }
    if captures!(
        r"^(?:(?:この|今の)?(?:画面|ページ|表示|倍率|ズーム|ズームの設定|拡大したの|文字サイズ)(?:を|は)?(?:元の|最初の|通常の|標準の?|等倍)(?:倍率|サイズ|大きさ)?|(?:元の|最初の|通常の|標準の)(?:倍率|サイズ|大きさ)|等倍)に(?:戻して|戻したい|して|変更して|表示し直して)$",
        body
    ).is_some() {
        return Some(Reset);
    }
    if captures!(
        r"^(?:さっきの|ひとつ前の|直前の|前の)(?:ページ|画面)(?:へ|に)?(?:戻って|戻して|戻りたい)$",
        body
    )
    .is_some()
    {
        return Some(Back);
    }
    if let Some(m) = captures!(
        r"^(?:もう少し|もうちょい|少しだけ|少し|ちょっと)?(?:この|今の|現在の)?(?:画面の|ページの|表示の)?(文字サイズ|字の大きさ|文字|字|表示|画面|倍率|ページ|サイト|ズーム)?を?(?:もう少し|もうちょい|少しだけ|少し|ちょっと)?(大きく|拡大|上げて|小さく|縮小|縮めて|下げて)(?:して|したい|できる)?$",
        body
    ) {
        if m.get(1).is_none() && matches!(&m[2], "上げて" | "下げて") {
            return None;
        }
        return Some(match &m[2] {
            "大きく" | "拡大" | "上げて" => In,
            _ => Out,
        });
    }
    if let Some(m) = captures!(
        r"^(?:(?:今まで|現在|今|ブラウザ|前に登録した|これまでに|これまで|今までに)(?:の)?)?(閲覧履歴|履歴|お気に入り|ブックマーク|ダウンロード|落としたファイル|設定|タブ検索)(?:の)?(?:管理|一覧|リスト|進捗|状況|パネル|メニュー)?(?:画面)?(?:を|に|が|へ|って)?(?:開いて|使いたい|見たい|移動して|表示して|確認したい|確認して|見せてほしい)$",
        body
    ) {
        return Some(match &m[1] {
            "履歴" | "閲覧履歴" => History,
            "設定" => Settings,
            "ブックマーク" | "お気に入り" => Bookmarks,
            "タブ検索" => Tabs,
            _ => Downloads,
        });
    }
    if let Some(m) = captures!(
        r"^(?:(?:今の|この|現在の)(?:タブの?|位置から)?)?(右|左)(?:側|隣|となり)?(?:にある|の)?タブ(?:を|へ|に)?(?:切り替えて|表示して|移動して|行きたい|選んで|行って|進んで|戻って)$",
        body
    ) {
        return Some(if &m[1] == "右" { Next } else { Prev });
    }
    if captures!(r"^(?:新しい|新規|新しく|空っぽの|空の|まっさらな)(?:の)?タブ(?:を|が)?(?:開いて|作って|追加して|欲しい|ほしい)?$",body).is_some(){return Some(Open)}
    if captures!(r"^(?:新しく|新しい|別の)?プライベート(?:用|モード)?の?(?:窓|ウィンドウ)を?(?:開いて|作って|表示して)$",body).is_some(){return Some(Private)}
    if captures!(
        r"^(?:新規|別の|新しい)(?:ウィンドウ|窓)を?(?:開いて|作って|表示して)$",
        body
    )
    .is_some()
    {
        return Some(Window);
    }
    if captures!(r"^(?:今の|この|現在の)?(?:画面|表示|ブラウザ)?を?全画面(?:表示|モード)?に?(?:切り替えて|変更して|して|したい)$",body).is_some(){return Some(Full)}
    if captures!(r"^(?:この|今の|現在の)?(?:ページ|サイト|画面)を?(?:もう一度|もう一回|もういっぺん|再度)?(?:再読み込みして|再読込して|更新して|読み直して|リロードして|読み込んで(?:みて)?)$",body).is_some(){return Some(Reload)}
    if captures!(
        r"^(?:この|今の|現在の)?タブ(?:の|を)?(?:固定|ピン)を?(?:外して|はずして|解除して|解いて)$",
        body
    )
    .is_some()
    {
        return Some(Unpin);
    }
    if captures!(r"^(?:この|今の|現在の)?タブを?固定(?:して|したい)$", body).is_some()
    {
        return Some(Pin);
    }
    if captures!(
        r"^(?:今の|この|現在の)?(?:ページ|タブ)を?(?:複製して|コピーして|複製したい)$",
        body
    )
    .is_some()
    {
        return Some(Duplicate);
    }
    if captures!(r"^(?:あっ|しまった|うっかり|間違えて)?(?:さっき|今|直前に)?(?:閉じた|消した|閉じちゃった|消しちゃった)タブを?(?:もう一度|もう一回)?(?:復元したい|復活させて|復元して|開いて|表示して|元に戻して|戻して)$",body).is_some(){return Some(Restore)}
    if captures!(r"^(?:ここの|今の|この|現在の)?タブ(?:の位置)?を(右|左)(?:隣|となり)?(?:に|へ|と)(?:ずらして|移動して|動かして|入れ替えて)$",body).is_some(){return Some(if body.contains('右'){MoveRight}else{MoveLeft})}
    if captures!(r"^(?:この|今の)?(?:ページ|サイト|ここ)を?(?:お気に入り|ブックマーク)(?:に追加して|登録して|に登録して|して|に入れて)$",body).is_some(){return Some(Bookmark)}
    None
}

#[test]
fn informal_local_requests_keep_the_object_and_polarity() {
    for (text, expected) in [
        ("見せて、だうんろーどのいちらんを", Downloads),
        ("あのー、せってい画面を開いて頂けませんか", Settings),
        ("更新して、このぺーじを", Reload),
        ("あたらしくたぶを作っといて", Open),
        ("ひだりとなりのたぶをえらんでほしいのですが", Prev),
        ("このたぶの順番をみぎにうごかして", MoveRight),
        (
            "お忙しい中恐縮ですが、閲覧履歴を表示していただいてもよろしいでしょうか",
            History,
        ),
        ("もう少しもじをちっちゃくしてほしいんです", Out),
        ("ページの倍率をちょっと上げてくれたら助かります", In),
        ("ずーむを標準にもどして", Reset),
    ] {
        assert_eq!(
            exact(text, None).map(|cmd| cmd.kind),
            Some(expected),
            "{text}"
        );
    }
    for text in [
        "見せてって言ったけどやっぱり履歴は見せないで",
        "表示して、じゃなくて設定の開き方を教えて",
        "あのー、ページの更新はしなくていいです",
        "上げて",
        "元のに戻して",
        "履歴を表示するべきなのかな",
        "ハヤテ、ブラウザを終了して頂けますか",
        "今のタブを閉じていただいてもよろしいでしょうか",
        "検索して、最近の天気を",
    ] {
        assert!(exact(text, None).is_none(), "{text}");
    }
}

//! Offline commands are parsed exclusively from the user's composer, never from page text.
mod language;
use super::*;
use icu_normalizer::ComposingNormalizerBorrowed;
use std::sync::OnceLock;

macro_rules! intents {
    ($($intent:ident => $key:literal),+ $(,)?) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        enum Intent { $($intent,)+ List,Clock,FromEnd,CloseAt,CloseFromEnd,Top,Bottom,Up,Down,Zoom,ZoomInfo,CopyUrl,SiteInfo,Source,Print,DuplicateList,FindNext,FindPrev }
        fn intent(name:&str)->Option<Intent>{match name{$($key=>Some(Intent::$intent),)+ _=>None}}
    }
}
intents! {
    Open=>"open_tabs",Close=>"close_tabs",Left=>"close_left",Right=>"close_right",Others=>"close_others",
    Select=>"select_tab",Next=>"next_tab",Prev=>"prev_tab",MoveLeft=>"move_left",MoveRight=>"move_right",
    Duplicate=>"duplicate",Pin=>"pin",Unpin=>"unpin",Restore=>"restore",Window=>"new_window",
    Private=>"private_window",CloseWindow=>"close_window",Quit=>"quit",Bookmark=>"bookmark",
    Bookmarks=>"bookmarks",History=>"history",Downloads=>"downloads",Settings=>"settings",Reload=>"reload",
    Back=>"back",Forward=>"forward",In=>"zoom_in",Out=>"zoom_out",Reset=>"zoom_reset",Full=>"fullscreen",
    Tabs=>"search_tabs",Find=>"find",Web=>"search_web",Saved=>"open_bookmark",Named=>"select_named",
    CloseNamed=>"close_named",Group=>"group_named"
}
use Intent::*;
#[derive(Default)]
pub(super) struct Context {
    last: Option<Intent>,
    waiting: Option<Intent>,
}

#[derive(PartialEq, Eq, Debug)]
struct Command {
    kind: Intent,
    count: Option<usize>,
    text: String,
}

fn folded(input: &str) -> String {
    ComposingNormalizerBorrowed::new_nfkc()
        .normalize_iter(input.chars())
        .filter(|c| !c.is_whitespace() && !matches!(c, '、' | ','))
        .map(|c| c.to_ascii_lowercase())
        .collect()
}
fn number(n: &str) -> Option<usize> {
    let digit = |s: &str| match s {
        "一" | "いち" | "ひと" | "ひとつ" => Some(1),
        "二" | "に" | "ふた" | "ふたつ" => Some(2),
        "三" | "さん" | "みっ" | "みっつ" => Some(3),
        "四" | "よん" | "よっ" | "よっつ" => Some(4),
        "五" | "ご" | "いつ" | "いつつ" => Some(5),
        "六" | "ろく" | "むっ" | "むっつ" => Some(6),
        "七" | "なな" | "ななつ" => Some(7),
        "八" | "はち" | "やっ" | "やっつ" => Some(8),
        "九" | "きゅう" | "ここのつ" => Some(9),
        _ => None,
    };
    let value = if let Some((a, b)) = n.split_once('十') {
        (if a.is_empty() { 1 } else { digit(a)? }) * 10 + if b.is_empty() { 0 } else { digit(b)? }
    } else if n.bytes().all(|c| c.is_ascii_digit()) {
        n.parse().ok()?
    } else {
        digit(n)?
    };
    (value > 0).then_some(value)
}

struct Rule {
    kind: Intent,
    start: String,
    end: String,
    slot: Option<bool>,
}
fn rules() -> &'static [Rule] {
    static RULES: OnceLock<Vec<Rule>> = OnceLock::new();
    RULES.get_or_init(|| {
        let mut rules: Vec<_> = include_str!("local_phrases.tsv")
            .lines()
            .filter_map(|line| {
                let (id, pattern) = line.split_once('\t')?;
                let kind = intent(id)?;
                let pattern = folded(pattern.trim_end_matches(['。', '！', '!', '.', '？', '?']));
                let (a, b, slot) = if let Some((a, b)) = pattern.split_once("{n}") {
                    (a, b, Some(true))
                } else if let Some((a, b)) = pattern.split_once("{text}") {
                    (a, b, Some(false))
                } else {
                    (pattern.as_str(), "", None)
                };
                Some(Rule {
                    kind,
                    start: a.into(),
                    end: b.into(),
                    slot,
                })
            })
            .collect();
        // Combine common counters and omitted particles with the curated phrases.
        for (kind, verbs) in [
            (Open, ["開いて", "開く", "追加して", "作って"]),
            (Close, ["閉じて", "閉じる", "消して", "とじて"]),
            (Left, ["閉じて", "閉じる", "消して", "とじて"]),
            (Right, ["閉じて", "閉じる", "消して", "とじて"]),
        ] {
            let subjects: &[&str] = match kind {
                Left => &["左のタブ", "左側のタブ", "左隣のタブ"],
                Right => &["右のタブ", "右側のタブ", "右隣のタブ"],
                Open => &["タブ", "新規タブ", "新しいタブ"],
                _ => &["タブ", "このタブ", "今のタブ"],
            };
            for &subject in subjects {
                for particle in ["", "を"] {
                    for verb in verbs {
                        let start = format!("{subject}{particle}");
                        rules.push(Rule {
                            kind,
                            start: format!("{start}{verb}"),
                            end: String::new(),
                            slot: None,
                        });
                        for counter in ["個", "枚", "つ", "こ"] {
                            rules.push(Rule {
                                kind,
                                start: start.clone(),
                                end: format!("{counter}{verb}"),
                                slot: Some(true),
                            });
                            rules.push(Rule {
                                kind,
                                start: String::new(),
                                end: format!("{counter}の{start}{verb}"),
                                slot: Some(true),
                            });
                        }
                    }
                }
            }
        }
        // Exact commands precede counts, then the most specific named targets.
        rules.sort_by_key(|r| {
            (
                match r.slot {
                    None => 0,
                    Some(true) => 1,
                    Some(false) => 2,
                },
                std::cmp::Reverse(r.start.len() + r.end.len()),
            )
        });
        rules
    })
}

fn parse(input: &str) -> Option<Command> {
    let raw = input
        .trim()
        .trim_end_matches(['。', '！', '!', '.', '？', '?'])
        .trim_end();
    if raw.is_empty() || raw.chars().count() > 512 || raw.chars().any(char::is_control) {
        return None;
    }
    let mut request = raw;
    for prefix in ["ねえ、", "ねぇ、", "お願い、", "すみません、", "ちょっと"] {
        if let Some(rest) = request.strip_prefix(prefix) {
            request = rest.trim_start();
        }
    }
    let original = match_rules(request);
    if original.as_ref().is_some_and(|c| c.text.is_empty()) {
        return original;
    }
    let before = request;
    for suffix in [
        "いただけますか",
        "もらえますか",
        "くださいませ",
        "ください",
        "下さい",
        "くれるかな",
        "くれる",
        "ほしいな",
        "ほしい",
        "欲しい",
        "お願い",
        "ね",
    ] {
        if let Some(rest) = request.strip_suffix(suffix) {
            request = rest.trim_end();
        }
    }
    if request != before
        && let Some(simple) = match_rules(request)
        && simple.text.is_empty()
    {
        return Some(simple);
    }
    original.or_else(|| (request != before).then(|| match_rules(request)).flatten())
}
fn match_rules(request: &str) -> Option<Command> {
    let normalized = folded(request);
    if normalized != "このタブを固定しない状態に"
        && [
            "しない",
            "しなく",
            "ないで",
            "するな",
            "閉じない",
            "閉じるな",
            "don't",
            "donot",
            "キャンセル",
        ]
        .iter()
        .any(|x| normalized.contains(x))
    {
        return None;
    }
    for rule in rules() {
        let Some(mid) = normalized
            .strip_prefix(&rule.start)
            .and_then(|s| s.strip_suffix(&rule.end))
        else {
            continue;
        };
        let mut cmd = Command {
            kind: rule.kind,
            count: None,
            text: String::new(),
        };
        match rule.slot {
            None if !mid.is_empty() => continue,
            None => {}
            Some(true) => {
                let Some(n) = number(mid) else { continue };
                cmd.count = Some(n);
            }
            Some(false) => {
                if mid.is_empty() {
                    continue;
                }
                // Preserve the original spelling, spaces and case in names and search terms.
                let mut boundaries = request
                    .char_indices()
                    .map(|(i, _)| i)
                    .chain([request.len()]);
                let Some(start) = boundaries.find(|&i| folded(&request[..i]) == rule.start) else {
                    continue;
                };
                let Some(end) = boundaries.find(|&i| folded(&request[i..]) == rule.end) else {
                    continue;
                };
                let text = request[start..end]
                    .trim()
                    .trim_start_matches(['、', ','])
                    .trim()
                    .trim_matches(['「', '」', '『', '』', '"'])
                    .trim();
                if text.is_empty() || text.chars().count() > 160 {
                    continue;
                }
                cmd.text = text.to_owned();
            }
        }
        if matches!(cmd.kind, Left | Right)
            && (normalized.starts_with("左のタブ")
                && !normalized.contains("全部")
                && !normalized.contains("まとめて")
                || normalized.starts_with("右のタブ")
                    && !normalized.contains("全部")
                    && !normalized.contains("まとめて")
                || normalized.contains("隣のタブ"))
        {
            cmd.count.get_or_insert(1);
        }
        return Some(cmd);
    }
    None
}

pub(super) enum Pending {
    Tabs(Vec<(u64, u64)>),
    Exit(bool),
    Search(String),
    Visit(String),
}

fn confirm(state: &mut State, plan: Pending, message: String) {
    state.agent.pending_local = Some(plan);
    state.agent.show_review(&message, false, None);
    unsafe { gtk_button_set_label(state.agent.approve, c"実行".as_ptr()) };
}

fn run(state: &mut State, cmd: Command) -> Result<(), String> {
    use super::super::{library::Page, restore::Organization};
    let index = state.current().ok_or("タブがありません。")?;
    let len = state.tabs.len();
    let n = cmd.count.unwrap_or(1);
    let range_error = "指定した位置にタブがありません。";
    let named = || {
        let term = folded(&cmd.text);
        let mut matches = state.tabs.iter().enumerate().filter(|(_, tab)| {
            folded(&tab.title).contains(&term) || folded(&tab.committed).contains(&term)
        });
        let first = matches.next().ok_or("該当するタブがありません。")?.0;
        if matches.next().is_some() {
            return Err("候補が複数あります。タブ名をもう少し詳しく。");
        }
        Ok(first)
    };
    match cmd.kind {
        Top | Bottom | Up | Down => {
            let tab = &state.tabs[index];
            if n > 50 {
                return Err("一度に50画面まで指定できます。".into());
            }
            let height = unsafe { gtk_adjustment_get_page_size(tab.adjustment) };
            let offset = match cmd.kind {
                Top => 0.,
                Bottom => unsafe { gtk_adjustment_get_upper(tab.adjustment) },
                Up => tab.scroll_pixels() - height * 0.9 * n as f64,
                _ => tab.scroll_pixels() + height * 0.9 * n as f64,
            };
            tab.scroll_to(offset.max(0.));
        }
        Zoom => {
            let zoom=u16::try_from(n).ok().filter(|z|super::super::ZOOM_LEVELS.contains(z))
                .ok_or("指定できる倍率は 50、67、80、90、100、110、125、150、175、200、250、300% です。")?;
            state.set_zoom(index, zoom, false);
        }
        ZoomInfo => state.agent.append(
            "Hayate",
            &format!("このページの倍率は {}% です。", state.tabs[index].zoom),
        ),
        CopyUrl => state.copy_page_address(),
        SiteInfo => state.show_site_panel(),
        Source => state.page_source(false),
        Print => state.print_page(),
        FindNext | FindPrev => state.step_find(if cmd.kind == FindNext {
            super::super::find::Direction::Next
        } else {
            super::super::find::Direction::Previous
        }),
        DuplicateList => {
            let mut groups = std::collections::BTreeMap::<&str, Vec<String>>::new();
            for (i, tab) in state.tabs.iter().enumerate() {
                if tab.committed.starts_with("http://") || tab.committed.starts_with("https://") {
                    groups
                        .entry(&tab.committed)
                        .or_default()
                        .push((i + 1).to_string());
                }
            }
            let matches = groups
                .values()
                .filter(|ids| ids.len() > 1)
                .map(|ids| format!("{} 番目", ids.join("、")))
                .collect::<Vec<_>>();
            let answer = if matches.is_empty() {
                "同じ URL のタブはありません。".into()
            } else {
                format!("同じ URL のタブ\n{}", matches.join("\n"))
            };
            state.agent.append("Hayate", &answer);
        }
        Clock => state.agent.append(
            "Hayate",
            &jiff::Zoned::now()
                .strftime("%Y年%m月%d日 %H時%M分")
                .to_string(),
        ),
        List => {
            let mut answer = format!("今は {len} 個。左から {} 番目を表示中です。", index + 1);
            for (i, tab) in state.tabs.iter().enumerate().take(30) {
                answer.push_str(&format!("\n{}　{}", i + 1, short_title(tab)));
            }
            if len > 30 {
                answer.push_str("\n先頭30件を表示中");
            }
            state.agent.append("Hayate", &answer);
        }
        Open => {
            if n > state.tab_limit.saturating_sub(len) {
                return Err("タブの上限を超えます。".into());
            }
            for _ in 0..n {
                state.create(String::new());
            }
        }
        Close | Left | Right | Others | CloseNamed | CloseAt | CloseFromEnd => {
            let targets: Vec<usize> = match cmd.kind {
                Left => {
                    let n = cmd.count.unwrap_or(index);
                    (index.checked_sub(n).ok_or(range_error)?..index).collect()
                }
                Right => {
                    let available = len - index - 1;
                    let n = cmd.count.unwrap_or(available);
                    if n > available {
                        return Err(range_error.into());
                    }
                    (index + 1..index + 1 + n).collect()
                }
                Others => (0..len).filter(|i| *i != index).collect(),
                CloseNamed => vec![named()?],
                CloseAt if n <= len => vec![n - 1],
                CloseFromEnd if n <= len => vec![len - n],
                CloseAt | CloseFromEnd => return Err(range_error.into()),
                _ => {
                    if n > len {
                        return Err(range_error.into());
                    }
                    (index..len).chain((0..index).rev()).take(n).collect()
                }
            };
            if targets.is_empty() {
                return Err(range_error.into());
            }
            let tabs: Vec<_> = targets
                .iter()
                .map(|&i| (state.tabs[i].id, state.tabs[i].version))
                .collect();
            if targets.len() == 1 && cmd.kind == Close && !state.tabs[index].organization.pinned {
                state.close_at(index);
            } else {
                let numbers = targets
                    .iter()
                    .take(8)
                    .map(|i| (i + 1).to_string())
                    .collect::<Vec<_>>()
                    .join("、");
                confirm(
                    state,
                    Pending::Tabs(tabs),
                    format!(
                        "タブを{}個閉じる？\n左から {numbers}{} 番目",
                        targets.len(),
                        if targets.len() > 8 { " …" } else { "" }
                    ),
                );
            }
        }
        Select | Next | Prev | Named | FromEnd => {
            let target = match cmd.kind {
                Select => n - 1,
                FromEnd => len.checked_sub(n).ok_or(range_error)?,
                Next => index.checked_add(n).ok_or(range_error)?,
                Prev => index.checked_sub(n).ok_or(range_error)?,
                _ => named()?,
            };
            if target >= len {
                return Err(range_error.into());
            }
            state.select_tab(target);
        }
        MoveLeft | MoveRight => {
            let right = cmd.kind == MoveRight;
            if n > if right { len - index - 1 } else { index } {
                return Err(range_error.into());
            }
            for _ in 0..n {
                let old = state.current();
                state.move_tab(right);
                if old == state.current() {
                    return Err("グループや固定タブの境界です。".into());
                }
            }
        }
        Group => {
            if cmd.text.chars().count() > 40 || state.tabs[index].organization.pinned {
                return Err("固定を解除し、40文字以内のグループ名を指定してください。".into());
            }
            state.organize_tab(index, Organization::new(false, &cmd.text));
        }
        Pin | Unpin => state.organize_tab(index, Organization::new(cmd.kind == Pin, "")),
        Duplicate => state.duplicate_tab(index),
        Restore => state.reopen_tab(),
        Window | Private => State::spawn_window(cmd.kind == Private).map_err(|e| e.to_string())?,
        CloseWindow | Quit => confirm(
            state,
            Pending::Exit(cmd.kind == Quit),
            if cmd.kind == Quit {
                "このプロセスの全ウィンドウを閉じて終了する？"
            } else {
                "このウィンドウを閉じる？"
            }
            .into(),
        ),
        Bookmark => {
            let tab = &state.tabs[index];
            let page = Page::new(&tab.committed, &tab.title).ok_or("Web ページを開いてね。")?;
            state
                .library
                .bookmark_pages(&[page])
                .map_err(|_| "保存できませんでした。")?;
            state.library_refresh();
            state.agent.set_status("ブックマークに追加しました。");
        }
        Saved => {
            let pages = state
                .library
                .search_agent_entries(true, &cmd.text)
                .map_err(|_| "検索できませんでした。")?;
            let [(page, _)] = pages.as_slice() else {
                return Err(if pages.is_empty() {
                    "該当するブックマークがありません。"
                } else {
                    "候補が複数あります。名前をもう少し詳しく。"
                }
                .into());
            };
            confirm(
                state,
                Pending::Visit(page.url.clone()),
                format!("ブックマークを開く？\n{}", page.url),
            );
        }
        Bookmarks | History => state.open_library(cmd.kind == History),
        Downloads => state.downloads.show(),
        Settings => state.open_settings(),
        Reload => state.navigate(BrowserAction::Reload),
        Back => state.navigate(BrowserAction::Back),
        Forward => state.navigate(BrowserAction::Forward),
        In | Out | Reset => {
            if n > 10 {
                return Err("一度に10段階まで指定できます。".into());
            }
            for _ in 0..n {
                state.change_zoom(match cmd.kind {
                    In => 1,
                    Out => -1,
                    _ => 0,
                })
            }
        }
        Full => state.toggle_fullscreen(),
        Tabs => state.open_tab_search(),
        Find => {
            unsafe { gtk_entry_set_text(state.find_widgets.entry, ctext(&cmd.text).as_ptr()) };
            state.find_changed();
            state.open_find();
        }
        Web => confirm(
            state,
            Pending::Search(cmd.text.clone()),
            format!("検索エンジンに送信する？\n{}", cmd.text),
        ),
    }
    Ok(())
}

pub(super) const HELP: &str = "ページの一番下へ\n上に2画面スクロール\n倍率を125%にして\n同じタブを探して\nURLをコピー\nサイト情報を見せて\n次の検索結果へ\nページを印刷\nタブを3つ開いて\n右から2番目のタブへ\nタブ一覧\n右のタブを2つ閉じて\n3番目のタブへ\nこのページをお気に入りに追加\n設定を開いて\nウィンドウを閉じて";
pub(super) fn submit(state: &mut State) {
    let sidebar = &mut state.agent;
    if !sidebar.enabled || sidebar.pending_local.is_some() {
        return;
    }
    let input = text_buffer_text(unsafe { gtk_text_view_get_buffer(sidebar.prompt) });
    let text = input.trim();
    if text.is_empty() {
        return;
    }
    if text.chars().count() > 512 {
        sidebar.set_status("指示は512文字まで。");
        return;
    }
    sidebar.set_prompt("");
    sidebar.set_status("");
    sidebar.append("あなた", text);
    if let Some(reply) = local_reply(text) {
        sidebar.append("Hayate", &reply);
        return;
    }
    if matches!(text, "ヘルプ" | "使い方" | "help" | "？" | "?") {
        sidebar.append("Hayate", HELP);
        return;
    }
    let key = folded(text);
    if matches!(
        key.as_str(),
        "やめて" | "取消" | "キャンセル" | "やっぱりいい"
    ) {
        sidebar.local_context = Context::default();
        sidebar.set_status("取り消しました。");
        return;
    }
    let waiting = sidebar.local_context.waiting.take();
    let last = sidebar.local_context.last.take();
    let cmd = if waiting.is_none() {
        language::understand(text, last)
    } else {
        None
    };
    let command = if let Some(cmd) = cmd {
        cmd
    } else if let Some(kind) = waiting {
        if text.chars().count() > 160 || text.chars().any(char::is_control) {
            sidebar.set_status("160文字以内で指定してください。");
            return;
        }
        Command {
            kind,
            count: None,
            text: text.to_owned(),
        }
    } else {
        let (kind, reply) = match key.as_str() {
            "調べて" | "検索" | "検索して" | "ウェブ検索" | "ネットで調べて" => {
                (Some(Web), "何を検索する？")
            }
            "ページ内検索" | "このページで探して" | "ページ内で探して" => {
                (Some(Find), "ページ内でどの言葉を探す？")
            }
            "タブを切り替えて" | "タブを切り替えたい" => {
                (Some(Named), "どのタブ？ タイトルの一部を教えて。")
            }
            "グループに入れて" | "タブをグループ化して" => {
                (Some(Group), "グループ名は？")
            }
            _ if key.contains("タブ") => (
                None,
                "「タブ一覧」「右から2番目へ」「タブを3つ開いて」などを試してね。",
            ),
            _ if key.contains("検索") || key.contains("探") => (
                None,
                "「ページ内で〇〇を検索」「〇〇を検索して」のどちらかな？",
            ),
            _ => (None, "「ヘルプ」で使える操作を確認できます。"),
        };
        sidebar.local_context.waiting = kind;
        sidebar.append("Hayate", reply);
        return;
    };
    let kind = command.kind;
    if let Err(error) = run(state, command) {
        state.agent.set_status(&error);
        return;
    }
    if state.agent.pending_local.is_none() {
        state.agent.local_context.last = Some(kind);
        if !matches!(kind, Clock | List | DuplicateList | ZoomInfo)
            && unsafe { gtk_widget_get_visible(state.agent.status) } == 0
        {
            state.agent.set_status("操作を実行しました。")
        }
    }
}

// Window close signals must run after the callback releases State's mutable borrow.
pub(super) fn approve(data: *mut c_void) -> bool {
    let mut exit = None;
    let mut handled = false;
    callback(data, |state| {
        let Some(plan) = state.agent.pending_local.take() else {
            return 0;
        };
        handled = true;
        state.agent.hide_review();
        if !state.agent.local || !state.agent.enabled {
            return 0;
        }
        match plan {
            Pending::Tabs(tabs) => {
                if !tabs
                    .iter()
                    .all(|&(id, v)| state.tabs.iter().any(|t| t.id == id && t.version == v))
                {
                    state
                        .agent
                        .set_status("タブが変わりました。もう一度指定してね。");
                    return 0;
                }
                for (id, _) in tabs {
                    if let Some(i) = state.tabs.iter().position(|t| t.id == id) {
                        state.close_at(i);
                        if state.tabs.iter().any(|t| t.id == id) {
                            break;
                        }
                    }
                }
            }
            Pending::Search(query) => state.create(format!("? {query}")),
            Pending::Visit(address) => state.create(address),
            Pending::Exit(all) => exit = Some((state.window, all)),
        }
        0
    });
    if let Some((window, all)) = exit {
        let windows = if all {
            super::super::WINDOWS.with(|windows| {
                windows
                    .borrow()
                    .iter()
                    .filter_map(|w| {
                        let s = w.state.try_borrow().ok()?;
                        s.alive.then_some(s.window)
                    })
                    .collect()
            })
        } else {
            vec![window]
        };
        for w in windows {
            unsafe { gtk_window_close(w) }
        }
    }
    handled
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dictionary_routes_to_expected_actions() {
        let phrases = include_str!("local_phrases.tsv");
        assert!(phrases.lines().count() > 1000);
        let mut bad = Vec::new();
        for line in phrases.lines() {
            let (key, pattern) = line.split_once('\t').unwrap();
            let sample = pattern.replace("{n}", "3").replace("{text}", "Rust GTK");
            let result = language::understand(&sample, None);
            if result.as_ref().is_none_or(|c| {
                Some(c.kind) != intent(key)
                    || pattern.contains("{n}") && c.count != Some(3)
                    || pattern.contains("{text}") && c.text != "Rust GTK"
            }) {
                bad.push((line, result));
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
    #[test]
    fn assistant_understands_counts_names_and_refusals() {
        let parse = |s: &str| language::understand(s, None);
        for (s, kind, n) in [
            ("タブを３つ開いて", Open, 3),
            ("お願い、右のタブを二つ閉じてください！", Right, 2),
            ("左のタブを閉じて", Left, 1),
            ("右のタブを閉じてください", Right, 1),
            ("タブを十個開いて", Open, 10),
            ("3番目のタブへ", Select, 3),
        ] {
            let cmd = parse(s).unwrap();
            assert_eq!((cmd.kind, cmd.count), (kind, Some(n)));
        }
        for s in HELP.lines() {
            assert!(parse(s).is_some(), "{s}");
        }
        for s in [
            "ウィンドウを閉じないで",
            "タブを0個開いて",
            "ブラウザを終了するな",
            "閉じていいか確認",
            "タブを-2個閉じて",
        ] {
            assert!(parse(s).is_none(), "{s}");
        }
        assert_eq!(
            parse("ページ内で「Rust GTK」を検索").unwrap().text,
            "Rust GTK"
        );
    }
}

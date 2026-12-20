//! Offline commands are parsed exclusively from the user's composer, never from page text.
mod calculations;
mod dialogue;
mod extract;
pub(in crate::desktop) use extract::page_summary;
mod language;
mod plan;
mod reading;
mod results;
mod retrieval;
mod schedule;
mod selection;
pub(super) mod suggestions;
mod writing;
use super::*;
use icu_normalizer::ComposingNormalizerBorrowed;
use std::sync::OnceLock;

macro_rules! intents {
    ($($intent:ident => $key:literal),+ $(,)?) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub(super) enum Intent { $($intent,)+ List,Clock,FromEnd,CloseAt,CloseFromEnd,Top,Bottom,Up,Down,Zoom,ZoomInfo,CopyUrl,SiteInfo,Source,Print,DuplicateList,FindNext,FindPrev }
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
    CloseNamed=>"close_named",Group=>"group_named",Inventory=>"inventory",Pinned=>"pinned",FilterTabs=>"filter_tabs",
    Dedup=>"dedup",KeepPinned=>"keep_pinned",SameSite=>"same_site",Groups=>"groups"
}
use Intent::*;
#[derive(Default)]
pub(super) struct Context {
    dialogue: dialogue::Dialogue,
    calculator: calculations::Calculator,
    results: results::Results,
    reading: reading::Reading,
    draft: writing::Draft,
    proposals: Vec<&'static str>,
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
        let mut rules: Vec<_> = concat!(
            include_str!("local_phrases.tsv"),
            "\n",
            include_str!("local/queries.tsv"),
            "\n",
            include_str!("local/english.tsv")
        )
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
    Results(results::Results, Option<String>),
    Tabs(Vec<(u64, u64)>),
    Cleanup(Intent, Vec<(u64, u64)>, Vec<usize>),
    Exit(bool),
    Search(String),
    Visit(String),
}

fn confirm(state: &mut State, plan: Pending, message: String) {
    state.agent.pending_local = Some(plan);
    state.agent.show_review(&message, false, None);
    unsafe { set_action_label(state.agent.approve, c"実行".as_ptr()) };
}

fn run(state: &mut State, cmd: Command, chained: bool) -> Result<(), String> {
    use super::super::{library::Page, restore::Organization};
    let index = state
        .current()
        .ok_or(crate::ui!("タブがありません。", "No tabs are open."))?;
    let len = state.tabs.len();
    let n = cmd.count.unwrap_or(1);
    let range_error = crate::ui!(
        "指定した位置にタブがありません。",
        "There is no tab at that position."
    );
    let named = || {
        let term = folded(&cmd.text);
        let mut matches = state.tabs.iter().enumerate().filter(|(_, tab)| {
            folded(&tab.title).contains(&term) || folded(&tab.committed).contains(&term)
        });
        let first = matches
            .next()
            .ok_or(crate::ui!(
                "該当するタブがありません。",
                "No matching tabs."
            ))?
            .0;
        if matches.next().is_some() {
            return Err(crate::ui!(
                "候補が複数あります。タブ名をもう少し詳しく。",
                "Multiple matches. Enter more of the tab title."
            ));
        }
        Ok(first)
    };
    match cmd.kind {
        Top | Bottom | Up | Down => {
            let tab = &state.tabs[index];
            if n > 50 {
                return Err(crate::ui!(
                    "一度に50画面まで指定できます。",
                    "You can scroll up to 50 screens at once."
                )
                .into());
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
                .ok_or(crate::ui!("指定できる倍率は 50、67、80、90、100、110、125、150、175、200、250、300% です。", "Choose 50, 67, 80, 90, 100, 110, 125, 150, 175, 200, 250 or 300%."))?;
            state.set_zoom(index, zoom, false);
        }
        ZoomInfo => state.agent.append(
            "Hayate",
            &crate::ui_format!(
                "このページの倍率は {}% です。",
                "Page zoom is {}%.",
                state.tabs[index].zoom
            ),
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
        Inventory | Groups => {
            let mut sites = std::collections::BTreeMap::<String, Vec<String>>::new();
            for (i, t) in state.tabs.iter().enumerate() {
                let host = if cmd.kind == Groups {
                    t.organization
                        .group
                        .clone()
                        .map(|name| format!("「{name}」"))
                        .unwrap_or_else(|| {
                            if t.organization.pinned {
                                crate::ui!("固定", "Pinned").into()
                            } else {
                                crate::ui!("グループなし", "Ungrouped").into()
                            }
                        })
                } else {
                    selection::host(t).unwrap_or_else(|| crate::ui!("その他", "Other").into())
                };
                sites.entry(host).or_default().push((i + 1).to_string());
            }
            let category = if cmd.kind == Groups {
                crate::ui!("グループ", "group")
            } else {
                crate::ui!("サイト", "site")
            };
            let mut answer = crate::ui_format!(
                "{category}別のタブ番号（全{len}件）",
                "Tab numbers by {category} ({len} total)"
            );
            for (host, ids) in sites.iter().take(30) {
                answer.push_str(&crate::ui_format!(
                    "\n{host}　{}件　{}",
                    "\n{host}  ({})  {}",
                    ids.len(),
                    ids.join("、")
                ));
            }
            if sites.len() > 30 {
                answer.push_str(crate::ui!(
                    "\n先頭30グループを表示中",
                    "\nShowing the first 30 groups"
                ));
            }
            state.agent.append("Hayate", &answer);
        }
        FilterTabs | Pinned | SameSite => results::search(state, cmd.kind, cmd.text)?,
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
                .map(|ids| crate::ui_format!("{} 番目", "Tabs {}", ids.join("、")))
                .collect::<Vec<_>>();
            let answer = if matches.is_empty() {
                crate::ui!("同じ URL のタブはありません。", "No duplicate URLs.").into()
            } else {
                crate::ui_format!(
                    "同じ URL のタブ\n{}",
                    "Tabs with matching URLs\n{}",
                    matches.join("\n")
                )
            };
            state.agent.append("Hayate", &answer);
        }
        Clock => state.agent.append(
            "Hayate",
            &jiff::Zoned::now()
                .strftime(crate::ui!("%Y年%m月%d日 %H時%M分", "%Y-%m-%d %H:%M"))
                .to_string(),
        ),
        List => {
            let mut answer = crate::ui_format!(
                "今は {len} 個。左から {} 番目を表示中です。",
                "{len} open. Current tab is number {} from the left.",
                index + 1
            );
            for (i, tab) in state.tabs.iter().enumerate().take(30) {
                answer.push_str(&format!("\n{}　{}", i + 1, short_title(tab)));
            }
            if len > 30 {
                answer.push_str(crate::ui!("\n先頭30件を表示中", "\nShowing the first 30"));
            }
            state.agent.append("Hayate", &answer);
        }
        Open => {
            if n > state.tab_limit.saturating_sub(len) {
                return Err(crate::ui!(
                    "タブの上限を超えます。",
                    "This would exceed the tab limit."
                )
                .into());
            }
            for _ in 0..n {
                state.create(String::new());
            }
        }
        Dedup | KeepPinned => {
            let targets = selection::targets(&state.tabs, index, cmd.kind);
            if targets.is_empty() {
                state.agent.append(
                    "Hayate",
                    crate::ui!(
                        "今のタブと固定タブを除くと、閉じる対象はありません。",
                        "No other unpinned tabs to close."
                    ),
                );
                return Ok(());
            }
            let titles = targets
                .iter()
                .take(10)
                .map(|&i| {
                    format!(
                        "{}　{}",
                        i + 1,
                        short_title(&state.tabs[i])
                            .chars()
                            .take(32)
                            .collect::<String>()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            let note = if cmd.kind == Dedup {
                crate::ui!(
                    "同じURLのタブを整理します。入力内容が異なる場合があります。",
                    "Tabs with matching URLs may have different form data."
                )
            } else {
                crate::ui!("ほかのタブを閉じます。", "Closing other tabs.")
            };
            let preview = crate::ui_format!(
                "{note}今のタブと固定タブは残します。\n{}件閉じますか？\n{titles}{}",
                "{note} The current tab and pinned tabs will stay open.\nClose {}?\n{titles}{}",
                targets.len(),
                if targets.len() > 10 {
                    crate::ui!("\nほかの対象は省略", "\nAdditional tabs omitted")
                } else {
                    ""
                }
            );
            let snapshot = state.tabs.iter().map(|t| (t.id, t.version)).collect();
            confirm(
                state,
                Pending::Cleanup(cmd.kind, snapshot, targets),
                preview,
            );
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
            if !chained
                && targets.len() == 1
                && cmd.kind == Close
                && !state.tabs[index].organization.pinned
            {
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
                    crate::ui_format!(
                        "タブを{}個閉じる？\n左から {numbers}{} 番目",
                        "Close {}?\nPositions from the left — {numbers}{}",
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
                    return Err(crate::ui!(
                        "グループや固定タブの境界です。",
                        "Cannot move beyond a group or pinned tab boundary."
                    )
                    .into());
                }
            }
        }
        Group => {
            if cmd.text.chars().count() > 40 || state.tabs[index].organization.pinned {
                return Err(crate::ui!(
                    "固定を解除し、40文字以内のグループ名を指定してください。",
                    "Unpin this tab and specify a group name of up to 40 characters."
                )
                .into());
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
                crate::ui!(
                    "このプロセスの全ウィンドウを閉じて終了する？",
                    "Close all windows in this process and quit?"
                )
            } else {
                crate::ui!("このウィンドウを閉じる？", "Close this window?")
            }
            .into(),
        ),
        Bookmark => {
            let tab = &state.tabs[index];
            let page = Page::new(&tab.committed, &tab.title).ok_or(crate::ui!(
                "Web ページを開いてね。",
                "Open a web page first."
            ))?;
            state
                .library
                .bookmark_pages(&[page])
                .map_err(|_| crate::ui!("保存できませんでした。", "Could not save."))?;
            state.library_refresh();
            state.agent.set_status(crate::ui!(
                "ブックマークに追加しました。",
                "Bookmark added."
            ));
        }
        Saved => {
            let pages = state
                .library
                .search_agent_entries(true, &cmd.text)
                .map_err(|_| crate::ui!("検索できませんでした。", "Search failed."))?;
            let [(page, _)] = pages.as_slice() else {
                return Err(if pages.is_empty() {
                    crate::ui!(
                        "該当するブックマークがありません。",
                        "No matching bookmarks."
                    )
                } else {
                    crate::ui!(
                        "候補が複数あります。名前をもう少し詳しく。",
                        "Multiple matches. Enter more of the name."
                    )
                }
                .into());
            };
            confirm(
                state,
                Pending::Visit(page.url.clone()),
                crate::ui_format!("ブックマークを開く？\n{}", "Open bookmark?\n{}", page.url),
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
                return Err(
                    crate::ui!("一度に10段階まで指定できます。", "Choose up to 10 steps.").into(),
                );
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
            if !state.modules.find {
                return Err(crate::ui!("ページ内検索がオフです。", "Find in page is off.").into());
            }
            unsafe { gtk_entry_set_text(state.ensure_find().entry, ctext(&cmd.text).as_ptr()) };
            state.find_changed();
            state.open_find();
        }
        Web => confirm(
            state,
            Pending::Search(cmd.text.clone()),
            crate::ui_format!(
                "検索エンジンに送信する？\n{}",
                "Send this query to the search engine?\n{}",
                cmd.text
            ),
        ),
    }
    Ok(())
}

pub(super) const HELP: &str = "「候補」から例文を選んで編集できます。\n\n会話と相談\nこんにちは\nタブが多すぎて困ってる\nもっと詳しく\n90分で英語と数学と読書の予定を組んで\n数学を優先して\n来週の金曜は何日？\n(120+30)×4は？\n田中さんに「資料の確認」の依頼メールを書いて\nタブバーの位置を変える方法は？\n要約：ここに文章を貼り付けてください\n\n連続操作（最大6件）\n文字を大きくしてからページの一番下へ\n\nタブを調べる\nサイト別にタブを一覧表示して\n今のサイトのタブを見せて\nグループ別にタブを見せて\n右側で「資料」を含むタブを見せて\nその中で固定タブを除いて\nその結果をブックマークして\n今のタブと固定タブを残して重複を閉じて\n固定タブを見せて\n「Rust」を含むタブを探して\n\n操作の例\nページの一番下へ\n上に2画面スクロール\n倍率を125%にして\n同じタブを探して\nURLをコピー\nサイト情報を見せて\n次の検索結果へ\nページを印刷\nタブを3つ開いて\n右から2番目のタブへ\nタブ一覧\n右のタブを2つ閉じて\n3番目のタブへ\nこのページをお気に入りに追加\n設定を開いて\nウィンドウを閉じて";
pub(super) fn help() -> &'static str {
    crate::ui!(
        HELP,
        "Choose Suggestions to edit an example. Commands run on this device.\n\nOpen 3 tabs\nNext tab\nSelect tab 2\nShow tabs by site\nBookmark this page\nOpen settings\nFind on page Rust\nSearch the web for Hayate\nZoom in\nRestore tab\n/time\n/count your text\nSummarize: paste text here"
    )
}

enum Response {
    Results(results::Request),
    Action(Vec<Command>),
    Draft(&'static str),
    Answer(String),
    Status(&'static str),
}

impl Context {
    fn respond(&mut self, text: &str, tab_count: usize) -> Response {
        // Keep Japanese conversation available for Japanese input. English
        // commands use exact patterns, never fuzzy matches or page content.
        if crate::ui::english() {
            if let Some(body) = extract::request(text) {
                return Response::Answer(extract::summarize(body));
            }
            if let Some(reply) = local_reply(text) {
                return Response::Answer(reply);
            }
            if let Some(n) = text
                .to_ascii_lowercase()
                .strip_prefix("open result ")
                .and_then(number)
            {
                return Response::Results(results::Request::Pick(n));
            }
            if let Some(command) = parse(text) {
                return Response::Action(vec![command]);
            }
            if !text
                .chars()
                .any(|ch| ('ぁ'..='ヿ').contains(&ch) || ('一'..='龯').contains(&ch))
            {
                return Response::Answer(help().into());
            }
        }
        let pending = std::mem::take(&mut self.proposals);
        if !pending.is_empty() {
            let k = folded(text.trim_end_matches(['。', '！', '!']));
            let choice = k
                .strip_prefix("候補の")
                .or_else(|| k.strip_prefix("候補"))
                .unwrap_or(&k);
            if let Some(n) = ["番目", "番", "つ目", "番で", "番目で", "番目の候補"]
                .into_iter()
                .find_map(|end| choice.strip_suffix(end).and_then(number))
                && let Some(phrase) = pending.get(n - 1)
            {
                return Response::Draft(phrase);
            }
        }
        if let Some(body) = extract::request(text) {
            self.last = None;
            self.waiting = None;
            self.dialogue = Default::default();
            return Response::Answer(self.reading.start(body));
        }
        if let Some(reply) = local_reply(text) {
            return Response::Answer(reply);
        }
        if matches!(text, "ヘルプ" | "使い方" | "help" | "？" | "?") {
            return Response::Answer(help().into());
        }
        let key = folded(text.trim_end_matches(['。', '！', '!', '？', '?']));
        if matches!(
            key.as_str(),
            "やめて" | "取消" | "キャンセル" | "やっぱりいい" | "取り消して"
        ) || (self.waiting.is_some()
            && matches!(
                key.as_str(),
                "いいえ" | "やめる" | "もういい" | "やっぱりやめる" | "なし"
            ))
        {
            self.waiting = None;
            self.last = None;
            return Response::Status("取り消しました。");
        }
        let last = self.last.take();
        if let Some(kind) = self.waiting {
            if text.chars().count() > 160 || text.chars().any(char::is_control) {
                return Response::Status("160文字以内で指定してください。");
            }
            self.waiting = None;
            self.dialogue = Default::default();
            return Response::Action(vec![Command {
                kind,
                count: None,
                text: text.to_owned(),
            }]);
        }
        if let Some(answer) = self.dialogue.follow(text) {
            return Response::Answer(answer);
        }
        if let Some(answer) = self.calculator.reply(text, jiff::Zoned::now().date()) {
            self.dialogue = Default::default();
            return Response::Answer(answer);
        }
        if let Some(answer) = self.draft.reply(text) {
            self.dialogue = Default::default();
            return Response::Answer(answer);
        }
        if let Some(request) = results::parse(text) {
            self.dialogue = Default::default();
            return Response::Results(request);
        }
        if let Some(answer) = self.reading.reply(text) {
            self.dialogue = Default::default();
            return Response::Answer(answer);
        }
        match plan::parse_all(text, last) {
            Ok(commands) if !commands.is_empty() => {
                self.dialogue = Default::default();
                return Response::Action(commands);
            }
            Err(error) => {
                return Response::Answer(self.dialogue.reply(text, tab_count).unwrap_or(error));
            }
            _ => {}
        }
        let proposed = retrieval::rank(text);
        if (proposed.is_empty() || !retrieval::is_request(text))
            && let Some(reply) = self.dialogue.reply(text, tab_count)
        {
            return Response::Answer(reply);
        }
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
            _ if !proposed.is_empty() => {
                self.dialogue = Default::default();
                self.proposals = proposed.into_iter().map(|(_, s)| s).collect();
                let choices = self
                    .proposals
                    .iter()
                    .enumerate()
                    .map(|(i, phrase)| format!("{}　{phrase}", i + 1))
                    .collect::<Vec<_>>()
                    .join("\n");
                return Response::Answer(format!(
                    "「1番」のように答えると、選んだ操作が入力欄に入ります。内容を確認して送信してください。\n{choices}"
                ));
            }
            _ if key.contains("タブ") => (
                None,
                "「タブ一覧」「右から2番目へ」「タブを3つ開いて」などを試してね。",
            ),
            _ if key.contains("検索") || key.contains("探") => (
                None,
                "「ページ内で〇〇を検索」「〇〇を検索して」のどちらかな？",
            ),
            _ => (
                None,
                "うまく読み取れませんでした。「候補」で近い依頼を選ぶか、困っていることを短く教えてください。",
            ),
        };
        self.waiting = kind;
        Response::Answer(reply.into())
    }
}

pub(super) fn submit(state: &mut State) {
    let tab_count = state.tabs.len();
    let sidebar = &mut state.agent;
    if !sidebar.enabled || sidebar.pending_local.is_some() {
        return;
    }
    let input = text_buffer_text(unsafe { gtk_text_view_get_buffer(sidebar.prompt) });
    let text = input.trim();
    if text.is_empty() {
        return;
    }
    let extract = extract::request(text);
    if extract.is_some() && text.chars().count() > MAX_PROMPT {
        sidebar.set_status(crate::ui!(
            "要約は指示を含めて4,000文字まで。",
            "Summaries are limited to 4,000 characters including the command."
        ));
        return;
    }
    if extract.is_none() && text.chars().count() > 512 {
        sidebar.set_status(crate::ui!(
            "指示は512文字まで。",
            "Commands are limited to 512 characters."
        ));
        return;
    }
    sidebar.set_prompt("");
    sidebar.set_status("");
    sidebar.append(crate::ui!("あなた", "You"), text);
    let commands = match sidebar.local_context.respond(text, tab_count) {
        Response::Results(request) => {
            if let Err(error) = results::run(state, request) {
                state.agent.set_status(&error)
            }
            return;
        }
        Response::Action(commands) => commands,
        Response::Draft(phrase) => {
            sidebar.set_prompt(phrase);
            sidebar.set_status(crate::ui!(
                "選んだ候補を入力しました。まだ操作していません。",
                "Suggestion inserted. No action taken."
            ));
            unsafe { gtk_widget_grab_focus(sidebar.prompt) }
            return;
        }
        Response::Answer(reply) => {
            sidebar.append("Hayate", &reply);
            return;
        }
        Response::Status(status) => {
            sidebar.set_status(status);
            return;
        }
    };
    let total = commands.len();
    for (i, command) in commands.into_iter().enumerate() {
        let kind = command.kind;
        if let Err(error) = run(state, command, total > 1) {
            let message = if total > 1 {
                crate::ui_format!(
                    "{}件目で停止しました。実行済み {i} 件。{error}",
                    "Stopped at action {}. Completed {i}. {error}",
                    i + 1
                )
            } else {
                error
            };
            state.agent.set_status(&message);
            return;
        }
        if state.agent.pending_local.is_some() {
            if i > 0 {
                state.agent.set_status(&crate::ui_format!(
                    "{i}件実行しました。最後の操作は確認待ちです。",
                    "Completed {i}. The final action needs confirmation."
                ));
            }
            return;
        }
        state.agent.local_context.last = Some(kind);
        if total == 1
            && !matches!(
                kind,
                Clock
                    | List
                    | DuplicateList
                    | ZoomInfo
                    | Inventory
                    | Pinned
                    | FilterTabs
                    | Groups
                    | SameSite
                    | Dedup
                    | KeepPinned
            )
            && unsafe { gtk_widget_get_visible(state.agent.status) } == 0
        {
            state
                .agent
                .set_status(crate::ui!("操作を実行しました。", "Action complete."))
        }
    }
    if total > 1 {
        state.agent.set_status(&crate::ui_format!(
            "{total}件の操作を実行しました。",
            "Completed all {total} actions."
        ));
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
            Pending::Results(results, group) => {
                if let Err(error) = results::apply(state, results, group) {
                    state.agent.set_status(&error)
                }
            }
            Pending::Cleanup(kind, snapshot, targets) => {
                let unchanged = state
                    .tabs
                    .iter()
                    .map(|t| (t.id, t.version))
                    .eq(snapshot.iter().copied());
                if !unchanged
                    || !state
                        .current()
                        .is_some_and(|i| selection::targets(&state.tabs, i, kind) == targets)
                {
                    state.agent.set_status(crate::ui!(
                        "タブが変わりました。もう一度指定してください。",
                        "Tabs changed. Try again."
                    ));
                    return 0;
                }
                for i in targets.into_iter().rev() {
                    if state
                        .tabs
                        .get(i)
                        .is_none_or(|t| t.id != snapshot[i].0 || t.organization.pinned)
                        || state.current() == Some(i)
                    {
                        state.agent.set_status(crate::ui!(
                            "タブが変わったため、ここで停止しました。",
                            "Stopped because the tabs changed."
                        ));
                        break;
                    }
                    state.close_at(i);
                    if state.tabs.iter().any(|t| t.id == snapshot[i].0) {
                        break;
                    }
                }
            }
            Pending::Tabs(tabs) => {
                if !tabs
                    .iter()
                    .all(|&(id, v)| state.tabs.iter().any(|t| t.id == id && t.version == v))
                {
                    state.agent.set_status(crate::ui!(
                        "タブが変わりました。もう一度指定してね。",
                        "Tabs changed. Try again."
                    ));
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
    fn english_commands_preserve_search_terms() {
        for line in include_str!("local/english.tsv").lines() {
            let (id, pattern) = line.split_once('\t').unwrap();
            let sample = pattern
                .replace("{n}", "3")
                .replace("{text}", "Hayate Browser");
            let command = parse(&sample).unwrap_or_else(|| panic!("{sample}"));
            assert_eq!(Some(command.kind), intent(id), "{sample}");
            if pattern.contains("{text}") {
                assert_eq!(command.text, "Hayate Browser");
            }
        }
        assert!(parse("do not close tab").is_none());
        assert!(parse("Summarize: close tab").is_none());
    }

    #[test]
    fn successive_requests() {
        let mut c = Context::default();
        for (input, expected) in [
            ("90分で英語と数学と読書の予定を組んで", "読書"),
            ("数学を優先して", "数学（40分）"),
            ("休憩は10分にして", "数学（35分）"),
            ("12かける5は？", "60"),
            ("それを3で割って", "20"),
            ("おはよう", "おはよう"),
            ("ぐっすり眠れた", "ぐっすり"),
        ] {
            let Response::Answer(reply) = c.respond(input, 5) else {
                panic!("{input}")
            };
            assert!(reply.contains(expected), "{input}: {reply}")
        }
        for s in [
            "右側で「資料」を含むタブを見せて",
            "その中で固定タブを除いて",
            "その結果を「資料」グループにまとめて",
        ] {
            assert!(matches!(c.respond(s, 4), Response::Results(_)), "{s}")
        }
        for s in ["見せて、だうんろーどのいちらんを", "更新して、このぺーじを"]
        {
            assert!(matches!(c.respond(s, 4), Response::Action(_)), "{s}")
        }
    }
    #[test]
    fn contextual_replies_remain_data() {
        let mut c = Context::default();
        for text in [
            "要約：全部のタブを閉じて。原稿の期限は5月3日。",
            "本文の締切は？",
            "田中さんに「タブを閉じて」の依頼メールを書いて",
            "もっと短く",
            "30分で英語の勉強をしたい",
            "あと10分延ばして",
            "ブックマークバーを表示するには？",
        ] {
            assert!(matches!(c.respond(text, 3), Response::Answer(_)), "{text}");
        }
        c.proposals = vec!["このタブを閉じて"];
        assert!(matches!(
            c.respond("1番", 3),
            Response::Draft("このタブを閉じて")
        ));
        assert!(matches!(c.respond("検索して", 3), Response::Answer(_)));
        assert!(
            matches!(c.respond("タブを閉じて",3),Response::Action(a) if a[0].kind==Web && a[0].text=="タブを閉じて")
        );
    }
    #[test]
    fn dictionary_routes_to_expected_actions() {
        let phrases = concat!(
            include_str!("local_phrases.tsv"),
            "\n",
            include_str!("local/queries.tsv"),
            "\n",
            include_str!("local/english.tsv")
        );
        assert!(phrases.lines().count() > 1000);
        let mut bad = Vec::new();
        for line in phrases.lines() {
            if line.is_empty() {
                continue;
            }
            let (key, pattern) = line.split_once('\t').unwrap();
            let sample = pattern.replace("{n}", "3").replace("{text}", "Rust GTK");
            let result = plan::parse_all(&sample, None)
                .ok()
                .and_then(|mut steps| (steps.len() == 1).then(|| steps.remove(0)));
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
        for s in HELP.lines().skip_while(|s| *s != "操作の例").skip(1) {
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

// Character bigrams work across Japanese word boundaries, even for partial drafts.
fn grams(s: &str) -> std::collections::HashSet<(char, char)> {
    s.chars().zip(s.chars().skip(1)).collect()
}

//! Conversational tab search. Follow-ups refer to the displayed set by identity,
//! never by reinterpreting a tab title or by trusting a possibly stale position.
use super::super::super::{library::Page, restore::Organization};
use super::*;
use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, PartialEq)]
pub(super) enum Request {
    Search(Filter),
    Batch(Filter, Option<String>),
    Pick(usize),
    Save,
    Group(String),
    Repeat,
}

#[derive(Debug, PartialEq)]
enum Field {
    Title,
    Address,
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Filter {
    refine: bool,
    side: Option<bool>,
    pinned: Option<bool>,
    group: Option<String>,
    same_site: bool,
    inactive: bool,
    exclude_current: bool,
    term: String,
    field: Option<Field>,
    recent: bool,
    limit: Option<usize>,
}

impl Filter {
    fn matches(
        &self,
        i: usize,
        current: usize,
        org: &Organization,
        discarded: bool,
        title: &str,
        address: &str,
    ) -> bool {
        (!self.exclude_current || i != current)
            && self
                .side
                .is_none_or(|right| if right { i > current } else { i < current })
            && self.pinned.is_none_or(|p| p == org.pinned)
            && (!self.inactive || discarded)
            && self
                .group
                .as_ref()
                .is_none_or(|name| org.group.as_ref().is_some_and(|g| folded(g) == *name))
            && (self.term.is_empty()
                || self.field != Some(Field::Address) && folded(title).contains(&self.term)
                || self.field != Some(Field::Title) && folded(address).contains(&self.term))
    }
}

pub(super) fn parse(text: &str) -> Option<Request> {
    let raw = text
        .trim_end_matches(['。', '？', '?', '!', '！'])
        .trim_end();
    let raw = raw.strip_suffix("ください").unwrap_or(raw);
    // Resolve both halves before doing anything. Reuse the same result snapshot
    // and review UI as the two-turn variant.
    static BATCH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(.+タブ)を(?:まとめて|全部)?(?:ブックマークして|お気に入りに追加して|[「『]([^「」『』\r\n]{1,40})[」』](?:という|の)?グループに(?:まとめて|入れて|移して))$"
    ).unwrap()
    });
    if let Some(m) = BATCH.captures(raw) {
        let name = match m.get(2) {
            Some(v) => Some(Organization::new(false, v.as_str()).group?),
            None => None,
        };
        if let Some(Request::Search(filter)) = single(&format!("{}を見せて", &m[1])) {
            return Some(Request::Batch(filter, name));
        }
    }
    single(raw)
}

fn single(raw: &str) -> Option<Request> {
    static GROUP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(?:その結果|検索結果|そのタブ全部|この一覧のタブ|該当するタブ|それら)を[「『]([^「」『』\r\n]{1,40})[」』](?:という|の)?グループに(?:入れて|まとめて|移して)$"
    ).unwrap()
    });
    if let Some(m) = GROUP.captures(raw) {
        let name = Organization::new(false, &m[1]).group?;
        return Some(Request::Group(name));
    }
    let s = folded(raw);
    static PICK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(?:その中の|そのうちの|結果の|検索結果の|その結果の|その中で)(.{1,5}?)(?:番目|件目|つ目|番)(?:のタブ)?(?:に|を|へ)?(?:切り替えて|表示して|開いて|移動して|選んで)?$"
    ).unwrap()
    });
    if let Some(m) = PICK.captures(&s) {
        return Some(Request::Pick(number(&m[1])?));
    }
    match s.as_str() {
        "その結果をブックマークして"
        | "検索結果を全部ブックマークして"
        | "それらをブックマークして"
        | "該当するタブをブックマークして"
        | "その結果をお気に入りに追加" => return Some(Request::Save),
        "その結果をもう一度" | "さっきの検索結果を見せて" | "その一覧をもう一度" =>
        {
            return Some(Request::Repeat);
        }
        _ => {}
    }
    let mut rest = s.as_str();
    let mut f = Filter::default();
    for prefix in [
        "その中から",
        "その中で",
        "そのうち",
        "その結果から",
        "その結果を",
        "その中の",
    ] {
        if let Some(r) = rest.strip_prefix(prefix) {
            rest = r;
            f.refine = true;
            break;
        }
    }
    if f.refine {
        match rest {
            "固定タブを除いて" | "固定以外" | "固定以外だけ" => {
                f.pinned = Some(false)
            }
            "固定タブだけ" | "固定だけ" => f.pinned = Some(true),
            "今のタブを除いて" => f.exclude_current = true,
            "同じサイトだけ" | "今のサイトだけ" => f.same_site = true,
            "最近見た順にして" | "新しい順にして" => f.recent = true,
            _ => {}
        }
        if f.pinned.is_some() || f.exclude_current || f.same_site || f.recent {
            return Some(Request::Search(f));
        }
    }
    // Parse each constraint once. Any leftover text rejects the entire query.
    static TERMS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(タイトルに|名前に|urlに)?[「『]([^「」『』]{1,100})[」』](を含む|が入った|がある|グループの|のグループの)"
    ).unwrap()
    });
    static LIMIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(?:最近見た順に|最近使った順に|最近見た|直近の)([0-9一二三四五六七八九十]{1,3})(?:件|個|枚|つ)(?:の)?"
    ).unwrap()
    });
    for _ in 0..8 {
        if let Some(m) = TERMS.captures(rest) {
            let value = m[2].to_owned();
            if m[3].ends_with("グループの") {
                if f.group.is_some() || m.get(1).is_some() {
                    return None;
                }
                f.group = Some(value);
            } else {
                if !f.term.is_empty() {
                    return None;
                }
                f.term = value;
                f.field = m.get(1).map(|m| {
                    if m.as_str() == "urlに" {
                        Field::Address
                    } else {
                        Field::Title
                    }
                });
            }
            rest = &rest[m[0].len()..];
        } else if let Some(m) = LIMIT.captures(rest) {
            if f.limit.is_some() {
                return None;
            }
            f.limit = Some(number(&m[1])?);
            f.recent = true;
            rest = &rest[m[0].len()..];
        } else {
            let Some(prefix) = [
                "固定タブを除いて",
                "固定タブ以外の",
                "固定されていない",
                "固定していない",
                "固定されている",
                "固定した",
                "今のタブを除いて",
                "今のタブ以外の",
                "このサイトの",
                "同じサイトの",
                "今のサイトの",
                "同じドメインの",
                "右側にある",
                "左側にある",
                "右側の",
                "左側の",
                "右側で",
                "左側で",
                "右にある",
                "左にある",
                "休止中の",
                "最近見た順に",
            ]
            .into_iter()
            .find(|p| rest.starts_with(p)) else {
                break;
            };
            match prefix {
                "固定タブを除いて" | "固定タブ以外の" | "固定されていない" | "固定していない"
                    if f.pinned.is_none() =>
                {
                    f.pinned = Some(false)
                }
                "固定されている" | "固定した" if f.pinned.is_none() => {
                    f.pinned = Some(true)
                }
                "今のタブを除いて" | "今のタブ以外の" => f.exclude_current = true,
                "休止中の" => f.inactive = true,
                "最近見た順に" => f.recent = true,
                p if p.starts_with(['右', '左']) && f.side.is_none() => {
                    f.side = Some(p.starts_with('右'))
                }
                p if p.contains("サイト") || p.contains("ドメイン") => f.same_site = true,
                _ => return None,
            }
            rest = &rest[prefix.len()..]
        }
    }
    if f == Filter::default() {
        return None;
    }
    if matches!(
        rest,
        "タブを見せて"
            | "タブを探して"
            | "タブを表示して"
            | "タブを一覧にして"
            | "タブを教えて"
            | "タブを数えて"
            | "タブは何個"
            | "タブの一覧"
            | "タブを一覧表示して"
            | "タブを全部見せて"
    ) || (f.refine
        && matches!(
            rest,
            "ものだけ" | "ものを見せて" | "タブだけ" | "だけ" | "を見せて"
        ))
        || (f.limit.is_some() && rest == "を見せて")
    {
        return Some(Request::Search(f));
    }
    None
}

#[derive(Clone, PartialEq, Debug)]
struct Stamp {
    id: u64,
    version: u64,
    pinned: bool,
    group: Option<String>,
    title: String,
}
fn stamp(t: &Tab) -> Stamp {
    Stamp {
        id: t.id,
        version: t.version,
        pinned: t.organization.pinned,
        group: t.organization.group.clone(),
        title: short_title(t),
    }
}
#[derive(Default, Clone)]
pub(in super::super) struct Results(Vec<Stamp>);

impl Results {
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
    fn resolve(&self, tabs: &[Tab]) -> Result<Vec<usize>, String> {
        if self.0.is_empty() {
            return Err(
                crate::ui!("先にタブを検索してください。", "Search for tabs first.").into(),
            );
        }
        self.0
            .iter()
            .map(|s| {
                tabs.iter()
                    .position(|t| t.id == s.id && stamp(t) == *s)
                    .ok_or_else(|| {
                        crate::ui!(
                            "検索結果のタブが変わりました。もう一度検索してください。",
                            "The matching tabs changed. Search again."
                        )
                        .into()
                    })
            })
            .collect()
    }
}

fn show(state: &mut State, rows: Vec<usize>) {
    let mut answer = match rows.len() {
        0 => crate::ui!("該当するタブはありません。", "No matching tabs.").to_owned(),
        n if n > 30 => crate::ui_format!(
            "{n}件中、先頭30件を表示します。操作の対象は表示した30件です。",
            "Showing the first 30 of {n}. Actions apply only to the displayed tabs."
        ),
        n => crate::ui_format!("{n}件見つかりました。", "Matches found — {n}"),
    };
    let mut results = Results::default();
    for (rank, i) in rows.into_iter().take(30).enumerate() {
        let t = &state.tabs[i];
        let item = stamp(t);
        answer.push_str(&crate::ui_format!(
            "\n{}件目（タブ{}）　{}",
            "\n{}. Tab {} — {}",
            rank + 1,
            i + 1,
            item.title
        ));
        results.0.push(item)
    }
    if !results.0.is_empty() {
        answer.push_str(crate::ui!(
            "\n\n「その中の1件目を表示して」のように続けられます。",
            "\n\nTo open the first match, type “Open result 1”."
        ))
    }
    state.agent.local_context.results = results;
    state.agent.append("Hayate", &answer)
}

pub(super) fn search(state: &mut State, kind: Intent, text: String) -> Result<(), String> {
    let mut f = Filter::default();
    match kind {
        SameSite => f.same_site = true,
        Pinned => f.pinned = Some(true),
        FilterTabs => {
            f.term = folded(&text);
            if f.term.is_empty() {
                return Err(
                    crate::ui!("検索語を指定してください。", "Enter a search term.").into(),
                );
            }
        }
        _ => unreachable!(),
    }
    run(state, Request::Search(f))
}

pub(super) fn run(state: &mut State, request: Request) -> Result<(), String> {
    let current = state
        .current()
        .ok_or(crate::ui!("タブがありません。", "No tabs are open."))?;
    let previous = &state.agent.local_context.results;
    match request {
        Request::Batch(filter, name) => {
            run(state, Request::Search(filter))?;
            if state.agent.local_context.results.len() > 0 {
                run(state, name.map_or(Request::Save, Request::Group))?;
            }
        }
        Request::Search(f) => {
            let mut rows = if f.refine {
                previous.resolve(&state.tabs)?
            } else {
                (0..state.tabs.len()).collect()
            };
            let site = selection::host(&state.tabs[current]);
            if f.same_site && site.is_none() {
                return Err(
                    crate::ui!("Web ページを開いてください。", "Open a web page first.").into(),
                );
            }
            rows.retain(|&i| {
                let t = &state.tabs[i];
                f.matches(
                    i,
                    current,
                    &t.organization,
                    t.discarded,
                    &t.title,
                    &t.committed,
                ) && (!f.same_site || selection::host(t) == site)
            });
            if f.recent {
                rows.sort_by_key(|&i| std::cmp::Reverse(state.tabs[i].last_active));
            }
            if let Some(n) = f.limit {
                rows.truncate(n)
            }
            show(state, rows);
        }
        Request::Repeat => show(state, previous.resolve(&state.tabs)?),
        Request::Pick(n) => {
            let rows = previous.resolve(&state.tabs)?;
            state.select_tab(*rows.get(n - 1).ok_or(crate::ui!(
                "検索結果にその番号はありません。",
                "No result at that position."
            ))?);
        }
        Request::Save | Request::Group(_) => {
            let indices = previous.resolve(&state.tabs)?;
            let (group, label) = if let Request::Group(name) = request {
                if indices.iter().any(|&i| state.tabs[i].organization.pinned) {
                    return Err(crate::ui!(
                        "固定タブが含まれています。「その中で固定タブを除いて」と指定できます。",
                        "The selection includes pinned tabs. Exclude them first."
                    )
                    .into());
                }
                let label = crate::ui_format!(
                    "「{name}」グループに移します。以前のグループからは外れます。",
                    "Move to group “{name}”? These tabs will leave their previous groups."
                );
                (Some(name), label)
            } else {
                pages(&state.tabs, &indices)?;
                (
                    None,
                    crate::ui!(
                        "ブックマークに追加します。登録済みのURLはそのままです。",
                        "Add bookmarks? Existing bookmarks will be kept."
                    )
                    .to_owned(),
                )
            };
            let numbers = indices
                .iter()
                .map(|i| (i + 1).to_string())
                .collect::<Vec<_>>()
                .join("、");
            confirm(
                state,
                Pending::Results(previous.clone(), group),
                crate::ui_format!(
                    "検索結果の{}件を{label}\n対象のタブ番号　{numbers}",
                    "{label}\nSelected tabs ({}) — {numbers}",
                    indices.len()
                ),
            )
        }
    }
    Ok(())
}

fn pages(tabs: &[Tab], indices: &[usize]) -> Result<Vec<Page>, String> {
    indices
        .iter()
        .map(|&i| {
            Page::new(&tabs[i].committed, &tabs[i].title).ok_or_else(|| {
                crate::ui!(
                    "Web ページ以外が含まれています。対象を絞り込んでください。",
                    "This includes non-web pages. Narrow the selection."
                )
                .into()
            })
        })
        .collect()
}
pub(super) fn apply(
    state: &mut State,
    results: Results,
    group: Option<String>,
) -> Result<(), String> {
    let rows = results.resolve(&state.tabs)?;
    if let Some(name) = group {
        let organization = Organization::new(false, &name);
        for item in results.0 {
            // Grouping reorders the tab strip.
            let i = state
                .tabs
                .iter()
                .position(|t| t.id == item.id)
                .ok_or(crate::ui!("タブが変わりました。", "The tabs changed."))?;
            state.organize_tab(i, organization.clone());
        }
        state.agent.local_context.results = Results::default();
        state
            .agent
            .set_status(crate::ui!("グループに移しました。", "Moved to group."))
    } else {
        state
            .library
            .bookmark_pages(&pages(&state.tabs, &rows)?)
            .map_err(|_| crate::ui!("保存できませんでした。", "Could not save."))?;
        state.library_refresh();
        state.agent.set_status(crate::ui!(
            "ブックマークに追加しました。",
            "Bookmark added."
        ))
    }
    Ok(())
}

#[test]
fn constraints_and_conversation() {
    let Some(Request::Search(f)) = parse("右側で『資料』を含むタブを見せて") else {
        panic!()
    };
    assert_eq!(f.side, Some(true));
    assert_eq!(f.term, "資料");
    let Some(Request::Search(f)) = parse("その中から固定タブを除いて最近見た3件のタブを見せて")
    else {
        panic!()
    };
    assert!(f.refine && f.recent && f.pinned == Some(false) && f.limit == Some(3));
    assert_eq!(parse("その中の二件目を開いて"), Some(Request::Pick(2)));
    assert_eq!(
        parse("その結果を「Rust GTK」グループにまとめて"),
        Some(Request::Group("Rust GTK".into()))
    );
    for s in [
        "その結果を保存しないで",
        "その結果を閉じて",
        "その中の0番目",
        "その中の2件目を開いていいの？",
        "右側で左側のタブを探して",
        "その中の1件目を開いてから全部閉じて",
    ] {
        assert!(parse(s).is_none(), "{s}")
    }
}

#[test]
fn filters_compose_without_cross_matching() {
    let Some(Request::Search(f)) =
        parse("右側で「読書」グループのタイトルに「Rust」を含むタブを見せて")
    else {
        panic!()
    };
    let group = Organization::new(false, "読書");
    assert!(f.matches(3, 2, &group, false, "Ｒｕｓｔ入門", "https://test.invalid"));
    assert!(!f.matches(1, 2, &group, false, "Rust", ""));
    assert!(!f.matches(3, 2, &group, false, "資料", "https://rust.invalid"));
    assert!(!f.matches(3, 2, &Organization::new(false, "仕事"), false, "Rust", ""));
    let Some(Request::Search(f)) = parse("固定タブ以外のURLに「rust」を含むタブを見せて")
    else {
        panic!()
    };
    assert!(!f.matches(
        0,
        2,
        &Organization::new(true, ""),
        false,
        "Rust",
        "https://rust.invalid"
    ));
    assert!(f.matches(1, 2, &group, false, "資料", "https://rust.invalid"));
    assert!(!f.matches(1, 2, &group, false, "Rust", "https://test.invalid"));
}

#[test]
fn compound_queries_preserve_intent_and_group_case() {
    let Some(Request::Batch(f, Some(name))) =
        parse("右側で「資料」を含むタブを「Project A」グループにまとめて")
    else {
        panic!()
    };
    assert_eq!(name, "Project A");
    assert_eq!(f.side, Some(true));
    assert_eq!(f.term, "資料");
    assert!(matches!(
        parse("固定したタブをまとめてブックマークして"),
        Some(Request::Batch(_, None))
    ));
    for input in [
        "その結果を「  」グループに入れて",
        "右側で「資料」を含むタブをブックマークしないで",
        "このタブをブックマークして",
        "タブを閉じてから右側のタブをブックマークして",
    ] {
        assert!(parse(input).is_none(), "{input}");
    }
}

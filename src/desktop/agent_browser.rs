//! Browser chrome actions exposed to the sidebar, separate from page-worker operations.

mod preferences;
use std::collections::HashMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{State, agent_client::tool, library::Page, restore::Organization, session::Action};
use url::Url;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Access {
    pub page: bool,
    pub tabs: bool,
    pub history: bool,
    pub bookmarks: bool,
    pub downloads: bool,
    pub settings: bool,
}

impl Access {
    pub fn includes(self, earlier: Self) -> bool {
        (!earlier.page || self.page)
            && (!earlier.tabs || self.tabs)
            && (!earlier.history || self.history)
            && (!earlier.bookmarks || self.bookmarks)
            && (!earlier.downloads || self.downloads)
            && (!earlier.settings || self.settings)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Collection {
    History,
    Bookmarks,
}

impl Collection {
    fn bookmarks(self) -> bool {
        self == Self::Bookmarks
    }

    fn permitted(self, access: Access) -> bool {
        match self {
            Self::History => access.history,
            Self::Bookmarks => access.bookmarks,
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum TabOperation {
    Select,
    Close,
    Duplicate,
    Pin,
    Unpin,
    Detach,
    Suspend,
    Back,
    Forward,
    Reload,
    ReloadUncached,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    MoveLeft,
    MoveRight,
}

impl TabOperation {
    fn label(self) -> &'static str {
        match self {
            Self::Select => crate::ui!("タブを選択", "Select tab"),
            Self::Close => crate::ui!("タブを閉じる", "Close tab"),
            Self::Duplicate => crate::ui!("タブを複製", "Duplicate tab"),
            Self::Pin => crate::ui!("タブをピン留め", "Pin tab"),
            Self::Unpin => crate::ui!("ピン留めを解除", "Unpin tab"),
            Self::Detach => crate::ui!("タブを別ウィンドウへ移動", "Move tab to another window"),
            Self::Suspend => crate::ui!("背景タブを休止", "Suspend background tab"),
            Self::Back => crate::ui!("前のページへ移動", "Go back"),
            Self::Forward => crate::ui!("次のページへ移動", "Go forward"),
            Self::Reload => crate::ui!("ページを再読み込み", "Reload page"),
            Self::ReloadUncached => {
                crate::ui!("キャッシュを使わず再読み込み", "Reload without cache")
            }
            Self::ZoomIn => crate::ui!("ページを拡大", "Zoom in"),
            Self::ZoomOut => crate::ui!("ページを縮小", "Zoom out"),
            Self::ResetZoom => crate::ui!("ページの倍率をリセット", "Reset zoom"),
            Self::MoveLeft => crate::ui!("タブを前へ移動", "Move tab earlier"),
            Self::MoveRight => crate::ui!("タブを後ろへ移動", "Move tab later"),
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Panel {
    Settings,
    Downloads,
    History,
    Bookmarks,
    Extensions,
    ClearData,
    SearchTabs,
    NewWindow,
    PrivateWindow,
    BookmarkBar,
    Fullscreen,
    NewTab,
    RestoreTab,
    SiteInfo,
    Find,
    PageSource,
    Print,
    SoftwareInfo,
    BookmarkAllTabs,
    TaskManager,
    DeveloperConsole,
    SiteApps,
    CopyAddress,
}

impl Panel {
    fn label(self) -> &'static str {
        match self {
            Self::Settings => crate::ui!("設定を開く", "Open settings"),
            Self::Downloads => crate::ui!("ダウンロードを表示", "Show downloads"),
            Self::History => crate::ui!("履歴画面を開く", "Open history"),
            Self::Bookmarks => crate::ui!("ブックマーク画面を開く", "Open bookmarks"),
            Self::Extensions => crate::ui!("拡張機能の管理画面を開く", "Manage extensions"),
            Self::ClearData => {
                crate::ui!("閲覧データ消去の設定を開く", "Open browsing data settings")
            }
            Self::SearchTabs => crate::ui!("タブ検索を開く", "Search tabs"),
            Self::NewWindow => crate::ui!("新しいウィンドウを開く", "Open a new window"),
            Self::PrivateWindow => {
                crate::ui!("プライベートウィンドウを開く", "Open a private window")
            }
            Self::BookmarkBar => {
                crate::ui!("ブックマークバーの表示を切り替え", "Toggle bookmarks bar")
            }
            Self::Fullscreen => crate::ui!("全画面表示を切り替え", "Toggle full screen"),
            Self::NewTab => crate::ui!("空のタブを開く", "Open a blank tab"),
            Self::RestoreTab => crate::ui!("閉じたタブを復元", "Reopen closed tab"),
            Self::SiteInfo => crate::ui!(
                "現在のサイト情報と権限を表示",
                "Show site information and permissions"
            ),
            Self::Find => crate::ui!("ページ内検索を開く", "Find in page"),
            Self::PageSource => crate::ui!("ページのソースを表示", "View page source"),
            Self::Print => crate::ui!("ページの印刷画面を開く", "Open print dialog"),
            Self::SoftwareInfo => crate::ui!("ソフトウェア情報を開く", "About Hayate"),
            Self::BookmarkAllTabs => {
                crate::ui!("開いているタブをブックマークに追加", "Bookmark open tabs")
            }
            Self::TaskManager => crate::ui!("タスクマネージャーを表示", "Show task manager"),
            Self::DeveloperConsole => {
                crate::ui!("開発者コンソールを表示", "Show developer console")
            }
            Self::SiteApps => crate::ui!("サイトアプリの管理画面を開く", "Manage site apps"),
            Self::CopyAddress => crate::ui!(
                "ページのアドレスをクリップボードにコピー",
                "Copy page address"
            ),
        }
    }
}

#[derive(Clone)]
pub(super) enum BrowserTool {
    Preferences,
    ChangeSetting(preferences::Edit),
    ListTabs,
    Tab {
        id: u64,
        operation: TabOperation,
    },
    Group {
        ids: Vec<u64>,
        name: String,
    },
    Navigate {
        id: u64,
        url: Url,
    },
    Search {
        collection: Collection,
        query: String,
    },
    OpenSaved {
        collection: Collection,
        id: u64,
    },
    RemoveSaved {
        collection: Collection,
        id: u64,
    },
    SaveBookmark {
        id: u64,
    },
    RenameBookmark {
        id: u64,
        title: String,
    },
    SearchWeb(String),
    SearchDownloads(String),
    MoveBookmark {
        source: u64,
        target: u64,
        after: bool,
    },
    Panel(Panel),
}

pub(super) fn tools(access: Access, tools: &mut Vec<Value>) {
    if access.settings {
        tools.push(tool("browser_settings","Get current adjustable browser preferences and allowed values. No credentials or URLs.",&[]));
        tools.push(tool("change_setting","Propose one preference from browser_settings. Only after explicit approval. Use string values including 0 or 1 for booleans.",&[("key","string"),("value","string")]));
    }
    if access.tabs {
        tools.extend([
            tool("list_tabs", "List current window tabs, their IDs, groups, pinned state and selected state. URLs and titles are available only with page sharing.", &[]),
            tool("tab_action", "Apply an action to a tab ID from list_tabs. Close runs immediately. Other operations require confirmation. Operations: select, close, duplicate, pin, unpin, detach, suspend, back, forward, reload, reload_uncached, zoom_in, zoom_out, reset_zoom, move_left, move_right.", &[("tab_id", "integer"), ("operation", "string")]),
            tool("navigate_tab", "Navigate a tab ID from list_tabs to an HTTPS URL after confirmation.", &[("tab_id", "integer"), ("url", "string")]),
            json!({"type":"function","function":{
                "name":"set_tab_group",
                "description":"Assign tab IDs from list_tabs to a group immediately. Use an empty name to ungroup. Use the same name to move tabs into an existing group.",
                "parameters":{"type":"object","properties":{"tab_ids":{"type":"array","items":{"type":"integer"}},"name":{"type":"string"}},"required":["tab_ids","name"],"additionalProperties":false}
            }}),
            tool("search_web", "Open a search using the user's current search engine after confirmation.", &[("query","string")]),
            tool("browser_command", "Open browser UI or perform a chrome action. new_tab runs immediately. Other commands require confirmation. Commands: settings, downloads, history, bookmarks, extensions, clear_data, search_tabs, new_window, private_window, bookmark_bar, fullscreen, new_tab, restore_tab, site_info, find, page_source, print, software_info, bookmark_all_tabs, task_manager, developer_console, site_apps, copy_address. History, restore_tab and bookmark-library commands also require the corresponding data permission. UI-only commands do not return page or stored data.", &[("command","string")]),
        ]);
    }
    if access.history {
        tools.push(tool("search_history", "Search browsing history. Empty query returns recent visits. Results omit URL queries and fragments and contain IDs for saved_page_action.", &[("query", "string")]));
    }
    if access.bookmarks {
        tools.push(tool("search_bookmarks", "Search bookmarks. Empty query lists recent bookmarks. Results omit URL queries and fragments and contain IDs for saved_page_action.", &[("query", "string")]));
        if access.tabs {
            tools.push(tool(
                "bookmark_tab",
                "Save a tab from list_tabs as a bookmark after confirmation.",
                &[("tab_id", "integer")],
            ));
        }
        tools.push(tool("move_bookmark", "Move a bookmark before or after another bookmark from the latest results after confirmation.", &[("source_id","integer"), ("target_id","integer"), ("after","boolean")]));
        tools.push(tool(
            "rename_bookmark",
            "Rename a bookmark from the latest bookmark results after confirmation.",
            &[("entry_id", "integer"), ("title", "string")],
        ));
    }
    if access.downloads {
        tools.push(tool("search_downloads", "Search recent completed downloads by file name. Empty query returns recent downloads. Returns file names and dates only.", &[("query","string")]));
    }
    if access.history || access.bookmarks {
        tools.push(tool("saved_page_action", "Open or remove one entry from the latest search results after confirmation. Use collection history or bookmarks and operation open or remove. Opening also requires tab control and uses the original URL.", &[("collection", "string"), ("entry_id", "integer"), ("operation", "string")]));
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TabId {
    tab_id: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TabChange {
    tab_id: u64,
    operation: TabOperation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    tab_ids: Vec<u64>,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Navigation {
    tab_id: u64,
    url: Url,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    query: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryAction {
    collection: Collection,
    entry_id: u64,
    operation: EntryOperation,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum EntryOperation {
    Open,
    Remove,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BookmarkTitle {
    entry_id: u64,
    title: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    command: Panel,
}

fn safe_text(text: &str, limit: usize) -> bool {
    text.chars().count() <= limit && !text.chars().any(char::is_control)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BookmarkMove {
    source_id: u64,
    target_id: u64,
    after: bool,
}

impl BrowserTool {
    pub fn parse(name: &str, args: &str) -> Option<Self> {
        Some(match name {
            "browser_settings" => {
                serde_json::from_str::<Empty>(args).ok()?;
                Self::Preferences
            }
            "change_setting" => Self::ChangeSetting(preferences::Edit::parse(args)?),
            "list_tabs" => {
                serde_json::from_str::<Empty>(args).ok()?;
                Self::ListTabs
            }
            "tab_action" => {
                let TabChange { tab_id, operation } = serde_json::from_str(args).ok()?;
                Self::Tab {
                    id: tab_id,
                    operation,
                }
            }
            "set_tab_group" => {
                let Group { mut tab_ids, name } = serde_json::from_str(args).ok()?;
                if tab_ids.is_empty() || tab_ids.len() > 24 || !safe_text(&name, 40) {
                    return None;
                }
                tab_ids.sort_unstable();
                tab_ids.dedup();
                Self::Group {
                    ids: tab_ids,
                    name: name.trim().into(),
                }
            }
            "navigate_tab" => {
                let Navigation { tab_id, url } = serde_json::from_str(args).ok()?;
                if url.scheme() != "https" || !super::agent_page::public_url(&url) {
                    return None;
                }
                Self::Navigate { id: tab_id, url }
            }
            "search_history" | "search_bookmarks" => {
                let Query { query } = serde_json::from_str(args).ok()?;
                if !safe_text(&query, 160) {
                    return None;
                }
                let collection = if name == "search_history" {
                    Collection::History
                } else {
                    Collection::Bookmarks
                };
                Self::Search {
                    collection,
                    query: query.trim().into(),
                }
            }
            "saved_page_action" => {
                let EntryAction {
                    collection,
                    entry_id,
                    operation,
                } = serde_json::from_str(args).ok()?;
                match operation {
                    EntryOperation::Open => Self::OpenSaved {
                        collection,
                        id: entry_id,
                    },
                    EntryOperation::Remove => Self::RemoveSaved {
                        collection,
                        id: entry_id,
                    },
                }
            }
            "bookmark_tab" => {
                let TabId { tab_id } = serde_json::from_str(args).ok()?;
                Self::SaveBookmark { id: tab_id }
            }
            "rename_bookmark" => {
                let BookmarkTitle { entry_id, title } = serde_json::from_str(args).ok()?;
                if title.trim().is_empty() || !safe_text(&title, 160) {
                    return None;
                }
                Self::RenameBookmark {
                    id: entry_id,
                    title: title.trim().into(),
                }
            }
            "search_web" | "search_downloads" => {
                let Query { query } = serde_json::from_str(args).ok()?;
                if !safe_text(&query, 500) {
                    return None;
                }
                if name == "search_downloads" {
                    Self::SearchDownloads(query.trim().into())
                } else if query.trim().is_empty() {
                    return None;
                } else {
                    Self::SearchWeb(query.trim().into())
                }
            }
            "move_bookmark" => {
                let BookmarkMove {
                    source_id,
                    target_id,
                    after,
                } = serde_json::from_str(args).ok()?;
                if source_id == target_id {
                    return None;
                }
                Self::MoveBookmark {
                    source: source_id,
                    target: target_id,
                    after,
                }
            }
            "browser_command" => {
                let Command { command } = serde_json::from_str(args).ok()?;
                Self::Panel(command)
            }
            _ => return None,
        })
    }

    pub fn permitted(&self, access: Access) -> bool {
        match self {
            Self::Preferences | Self::ChangeSetting(_) => access.settings,
            Self::Search { collection, .. } | Self::RemoveSaved { collection, .. } => {
                collection.permitted(access)
            }
            Self::OpenSaved { collection, .. } => access.tabs && collection.permitted(access),
            Self::RenameBookmark { .. } | Self::MoveBookmark { .. } => access.bookmarks,
            Self::SearchDownloads(_) => access.downloads,
            Self::Panel(Panel::History | Panel::RestoreTab) => access.tabs && access.history,
            Self::Panel(Panel::Bookmarks | Panel::BookmarkAllTabs) => {
                access.tabs && access.bookmarks
            }
            Self::SaveBookmark { .. } => access.bookmarks && access.tabs,
            _ => access.tabs,
        }
    }

    pub fn review(&self, context: &Context) -> Option<String> {
        let text = match self {
            Self::ChangeSetting(edit) => edit.review(),
            Self::Preferences | Self::ListTabs | Self::Search { .. } | Self::SearchDownloads(_) => {
                return None;
            }
            Self::Tab {
                operation: TabOperation::Close,
                ..
            }
            | Self::Group { .. }
            | Self::Panel(Panel::NewTab) => return None,
            Self::Tab { id, operation } => {
                crate::ui_format!("{}\nタブ {id}", "{}\nTab {id}", operation.label())
            }
            Self::Navigate { id, url } => crate::ui_format!(
                "タブ {id} で開く\n{}",
                "Open in tab {id}\n{}",
                url.as_str().chars().take(512).collect::<String>()
            ),
            Self::OpenSaved { collection, id } => entry_review(
                context,
                *collection,
                *id,
                crate::ui!("保存されたページを開く", "Open saved page"),
            ),
            Self::RemoveSaved { collection, id } => {
                let label = if collection.bookmarks() {
                    crate::ui!("ブックマークを削除", "Remove bookmark")
                } else {
                    crate::ui!("履歴の項目を削除", "Remove history entry")
                };
                entry_review(context, *collection, *id, label)
            }
            Self::SaveBookmark { id } => {
                crate::ui_format!("ブックマークに追加\nタブ {id}", "Add bookmark\nTab {id}")
            }
            Self::RenameBookmark { id, title } => entry_review(
                context,
                Collection::Bookmarks,
                *id,
                &crate::ui_format!(
                    "ブックマークの名前を「{title}」に変更",
                    "Rename bookmark to “{title}”"
                ),
            ),
            Self::SearchWeb(query) => crate::ui_format!(
                "既定の検索エンジンで検索\n{query}",
                "Search with the default engine\n{query}"
            ),
            Self::MoveBookmark {
                source,
                target,
                after,
            } => format!(
                "{}\n{}",
                entry_review(
                    context,
                    Collection::Bookmarks,
                    *source,
                    crate::ui!("ブックマークを移動", "Move bookmark")
                ),
                entry_review(
                    context,
                    Collection::Bookmarks,
                    *target,
                    if *after {
                        crate::ui!("この項目の後ろへ", "After this item")
                    } else {
                        crate::ui!("この項目の前へ", "Before this item")
                    }
                ),
            ),
            Self::Panel(panel) => panel.label().into(),
        };
        Some(text)
    }
}

fn display_url(url: &Url) -> String {
    let mut url = url.clone();
    url.set_query(None);
    url.set_fragment(None);
    url.as_str().chars().take(512).collect()
}

fn display_page(page: &Page) -> String {
    Url::parse(&page.url)
        .ok()
        .map_or_else(String::new, |url| display_url(&url))
}

fn entry_review(context: &Context, collection: Collection, id: u64, label: &str) -> String {
    let entry = context.entry(collection, id).ok();
    if let Some(entry) = entry {
        format!("{label}\n{}\n{}", entry.title, display_page(entry))
    } else {
        crate::ui_format!("{label}\n項目 {id}", "{label}\nItem {id}")
    }
}

#[derive(Default)]
pub(super) struct Context {
    tabs: HashMap<u64, u64>,
    entries: HashMap<u64, (Collection, Page)>,
    next_entry: u64,
}

impl Context {
    fn entry(&self, collection: Collection, id: u64) -> Result<&Page, String> {
        self.entries
            .get(&id)
            .filter(|(source, _)| *source == collection)
            .map(|(_, page)| page)
            .ok_or_else(|| {
                "Search this collection again and use an entry ID from the latest results.".into()
            })
    }

    fn tab(&self, state: &State, id: u64) -> Result<usize, String> {
        state
            .tabs
            .iter()
            .position(|tab| tab.id == id && self.tabs.get(&id) == Some(&tab.version))
            .ok_or_else(|| format!("Tab {id} changed or is unavailable. Call list_tabs again."))
    }
}

pub(super) fn execute(
    state: &mut State,
    tool: BrowserTool,
    access: Access,
    context: &mut Context,
    approved: bool,
) -> Result<(Value, bool), String> {
    if !tool.permitted(access) || (tool.review(context).is_some() && !approved) {
        return Err("This browser action has not been authorized.".into());
    }
    if !state.modules.tabs
        && matches!(
            &tool,
            BrowserTool::ListTabs
                | BrowserTool::Tab { .. }
                | BrowserTool::Group { .. }
                | BrowserTool::OpenSaved { .. }
                | BrowserTool::SearchWeb(_)
                | BrowserTool::Navigate { .. }
                | BrowserTool::Panel(
                    Panel::NewTab | Panel::RestoreTab | Panel::SearchTabs | Panel::BookmarkAllTabs
                )
        )
    {
        return Err(crate::ui!(
            "単一ページではタブ操作を利用できません。",
            "Tab actions are unavailable in single-page mode."
        )
        .into());
    }
    let mut retarget = false;
    match tool {
        BrowserTool::Preferences => return Ok((preferences::describe(), false)),
        BrowserTool::ChangeSetting(edit) => {
            if state.tabs.iter().any(|tab| tab.settings_changed) {
                return Err(crate::ui!(
                    "設定画面に未保存の変更があります。先に保存または破棄してください。",
                    "Save or discard your pending settings changes first."
                )
                .into());
            }
            let result = edit.apply()?;
            state.sync_settings();
            return Ok((result, false));
        }
        BrowserTool::ListTabs => {
            context.tabs = state.tabs.iter().map(|tab| (tab.id, tab.version)).collect();
            let active = state.current();
            let tabs = state.tabs.iter().enumerate().map(|(index, tab)| {
                let mut value = json!({"tab_id": tab.id, "position": index + 1, "selected": active == Some(index),
                    "group": tab.organization.group, "pinned": tab.organization.pinned, "suspended": tab.discarded});
                if access.page && let Some(page) = Page::new(&tab.committed, &tab.title) {
                    let (title, address) = page.agent_metadata();
                    value["title"] = json!(title);
                    value["url"] = json!(address.chars().take(512).collect::<String>());
                }
                value
            }).collect::<Vec<_>>();
            return Ok((json!({"tabs": tabs}), false));
        }
        BrowserTool::Tab { id, operation } => {
            let index = context.tab(state, id)?;
            match operation {
                TabOperation::Select => {
                    state.select_tab(index);
                    retarget = true;
                }
                TabOperation::Close => {
                    state.close_at(index);
                    if state.tabs.iter().any(|tab| tab.id == id) {
                        return Err("The tab was not closed.".into());
                    }
                    retarget = true;
                }
                TabOperation::Duplicate => {
                    let before = state.tabs.len();
                    state.duplicate_tab(index);
                    if state.tabs.len() == before {
                        return Err("The browser could not duplicate the tab.".into());
                    }
                    retarget = true;
                }
                TabOperation::Pin | TabOperation::Unpin => {
                    state.organize_tab(
                        index,
                        Organization::new(matches!(operation, TabOperation::Pin), ""),
                    );
                }
                TabOperation::Detach => {
                    state.request_detach_tab(index);
                    if state.tabs.iter().any(|tab| tab.id == id) {
                        return Err("The tab is unavailable for moving to a new window.".into());
                    }
                    retarget = true;
                }
                TabOperation::Suspend => {
                    if !state.can_request_discard(index) {
                        return Err("Only an idle background tab can be suspended.".into());
                    }
                    state.request_discard(index, true);
                    return Ok((
                        json!({"status":"Suspension requested. Call list_tabs to verify."}),
                        false,
                    ));
                }
                TabOperation::Back
                | TabOperation::Forward
                | TabOperation::Reload
                | TabOperation::ReloadUncached => {
                    state.select_tab(index);
                    state.navigate(match operation {
                        TabOperation::Back => Action::Back,
                        TabOperation::Forward => Action::Forward,
                        TabOperation::ReloadUncached => Action::ReloadUncached,
                        _ => Action::Reload,
                    });
                    retarget = true;
                }
                TabOperation::ZoomIn | TabOperation::ZoomOut | TabOperation::ResetZoom => {
                    state.select_tab(index);
                    state.change_zoom(match operation {
                        TabOperation::ZoomIn => 1,
                        TabOperation::ZoomOut => -1,
                        _ => 0,
                    });
                    retarget = true;
                }
                TabOperation::MoveLeft | TabOperation::MoveRight => {
                    let right = matches!(operation, TabOperation::MoveRight);
                    let neighbor = if right {
                        index.checked_add(1)
                    } else {
                        index.checked_sub(1)
                    };
                    if neighbor.is_none_or(|neighbor| neighbor >= state.tabs.len()) {
                        return Err("The tab is already at the edge of its strip.".into());
                    }
                    state.select_tab(index);
                    state.move_tab(right);
                    if state.tabs.get(index).is_some_and(|tab| tab.id == id) {
                        return Err("The tab cannot cross that pinned or group boundary.".into());
                    }
                    retarget = true;
                }
            }
        }
        BrowserTool::Group { ids, name } => {
            for &id in &ids {
                let index = context.tab(state, id)?;
                if state.tabs[index].organization.pinned && !name.is_empty() {
                    return Err(format!("Tab {id} is pinned. Unpin it before grouping."));
                }
            }
            let ordered = state
                .tabs
                .iter()
                .filter_map(|tab| ids.contains(&tab.id).then_some(tab.id))
                .collect::<Vec<_>>();
            for id in ordered {
                let index = context.tab(state, id)?;
                if !state.tabs[index].organization.pinned {
                    state.organize_tab(index, Organization::new(false, &name));
                }
            }
        }
        BrowserTool::Navigate { id, url } => {
            let index = context.tab(state, id)?;
            state.select_tab(index);
            state.navigate(Action::Address(url.into(), None));
            return Ok((
                json!({"status":"Navigation requested. Check the page after it loads."}),
                true,
            ));
        }
        BrowserTool::Search { collection, query } => {
            let pages = state
                .library
                .search_agent_entries(collection.bookmarks(), &query)
                .map_err(|_| "Could not read the browser collection.")?;
            context.entries.retain(|_, (kind, _)| *kind != collection);
            let mut results = Vec::new();
            for (page, visited_at) in pages {
                context.next_entry += 1;
                let id = context.next_entry;
                let (title, address) = page.agent_metadata();
                results.push(json!({"entry_id": id, "title": title, "url": address.chars().take(512).collect::<String>(), "visited_at_unix": visited_at}));
                context.entries.insert(id, (collection, page));
            }
            return Ok((json!({"entries": results}), false));
        }
        BrowserTool::OpenSaved { collection, id } => {
            let page = context.entry(collection, id)?;
            let before = state.tabs.len();
            state.create(page.url.clone());
            if state.tabs.len() == before {
                return Err("The browser could not open another tab.".into());
            }
            retarget = true;
        }
        BrowserTool::RemoveSaved { collection, id } => {
            let page = context.entry(collection, id)?;
            if collection.bookmarks() {
                state
                    .library
                    .remove_bookmark(&page.url)
                    .map_err(|_| "Could not remove the bookmark.")?;
            } else {
                state
                    .library
                    .remove_history(&page.url)
                    .map_err(|_| "Could not remove the visit.")?;
            }
            context.entries.remove(&id);
            state.library_refresh();
        }
        BrowserTool::SaveBookmark { id } => {
            let index = context.tab(state, id)?;
            let tab = &state.tabs[index];
            let page = Page::new(&tab.committed, &tab.title)
                .ok_or("This tab is not a bookmarkable web page.")?;
            state
                .library
                .bookmark_pages(&[page])
                .map_err(|_| "Could not save the bookmark.")?;
            state.library_refresh();
        }
        BrowserTool::RenameBookmark { id, title } => {
            let mut page = context.entry(Collection::Bookmarks, id)?.clone();
            page.title = title;
            state
                .library
                .rename_bookmark(&page)
                .map_err(|_| "Could not rename the bookmark.")?;
            context.entries.insert(id, (Collection::Bookmarks, page));
            state.library_refresh();
        }
        BrowserTool::SearchDownloads(query) => {
            let query = query.to_lowercase();
            let entries = state
                .library
                .download_history(100)
                .map_err(|_| "Could not read completed downloads.")?
                .into_iter()
                .filter_map(|(path, completed)| {
                    let name = std::path::Path::new(&path).file_name()?.to_string_lossy();
                    name.to_lowercase().contains(&query).then(|| {
                        json!({
                            "filename": name.chars().take(256).collect::<String>(),
                            "completed_at_unix": completed
                        })
                    })
                })
                .take(12)
                .collect::<Vec<_>>();
            return Ok((json!({"downloads": entries}), false));
        }
        BrowserTool::SearchWeb(query) => {
            let before = state.tabs.len();
            state.create(format!("? {query}"));
            if state.tabs.len() == before {
                return Err("The browser could not open a search tab.".into());
            }
            retarget = true;
        }
        BrowserTool::MoveBookmark {
            source,
            target,
            after,
        } => {
            let source = context.entry(Collection::Bookmarks, source)?;
            let target = context.entry(Collection::Bookmarks, target)?;
            state
                .library
                .move_bookmark(&source.url, &target.url, after)
                .map_err(|_| "Could not move the bookmark.")?;
            state.library_refresh();
        }
        BrowserTool::Panel(panel) => match panel {
            Panel::Settings => state.open_settings(),
            Panel::Downloads => {
                state.dismiss_popovers();
                state.downloads.show();
            }
            Panel::History => state.open_library(true),
            Panel::Bookmarks => state.open_library(false),
            Panel::Extensions => state.create("hayate:apps".into()),
            Panel::ClearData => state.create("hayate:settings?clear_data=1".into()),
            Panel::SearchTabs => state.open_tab_search(),
            Panel::Find => state.open_find(),
            Panel::SiteInfo => state.show_site_panel(),
            Panel::PageSource => state.page_source(false),
            Panel::Print => state.print_page(),
            Panel::SoftwareInfo => state.show_software_info(),
            Panel::BookmarkAllTabs => state.bookmark_tabs(),
            Panel::TaskManager => state.open_task_manager(),
            Panel::DeveloperConsole => state.open_developer_console(),
            Panel::SiteApps => state.create("hayate:apps".into()),
            Panel::CopyAddress => state.copy_page_address(),
            Panel::NewWindow => state.new_window(false),
            Panel::PrivateWindow => state.new_window(true),
            Panel::BookmarkBar => state.toggle_bookmarks_bar(),
            Panel::Fullscreen => state.toggle_fullscreen(),
            Panel::NewTab => {
                state.create(String::new());
                retarget = true;
            }
            Panel::RestoreTab => {
                let before = state.tabs.len();
                state.reopen_tab();
                if state.tabs.len() == before {
                    return Err("No closed tab could be restored.".into());
                }
                retarget = true;
            }
        },
    }
    Ok((
        json!({"status":"Browser command handled. Inspect the current tab list if needed."}),
        retarget,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_and_bookmarks_require_their_own_permission() {
        let tabs = Access {
            tabs: true,
            page: true,
            ..Default::default()
        };
        let history = Access {
            history: true,
            ..Default::default()
        };
        let bookmark = Access {
            bookmarks: true,
            ..Default::default()
        };
        let saved = BrowserTool::parse("search_history", r#"{"query":""}"#).unwrap();
        assert!(saved.permitted(history));
        assert!(!saved.permitted(tabs));
        assert!(!saved.permitted(bookmark));
        let remove = BrowserTool::parse(
            "saved_page_action",
            r#"{"collection":"bookmarks","entry_id":1,"operation":"remove"}"#,
        )
        .unwrap();
        assert!(remove.permitted(bookmark));
        assert!(!remove.permitted(history));
        assert!(remove.review(&Context::default()).is_some());
        assert!(!BrowserTool::Panel(Panel::RestoreTab).permitted(tabs));
        assert!(!tabs.includes(history));
        assert!(!Access::default().includes(bookmark));
        let mut advertised = Vec::new();
        tools(tabs, &mut advertised);
        assert!(
            advertised
                .iter()
                .any(|entry| entry["function"]["name"] == "list_tabs")
        );
        assert!(
            !advertised
                .iter()
                .any(|entry| entry["function"]["name"] == "search_history")
        );
    }

    #[test]
    fn only_basic_tab_changes_skip_review() {
        let action =
            BrowserTool::parse("set_tab_group", r#"{"tab_ids":[8,3,8],"name":"Work"}"#).unwrap();
        let context = Context::default();
        assert!(matches!(&action, BrowserTool::Group {ids,..} if ids == &[3,8]));
        for tool in [
            &action,
            &BrowserTool::Panel(Panel::NewTab),
            &BrowserTool::Tab {
                id: 3,
                operation: TabOperation::Close,
            },
        ] {
            assert!(tool.review(&context).is_none());
            assert!(!tool.permitted(Access::default()));
        }
        assert!(
            BrowserTool::Panel(Panel::RestoreTab)
                .review(&context)
                .is_some()
        );
        assert!(
            BrowserTool::Tab {
                id: 3,
                operation: TabOperation::Detach
            }
            .review(&context)
            .is_some()
        );
        assert!(!action.permitted(Access::default()));
        assert!(BrowserTool::parse("set_tab_group", r#"{"tab_ids":[],"name":"Work"}"#).is_none());
        assert!(
            BrowserTool::parse("navigate_tab", r#"{"tab_id":1,"url":"hayate:settings"}"#).is_none()
        );
    }
}

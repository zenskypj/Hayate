//! Built-in desktop modules. Missing fields preserve pre-store profiles.
use serde::{Deserialize, Serialize};

macro_rules! catalog {
    ($($field:ident: $label:expr, $default:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(from="SavedModules")]
        pub struct Modules {
            $(pub $field: bool,)+
        }

        // Early 0.4 profiles had separate bar and tab switches. A disabled
        // switch on either side migrates to single-page mode.
        #[derive(Deserialize)]
        struct SavedModules {
            tab_bar: Option<bool>,
            $( $field: Option<bool>, )+
        }

        impl From<SavedModules> for Modules {
            fn from(saved: SavedModules) -> Self {
                let mut modules = Self { $($field:saved.$field.unwrap_or($default),)+ };
                modules.tabs &= saved.tab_bar.unwrap_or(true);
                modules
            }
        }

        impl Default for Modules {
            fn default() -> Self {
                Self { $($field: $default,)+ }
            }
        }

        impl Modules {
            pub fn full() -> Self {
                Self { $($field: true,)+ }
            }

            pub fn minimal() -> Self {
                Self { $($field: false,)+ }
            }

            pub(crate) fn entries(&self) -> impl Iterator<Item = (&'static str, &'static str, bool)> {
                [$( (concat!("module_", stringify!($field)), $label, self.$field), )+].into_iter()
            }

            pub(super) fn set(&mut self, key: &str, value: &str) {
                let enabled = match value { "1" => true, "0" => false, _ => return };
                match key {
                    "module_tab_bar" => self.tabs = enabled,
                    $(concat!("module_", stringify!($field)) => self.$field = enabled,)+
                    _ => {}
                }
            }
        }
    }
}

catalog! {
    translation: crate::ui!("翻訳", "Translation"), true,
    extension_store: crate::ui!("拡張ストア連携", "Extension store integration"), true,
    gestures: crate::ui!("マウスの戻る・進む操作", "Mouse back and forward buttons"), true,
    diagnostics: crate::ui!("診断ログ出力", "Diagnostic logs"), true,
    setup_motion: crate::ui!("セットアップの演出", "Setup animations"), true,
    setup_sound: crate::ui!("セットアップの操作音", "Setup sounds"), true,
    character: crate::ui!("案内キャラクター", "Guide character"), true,
    preload: crate::ui!("プリロード（同一サイトのリンク先を先行取得）", "Preload same-site links"), false,
    tabs: crate::ui!("タブバーと複数タブ", "Tab bar and multiple tabs"), true,
    workspaces: crate::ui!("ワークスペース（グループ別表示）", "Workspaces"), false,
    split: crate::ui!("分割表示", "Split view"), false,
    tab_search: crate::ui!("タブ検索", "Tab search"), true,
    restore: crate::ui!("前回のセッションを復元", "Restore previous session"), true,
    reopen: crate::ui!("閉じたタブを記録・復元", "Record and reopen closed tabs"), true,
    navigation: crate::ui!("戻る・進む", "Back and forward"), true,
    reload: crate::ui!("再読み込み", "Reload"), true,
    menu: crate::ui!("ブラウザメニュー", "Browser menu"), true,
    suggestions: crate::ui!("アドレスバーの候補", "Address bar suggestions"), true,
    search: crate::ui!("アドレスバーからのウェブ検索", "Search from the address bar"), true,
    autofill: crate::ui!("保存済みの ID・パスワードの入力", "Autofill saved logins"), true,
    download_history: crate::ui!("ダウンロード履歴の保存と復元", "Keep download history"), true,
    audio: crate::ui!("音声ファイルの再生", "Audio playback"), true,
    video: crate::ui!("動画ファイルの再生", "Video file playback"), true,
    captions: crate::ui!("動画の字幕", "Video subtitles"), true,
    home_search: crate::ui!("ホームの検索欄", "Home search box"), true,
    wallpaper: crate::ui!("ホームの壁紙", "Home wallpaper"), true,
    frequent: crate::ui!("よく開くサイト", "Frequent sites"), true,
    bookmarks: crate::ui!("ブックマーク管理", "Bookmark management"), true,
    history: crate::ui!("閲覧履歴の記録", "Record browsing history"), true,
    history_list: crate::ui!("履歴一覧", "History"), true,
    find: crate::ui!("ページ内検索", "Find in page"), true,
    downloads: crate::ui!("ダウンロード", "Downloads"), true,
    passwords: crate::ui!("パスワード管理", "Password manager"), true,
    extensions: crate::ui!("拡張機能", "Extensions"), true,
    console: crate::ui!("開発者コンソール", "Developer console"), true,
    updates: crate::ui!("更新の自動確認", "Automatic update checks"), true,
    windows: crate::ui!("追加ウィンドウ", "Additional windows"), true,
    context: crate::ui!("ページの右クリックメニュー", "Page context menu"), true,
    print: crate::ui!("印刷", "Print"), true,
    source: crate::ui!("ページのソース表示", "View page source"), true,
    fullscreen: crate::ui!("全画面表示", "Full screen"), true,
    autoscroll: crate::ui!("中ボタンで自動スクロール", "Middle-click autoscroll"), true,
    tab_menu: crate::ui!("タブのメニュー", "Tab menu"), true,
    pin: crate::ui!("タブのピン留め操作", "Pin tabs"), true,
    private_window: crate::ui!("プライベートウィンドウの起動", "Open private windows"), true,
    save_page: crate::ui!("ページの保存", "Save page"), true,
    task_manager: crate::ui!("タスクマネージャー", "Task manager"), true,
    site_apps: crate::ui!("サイトアプリの追加・管理", "Add and manage site apps"), true,
    external_browser: crate::ui!("外部ブラウザで開く", "Open in another browser"), true,
    pdf: crate::ui!("PDF ビューア", "PDF viewer"), true,
    webrtc: crate::ui!("WebRTC 接続", "WebRTC connections"), true,
    screen_share: crate::ui!("画面共有", "Screen sharing"), false,
    camera: crate::ui!("カメラ", "Camera"), true,
    microphone: crate::ui!("マイク", "Microphone"), true,
    notifications: crate::ui!("サイトの通知", "Site notifications"), true,
    update_notifications: crate::ui!("更新通知", "Update alerts"), true,
    zoom: crate::ui!("ズーム操作", "Zoom controls"), true,
}

pub(crate) fn presets() -> &'static [(&'static str, &'static str, &'static str)] {
    crate::ui!(
        &[
            (
                "standard",
                "おすすめ · 日常",
                "検索、動画、パスワード管理など、普段使いの標準構成。",
            ),
            (
                "focus",
                "おすすめ · 集中",
                "単一ページで読む。戻る・進む、検索、ズームは手元に。",
            ),
            (
                "work",
                "おすすめ · 仕事",
                "資料を左右に並べ、案件ごとにタブを整理。背景タブは15分で休止。",
            ),
            (
                "full",
                "フルセット",
                "全機能をオン。リンクの先読みと端末内アシスタントも有効に。",
            ),
            (
                "minimal",
                "完全無（上級者向け）",
                "ホーム、表示領域、アドレスバー、設定だけ。検索や自動更新確認もオフ。",
            ),
        ],
        &[
            (
                "standard",
                "Everyday",
                "A balanced set with search, video and password management.",
            ),
            (
                "focus",
                "Focus",
                "Read one page at a time with navigation, search and zoom.",
            ),
            (
                "work",
                "Work",
                "Compare pages, organize tabs by project and suspend idle tabs after 15 minutes.",
            ),
            (
                "full",
                "Full set",
                "Enable everything, including link preloading and on-device assistance.",
            ),
            (
                "minimal",
                "Bare essentials (advanced)",
                "Keep just Home, the page, address bar and settings. Even search and automatic updates are off.",
            ),
        ]
    )
}

// Only the store selectors are reversible. Never copy credentials or permissions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleSelection {
    modules: Modules,
    bookmarks_bar: super::BookmarksBar,
    prewarm_tabs: bool,
    video_acceleration: bool,
    ai_sidebar: bool,
    local_assist: bool,
    discard_after_minutes: u16,
}

impl super::Settings {
    pub(crate) fn module_selection(&self) -> ModuleSelection {
        ModuleSelection {
            modules: self.modules,
            bookmarks_bar: self.bookmarks_bar,
            prewarm_tabs: self.prewarm_tabs,
            video_acceleration: self.video_acceleration,
            ai_sidebar: self.ai_sidebar,
            local_assist: self.local_assist,
            discard_after_minutes: self.discard_after_minutes,
        }
    }

    pub(crate) fn apply_module_preset(&mut self, id: &str) {
        self.modules = match id {
            "standard" => Modules::default(),
            "minimal" => Modules::minimal(),
            "full" => Modules::full(),
            "focus" => Modules {
                navigation: true,
                reload: true,
                search: true,
                find: true,
                zoom: true,
                fullscreen: true,
                updates: true,
                update_notifications: true,
                ..Modules::minimal()
            },
            "work" => Modules {
                screen_share: true,
                workspaces: true,
                split: true,
                ..Modules::default()
            },
            _ => return,
        };
        self.prewarm_tabs = self.modules.tabs;
        self.video_acceleration = self.modules.video;
        self.bookmarks_bar = match id {
            "work" | "full" => super::BookmarksBar::Always,
            "standard" => super::BookmarksBar::Home,
            _ => super::BookmarksBar::Never,
        };
        self.ai_sidebar = id == "full";
        self.local_assist = self.ai_sidebar;
        self.discard_after_minutes = if matches!(id, "work" | "full") { 15 } else { 0 };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::settings::{BookmarksBar, Settings};

    #[test]
    fn screen_share_is_independent_and_defaults_off_for_existing_profiles() {
        let mut settings: Settings = serde_json::from_str(
            r#"{"modules":{"camera":false,"microphone":false,"webrtc":false}}"#,
        )
        .unwrap();
        assert!(!settings.modules.screen_share);
        assert!(settings.apply_query("module_screen_share=1"));
        let m = settings.modules;
        assert!(m.screen_share && !m.camera && !m.microphone && !m.webrtc);
        settings.apply_query("preset=minimal");
        assert!(!settings.modules.screen_share);
        settings.apply_query("preset=work");
        assert!(settings.modules.screen_share);
    }

    #[test]
    fn migration_and_round_trip_preserve_independent_choices() {
        let mut s: Settings =
            serde_json::from_str(r#"{"prewarm_tabs":false,"modules":{"tab_bar":false}}"#).unwrap();
        assert!(!s.modules.tabs && s.modules.tab_search);
        assert!(!s.modules.preload);
        assert!(s.apply_query("module_preload=1&module_tabs=0"));
        assert!(!s.prewarm_tabs && s.modules.preload && !s.modules.tabs);
        assert!(!s.apply_query("module_tabs=oops&module_unknown=0"));
        assert_eq!(
            s,
            serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap()
        );
    }

    #[test]
    fn previous_configuration_survives_restart_and_unrelated_edits() {
        let mut settings = Settings::default();
        assert!(
            settings.apply_query("module_tabs=0&module_split=1&ai_sidebar=2&bookmarks_bar=always")
        );
        let custom = settings.module_selection();
        settings.apply_query("preset=minimal");
        let mut restored: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        restored.apply_query("zoom=110");
        assert_eq!(restored.previous_modules, Some(custom));
        restored.apply_query("reset=1");
        assert_eq!(restored.previous_modules, None);
    }

    #[test]
    fn legacy_tab_switches_cannot_leave_hidden_tabs() {
        for old in [
            r#"{"tabs":true,"tab_bar":false}"#,
            r#"{"tabs":false,"tab_bar":true}"#,
        ] {
            let mut settings = Settings {
                modules: serde_json::from_str(old).unwrap(),
                ..Settings::default()
            };
            assert!(!settings.modules.tabs);
            assert!(settings.apply_query("module_tabs=1"));
            assert!(settings.apply_query("module_tab_bar=0"));
            assert!(!settings.modules.tabs);
            assert_eq!(
                settings
                    .modules
                    .entries()
                    .filter(|(key, _, _)| matches!(*key, "module_tabs" | "module_tab_bar"))
                    .count(),
                1
            );
        }
    }

    #[test]
    fn presets_win_over_any_form_order_and_keep_unrelated_preferences() {
        let mut s = Settings::default();
        s.apply_query(
            "zoom=110&ai_sidebar=2&module_tab_bar=1&preset=minimal&module_tabs=1&prewarm_tabs=1",
        );
        assert_eq!(s.modules, Modules::minimal());
        assert_eq!(s.bookmarks_bar, BookmarksBar::Never);
        assert!(!s.prewarm_tabs && !s.ai_sidebar && !s.local_assist);
        assert!(s.modules.entries().all(|(_, _, enabled)| !enabled));
        assert!(s.apply_query("preset=standard&module_tabs=0"));
        assert_eq!(s.modules, Modules::default());
        assert!(s.prewarm_tabs && !s.ai_sidebar);
        assert_eq!(s.zoom, 110);
    }

    #[test]
    fn every_catalog_entry_can_be_changed_independently() {
        let mut s = Settings::default();
        for (name, _, _) in Modules::default().entries() {
            let before = s.modules;
            assert!(s.apply_query(&format!(
                "{name}={}",
                u8::from(!before.entries().find(|e| e.0 == name).unwrap().2)
            )));
            assert_eq!(
                s.modules
                    .entries()
                    .zip(before.entries())
                    .filter(|(a, b)| a != b)
                    .count(),
                1
            );
        }
    }
}

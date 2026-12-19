//! Built-in desktop modules. Missing fields preserve pre-store profiles.
use serde::{Deserialize, Serialize};

macro_rules! catalog {
    ($($field:ident: $label:literal = $default:literal),+ $(,)?) => {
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
    translation: "翻訳" = true,
    extension_store: "拡張ストア連携" = true,
    gestures: "マウスの戻る・進む操作" = true,
    diagnostics: "診断ログ出力" = true,
    setup_motion: "セットアップの演出" = true,
    setup_sound: "セットアップの操作音" = true,
    character: "案内キャラクター" = true,
    preload: "プリロード（同一サイトのリンク先を先行取得）" = false,
    tabs: "タブバーと複数タブ" = true,
    workspaces: "ワークスペース（グループ別表示）" = false,
    split: "分割表示" = false,
    tab_search: "タブ検索" = true,
    restore: "前回のセッションを復元" = true,
    reopen: "閉じたタブを記録・復元" = true,
    navigation: "戻る・進む" = true,
    reload: "再読み込み" = true,
    menu: "ブラウザメニュー" = true,
    suggestions: "アドレスバーの候補" = true,
    search: "アドレスバーからのウェブ検索" = true,
    autofill: "保存済みの ID・パスワードの入力" = true,
    download_history: "ダウンロード履歴の保存と復元" = true,
    audio: "音声ファイルの再生" = true,
    video: "動画ファイルの再生" = true,
    captions: "動画の字幕" = true,
    home_search: "ホームの検索欄" = true,
    wallpaper: "ホームの壁紙" = true,
    frequent: "よく開くサイト" = true,
    bookmarks: "ブックマーク管理" = true,
    history: "閲覧履歴の記録" = true,
    history_list: "履歴一覧" = true,
    find: "ページ内検索" = true,
    downloads: "ダウンロード" = true,
    passwords: "パスワード管理" = true,
    extensions: "拡張機能" = true,
    console: "開発者コンソール" = true,
    updates: "更新の自動確認" = true,
    windows: "追加ウィンドウ" = true,
    context: "ページの右クリックメニュー" = true,
    print: "印刷" = true,
    source: "ページのソース表示" = true,
    fullscreen: "全画面表示" = true,
    autoscroll: "中ボタンで自動スクロール" = true,
    tab_menu: "タブのメニュー" = true,
    pin: "タブのピン留め操作" = true,
    private_window: "プライベートウィンドウの起動" = true,
    save_page: "ページの保存" = true,
    task_manager: "タスクマネージャー" = true,
    site_apps: "サイトアプリの追加・管理" = true,
    external_browser: "外部ブラウザで開く" = true,
    pdf: "PDF ビューア" = true,
    webrtc: "WebRTC 接続" = true,
    screen_share: "画面共有" = false,
    camera: "カメラ" = true,
    microphone: "マイク" = true,
    notifications: "サイトの通知" = true,
    update_notifications: "更新通知" = true,
    zoom: "ズーム操作" = true,
}

pub(crate) const PRESETS: &[(&str, &str, &str)] = &[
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
];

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

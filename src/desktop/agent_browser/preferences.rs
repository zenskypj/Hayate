use super::*;
use crate::browser::settings::Settings;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::desktop) struct Edit {
    key: String,
    value: String,
}

const FIELDS: &[(&str, &str, &str)] = &[
    ("theme", "配色", "light dark"),
    ("appearance_style", "外観", "modern classic"),
    ("zoom", "既定のズーム（%）", "80 90 100 110 125 150"),
    ("ui_font", "UI フォント", "noto system biz line"),
    ("tab_bar_position", "タブの位置", "top left right"),
    ("horizontal_tab_width", "横タブの幅", "120..420"),
    ("vertical_tab_width", "縦タブの幅", "160..480"),
    ("show_full_url", "URL の全体表示", "0 1"),
    ("bookmarks_bar", "ブックマークバー", "always home never"),
    (
        "bookmark_bar_compact",
        "ブックマークの間隔を狭くする",
        "0 1",
    ),
    ("bookmark_label_width", "ブックマークの文字数", "16 24 36"),
    ("tab_limit", "タブの上限", "12..256"),
    (
        "discard_after_minutes",
        "タブ休止までの分数（0 は無効）",
        "0 5 15 30 60",
    ),
    ("prewarm_tabs", "タブの事前起動", "0 1"),
    (
        "search_engine",
        "既定の検索エンジン",
        "duckduckgo google bing yahoojapan brave ecosia wikipedia hesearch",
    ),
    ("hesearch_method", "HeSearch の送信方法", "get post"),
    ("https_only", "HTTPS のみの接続", "1"),
    ("social_embeds", "外部 SNS の埋め込み", "0"),
    (
        "assistant_avatar",
        "案内役（シマエナガ・キツネ・アザラシ）",
        "0 1 2",
    ),
];

pub(super) fn describe() -> Value {
    let settings = Settings::load();
    let raw = json!(settings);
    let mut result = json!({});
    for &(key, _, options) in FIELDS {
        let value = match key {
            "ui_font" => json!(settings.ui_font.key()),
            "hesearch_method" => json!(if settings.hesearch_post {
                "post"
            } else {
                "get"
            }),
            _ => raw[key].clone(),
        };
        result[key] = json!({"current":value,"allowed":options});
    }
    result
}

impl Edit {
    pub(super) fn parse(args: &str) -> Option<Self> {
        let edit: Self = serde_json::from_str(args).ok()?;
        let (_, _, allowed) = FIELDS.iter().find(|(k, _, _)| *k == edit.key)?;
        let ok = if let Some((min, max)) = allowed.split_once("..") {
            let value = edit.value.parse::<u16>().ok()?;
            edit.value == value.to_string()
                && (min.parse::<u16>().ok()?..=max.parse().ok()?).contains(&value)
        } else {
            allowed.split_ascii_whitespace().any(|v| v == edit.value)
        };
        ok.then_some(edit)
    }
    pub(super) fn review(&self) -> String {
        let (_, label, _) = FIELDS.iter().find(|(k, _, _)| *k == self.key).unwrap();
        let value = match (self.key.as_str(), self.value.as_str()) {
            ("assistant_avatar", "0") => "シマエナガ",
            ("assistant_avatar", "1") => "キツネ",
            ("assistant_avatar", "2") => "アザラシ",
            ("discard_after_minutes", "0") => "無効",
            (_, "1") => "有効",
            (_, "0") => "無効",
            (_, "dark") => "ダーク",
            (_, "light") => "ライト",
            (_, "top") => "上",
            (_, "left") => "左",
            (_, "right") => "右",
            (_, "always") => "常に表示",
            (_, "never") => "表示しない",
            (_, "home") => "新しいタブのみ",
            (_, "modern") => "標準",
            (_, "classic") => "クラシック",
            (_, v) => v,
        };
        format!(
            "設定を保存していい？\n{label}  →  {value}\n対象　このプロファイルの全ウィンドウ"
        )
    }
    pub(super) fn apply(self) -> Result<Value, String> {
        let mut settings = Settings::load();
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair(&self.key, &self.value)
            .finish();
        let changed = settings.apply_query(&query);
        if changed {
            settings
                .try_save()
                .map_err(|_| "設定を保存できませんでした。".to_string())?;
        }
        Ok(json!({"setting":self.key,"value":self.value,"changed":changed}))
    }
}

#[test]
fn only_allowed_edits_with_explicit_approval() {
    for (key, value) in [
        ("reset", "1"),
        ("theme", "dark&reset=1"),
        ("https_only", "0"),
        ("tab_limit", "257"),
        ("ai_sidebar", "1"),
        ("search_engine", "custom"),
    ] {
        assert!(Edit::parse(&json!({"key":key,"value":value}).to_string()).is_none());
    }
    for &(key, _, allowed) in FIELDS {
        let value = allowed
            .split_whitespace()
            .next()
            .unwrap()
            .split("..")
            .next()
            .unwrap();
        let cmd = BrowserTool::parse(
            "change_setting",
            &json!({"key":key,"value":value}).to_string(),
        )
        .unwrap();
        assert!(!cmd.permitted(Access {
            tabs: true,
            page: true,
            ..Default::default()
        }));
        assert!(cmd.permitted(Access {
            settings: true,
            ..Default::default()
        }));
        assert!(cmd.review(&Context::default()).is_some());
    }
}

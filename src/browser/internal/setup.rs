//! The setup UI and the Chrome design preview share the same wizard. Only
//! this page can submit changes, through the normal trusted settings route.
use super::{Settings, SettingsView, escape_markup, groups};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::fmt::Write;

const CSS: &str = include_str!("../../../examples/setup/setup.css");
const PREFERENCES: &str = include_str!("../../../examples/setup/preferences.js");
const WIZARD: &str = include_str!("../../../examples/setup/setup.js");
const BIRD: &str = include_str!("../../../examples/setup/bird.js");
const WATER: &str = include_str!("../../../examples/setup/water.js");

pub(super) fn html(view: &SettingsView, saved: &Settings) -> String {
    let mut settings = view.draft.as_ref().unwrap_or(saved).clone();
    if let Some(url) = &view.draft_search_url {
        settings.custom_search_url = Some(url.clone());
    }
    // Never interpolate a profile string into script syntax or HTML.
    let config = serde_json::json!({
        "settings":settings,
        "finished":view.setup_finished,
        "error":view.draft.as_ref().and(view.feedback),
        "errorStep":if view.draft_search_url.is_some() {8} else if settings.ui_font != saved.ui_font {3} else {13},
        "localFonts":crate::fonts::installed_names(),
        "googleFonts":crate::fonts::ui::google_names(),
        "zones":jiff::tz::db().available().map(|zone|zone.to_string()).collect::<Vec<_>>(),
    }).to_string().replace('<', "\\u003c");
    let mut fields = String::new();
    if !view.setup_finished {
        // Reuse the ordinary settings controls, including their submitted
        // values and range checks. Keep IDs distinct from the live editors.
        for group in groups(&settings, view.draft_search_url.as_deref()) {
            if matches!(group.id, "data" | "extensions" | "reset" | "setup") {
                continue;
            }
            fields.push_str(&group.body);
        }
        for id in [
            "horizontal_tab_width",
            "vertical_tab_width",
            "language",
            "time_zone",
        ] {
            fields = fields.replace(&format!("id=\"{id}\""), &format!("id=\"stored-{id}\""));
        }
        fields.push_str(r#"<input type="hidden" name="setup_character"><input type="hidden" name="assistant_width">"#);
    }
    let mut assets = String::new();
    for (id, bytes) in [
        ("flight", include_bytes!("setup/flight.wav").as_slice()),
        ("glow", include_bytes!("setup/glow.wav")),
        ("touch", include_bytes!("setup/touch.wav")),
        ("touch-b", include_bytes!("setup/touch-b.wav")),
        ("touch-c", include_bytes!("setup/touch-c.wav")),
    ] {
        let _ = write!(
            assets,
            r#"<span id="sound-{id}" data-pcm="{}"></span>"#,
            STANDARD.encode(bytes)
        );
    }
    for (id, bytes) in [
        ("far", include_bytes!("setup/far.png").as_slice()),
        ("body", include_bytes!("setup/body.png")),
        ("near", include_bytes!("setup/near.png")),
        ("avatar-0", Settings::avatar(0)),
        ("avatar-1", Settings::avatar(1)),
        ("avatar-2", Settings::avatar(2)),
    ] {
        let _ = write!(
            assets,
            r#"<img id="art-{id}" src="data:image/png;base64,{}" alt="">"#,
            STANDARD.encode(bytes)
        );
    }
    format!(
        include_str!("setup/page.html"),
        style = CSS,
        layout = include_str!("setup/layout.css"),
        light = STANDARD.encode(include_bytes!("setup/light.jpg")),
        day_portrait = STANDARD.encode(include_bytes!("setup/light-portrait.jpg")),
        night_portrait = STANDARD.encode(include_bytes!("setup/dark-portrait.jpg")),
        dark = STANDARD.encode(include_bytes!("setup/dark.jpg")),
        logo = STANDARD.encode(include_bytes!("setup/logo.png")),
        fields = fields,
        assets = assets,
        config = config,
        bridge = include_str!("setup/bridge.js"),
        prefs = PREFERENCES,
        wizard = WIZARD,
        bird = BIRD,
        water = WATER,
        title = if view.setup_finished {
            "セットアップ完了"
        } else {
            "Hayate へようこそ"
        },
        status = escape_markup(view.feedback.unwrap_or("")),
    )
}
